# Stories: NPC interactions and quests as node graphs

Status: being built. This file is the contract for the format and the
runtime; only the lead changes it. It replaces the earlier talk-file concept.

## What it is

A **story** is one node graph: what a person says when spoken to, a quest
with its stages, or both together. Stories are drawn in the editor
(workspace "Stories"), saved as data, and run only by the server. The client
shows lines and answers and sends back which answer was clicked.

There is no scripting language. What a graph cannot express gets a new node
kind, written in Rust once and then safe for every story.

## Files

`data/stories/<key>.json`, one story per file, written by the editor and
readable by people and by version control. The server never works on this
text: when it loads, `gamedata` checks every story and compiles it into a
flat table of nodes in which every reference is a number (decision 21), and
the simulation only walks that table. A binary file would save nothing that
matters (stories are a few kilobytes) and would lose review, merging and
writing by AI.

```json
{
  "id": 1,
  "key": "baker_flour",
  "name": "Flour for the baker",
  "quest": { "summary": "Osric needs two sacks of flour.", "repeatable": false },
  "vars": [ { "id": 1, "name": "met" } ],
  "last_node": 9,
  "nodes": [
    { "id": 1, "kind": "talk", "at": [0, 0], "who": "baker", "topic": "", "when": [], "next": 2 },
    { "id": 2, "kind": "say", "at": [220, 0], "speaker": "", "text": "Back again, {player}?", "next": 3 },
    { "id": 3, "kind": "choice", "at": [440, 0], "options": [
        { "text": "Do you need a hand?", "when": [], "to": 4 },
        { "text": "Goodbye.", "when": [], "to": null } ] }
  ]
}
```

* `id` is the story's number (`StoryId`, 16 bits, never 0, never reused; a
  deleted story's number goes into `data/retired.toml`). A quest is known by
  the id of its story.
* `key` is the file name without `.json`.
* `quest` is absent for a story that is only talk.
* Node `id`s are numbers within the story, never reused: `last_node` is the
  highest ever given. The database stores the node id of a quest's stage.
* `at` is the node's place on the editor's canvas. The server ignores it.
* References to other things are text keys in the file (`"who": "baker"`,
  `"item": "flour_sack"`), resolved to ids when loaded.
* An output that is `null` or missing ends the conversation there.

## Variables

`vars` are whole numbers kept per character and story, 0 until set. They are
stored in the database under (character, story id, var id). `name` is for
people; the id is what is stored and is never reused within the story.

## Conditions

A condition (`when`) is a list of terms that must all hold; an empty list is
always true. A term is `{ "what": ..., "op": ..., "value": ... }` with `op`
one of `=`, `!=`, `<`, `<=`, `>`, `>=`.

| `what` | extra field | value |
|---|---|---|
| `hour` | | 0 to 24 (game time) |
| `weather` | | `fair`, `rain`, `storm` ... (only `=`, `!=`) |
| `level`, `gold` | | number |
| `item` | `item`: key | how many the character carries |
| `var` | `var`: id | number |
| `quest` | `story`: key (absent: this one) | `none`, `active`, `done`, `failed` (only `=`, `!=`) |
| `stage` | `story`: key (absent: this one) | node id of the stage the quest is in |
| `stage_ready` | `story`: key (absent: this one) | `true` / `false`: all objectives of the current stage are met |
| `chance` | | percent, rolled by the server |

For "any of" there is the `branch` node; conditions stay flat on purpose.

## Node kinds

Entries (no input; where a run begins):

| kind | fields | outputs | meaning |
|---|---|---|---|
| `talk` | `who` (person or NPC key), `topic`, `when` | `next` | A player speaks to them and `when` holds. If several `talk` entries of all stories hold for the same one, the player first chooses among their `topic`s; an entry with an empty topic is the default and is used alone when nothing else holds. |
| `on_kill` | `monster`, `when` | `next` | The character (or their party, as XP is shared) killed one, while the quest is active. |
| `on_pickup` | `item`, `when` | `next` | The character received such an item, while the quest is active. |

Steps:

| kind | fields | outputs | meaning |
|---|---|---|---|
| `say` | `speaker` ("" = the one spoken to, `player`, `narrator`, or a person/NPC key), `text` | `next` | One line. The run waits until the player continues. |
| `choice` | `options`: `text`, `when`, `to` | one per option | Answers to click. Options whose `when` fails are not shown. No option left: the conversation ends. |
| `branch` | `cases`: `when`, `to`; `otherwise` | first case that holds, else `otherwise` | |
| `random` | `outs`: `weight`, `to` | one, rolled by the server | |
| `set` | `var`, `op` (`=`, `+`, `-`), `value` | `next` | |
| `exchange` | `take`: [`item`, `count`], `take_gold`, `give`: [`item`, `count`], `give_gold`, `give_xp` | `ok`, `failed` | All or nothing, one database transaction, audited. `failed`: something to take is missing or the bag is full. Nothing else moves items or gold. |
| `shop` | | none | Opens the shop of the NPC spoken to and ends the conversation. |
| `start` | | `next` | The quest of this story becomes active. Ignored if active; refused if done and not repeatable. |
| `stage` | `text`, `objectives`: `kind` (`kill`, `collect`, `talk`, `reach`), `target` (monster, item, person/NPC or spot key), `count` | `done` | The quest enters this stage: the log shows `text` and the objectives, which the server counts. A conversation ends here. When all objectives are met, `done` runs by itself, without a conversation. A stage without objectives waits for another node to move the quest on. |
| `finish` | `outcome` (`done`, `failed`) | none | The quest ends. Together with an `exchange` directly before it, it is saved in the same transaction, so a reward is given exactly once. |
| `notify` | `text` | `next` | A message on the player's screen, without a conversation. |

Texts may contain `{player}` and `{var:<id>}`.

Runs that begin at `on_kill`, `on_pickup` or a stage's `done` have no
conversation: `say`, `choice` and `shop` are not allowed in them (checked
when loading).

## Runtime (`crates/story`)

Pure, like `crates/rules`: no networking, no database, no async, no clock.
It holds the file format, the checks, the compiled form and the interpreter.

* **Checks** (all reported with story, node and reason, not only the
  first): unknown kind or field, unknown key, duplicate or zero id, node id
  above `last_node`, output to a missing node, node that no entry reaches
  (a warning), `say`/`choice`/`shop` in a run without conversation, quest
  nodes in a story without `quest`, a `stage` condition naming a node that
  is no stage, a loop that never waits for the player.
* **Interpreter**: a run is a small state (story, node, what it waits for).
  `advance` takes the state, what happened (begun, continued, option n
  chosen, exchange succeeded or failed) and a read-only view of the
  character and the world, and returns the new state and a list of effects:
  show a line, show options, open the shop, set a variable, ask for an
  exchange (the run then waits for its outcome), change the quest, notify,
  ended. It never does anything itself. It gives up after 256 nodes without
  waiting and ends the run with an error for the log.
* A view is a trait, so tests and the editor's "try it" run stories without
  a server.

## Rulings after phase 1

Where this section and the text above differ, this section holds. The
interpretations listed in `crates/story/README.md` are accepted, except:

* **Topics.** When at least one `talk` entry with a topic holds, the player
  chooses among all entries that hold, including the one without a topic,
  which is shown as "Something else.". So a merchant with a quest topic still
  offers the shop. A single entry that holds begins at once.
* **What is saved together.** `set`, `start`, `stage` and `finish` nodes that
  follow an `exchange` directly on its `ok` output, up to the first node of
  another kind, are part of that exchange: the interpreter hands them out in
  the one exchange effect, and the server saves them in the same database
  transaction as the items and gold. So nothing a story hands out can be
  given twice or lost by a crash.
* **Variables** have `last_var` in the file, like `last_node`.
* **A stored stage that no longer exists** (the story was edited): when the
  character is loaded the quest goes back to `none`, the player is told with
  a notice, and the server logs it. The editor warns before a stage node is
  deleted.

* **Crash between steps.** What must not be lost in a crash belongs before
  an exchange or into a stage: if the server crashes in the middle of a run,
  the steps after the last exchange are lost, the exchange itself is neither
  lost nor doubled.
* **A `Talk` that cannot be granted gets no answer**; the client lets the
  player ask again after 2 s. `collect` counts only the bag, not worn
  items. An open trade blocks talking. Only talk requests reset the 60 s
  limit. `data/game.toml` names the activity shown while spoken to
  (`talking`).

## Server (core)

* **A conversation** belongs to one player; several players can talk to the
  same one at once. It begins with `Talk` if the player is alive, not
  trading, not logging out, and within 4 m of the target. It ends on
  `TalkLeave`, when the player is more than 6 m away, is hit, dies, changes
  map, logs out, or sends nothing for 60 s. Requests that do not fit the
  state are refused without effect; all are rate limited like the others.
* **A townsperson who is spoken to** stands and faces the player for as long
  as a conversation with them runs, at most 60 s past the moment their day
  would have them leave; then the conversations with them end. The avoidance
  treats them as standing. NPCs with a fixed place just talk.
* **Quest state and variables** live in the core's character state like XP:
  loaded with the character, saved periodically and on logout, transfer and
  shutdown, fenced by the ownership epoch, and carried through a map
  transfer like the rest. Changes that belong to an exchange (see above) are
  saved in its transaction.
* **Credit.** A kill counts for everyone who gets XP for it. `reach` is met
  within 3 m of the spot's `step`. `talk` is met by beginning to speak to
  them.
* **The shop** opens only through a story's `shop` node; buying and selling
  are checked as before.
* Database work never blocks the tick: exchanges go the way purchases go.

## Protocol 7

Requests: `Talk { target: EntityId }`, `TalkContinue`, `TalkChoose { option:
u8 }` (position in the list last sent), `TalkLeave`, `Use { object: ObjectId
}` (within `USE_RANGE`, 3 m), `AnswerQuest { story, accept }` (to
`QuestOffered`).

Events:

* `TalkLine { speaker, text }` with speaker `Entity(EntityId)`, `Player` or
  `Narrator`.
* `TalkOptions { options: Vec<String> }`, also used for choosing a topic.
* `TalkEnded { shop: Option<EntityId> }`: over; open that NPC's shop if set.
* `Quest { story: StoryId, phase, stage: Option<u16>, counts: Vec<u16>,
  values: Vec<i64>, time_left: Option<u32> }`: sent for every quest that is
  not `none` after entering the world, and on every change. `values` are the
  numbers in the text of the stage, `time_left` seconds.
* `Notice { text }`.
* `Marks { marks: Vec<(EntityId, Mark)> }`: what those in view have for the
  player, only those that changed. `Mark` is `Nothing`, `Talk`, `Step`, `New`
  or `HandIn`.
* `Useful { objects: Vec<ObjectId> }`: all objects of the map that can be used
  now.
* `QuestOffered { story, from: String, seconds: u8 }`: somebody of the party
  has begun it.
* `StoriesReloaded`: read `data/stories` again; quests, marks and useful
  objects follow anew.

Who follows a player is not told: they walk like everybody.

Lines and options are sent as text with the placeholders filled in: they
are words to show, not identifiers, and the server decides them. Names of
quests, stage texts and objectives are not sent: the client reads them from
its own copy of `data/stories` by story and node id.

## Database (migration 0004)

* `character_quests (character_id, story_id, phase, stage, counts,
  deadline, updated_at)`, primary key (character, story); `phase` 1 active,
  2 done, 3 failed (no row: none); `stage` the node id or NULL; `counts` an
  integer array, one per objective; `deadline` Unix seconds or NULL.
* `character_story_vars (character_id, story_id, var_id, value)`, primary
  key of the first three.
* `character_regards (character_id, who_kind, who_id, value)`, primary key of
  the first three; `who_kind` 1 a person, 2 an NPC; `value` -100 to 100 (no
  row: 0).
* All are deleted with the character and checked for ranges.

## Client

A dialogue window (line, speaker's name, "continue", options), a quest log,
notices, and `E` or a click on a person or NPC to speak. The panels are
screens of `crates/interface` like the others.

## Revision 2: logic boxes and storylines (user, 2026-12-26)

Nothing of stories is live yet, so this changes the format without keeping
the old one. Where this section and the text above differ, this section
holds. The flat `when` lists and the multi-case `branch` are gone.

### Two kinds of lines

* **Flow** lines say what comes next (as before).
* **Logic** lines carry a yes or no from a logic box into the condition pin
  of a box that asks for one. Logic boxes are not part of the flow: they
  are evaluated when a condition pin is asked, they change nothing, and
  one logic box may feed many pins.

### Logic boxes

| kind | fields | gives |
|---|---|---|
| `check` | `what`, extra field, `op`, `value` (a number, or `{ "var": id }` to compare with a variable) | yes/no. `what` as in the old conditions table: `hour`, `weather`, `level`, `gold`, `item` (how many are carried), `var`, `quest`, `stage`, `stage_ready`, `chance`, and new `objective` (count of objective n of the current stage). |
| `and` | `inputs`: logic boxes | yes if all are yes (none: yes) |
| `or` | `inputs`: logic boxes | yes if any is yes (none: no) |
| `not` | `input`: logic box | the opposite |

So "carries two flour sacks" is one `check`, "killed by night is at least 3"
is another, and an `and` box joins them into one condition.

### Condition pins

`"when": <id of a logic box> | null` (null or missing: always yes) on:
`talk`, `on_kill`, `on_pickup`, each option of a `choice`, and `branch`.

`branch` now has one condition and two outputs, `yes` and `no`. Several
cases are several `branch` boxes in a row.

Checks: `when` and `inputs` must name logic boxes; logic boxes must not
form a circle; flow outputs must not lead into a logic box; a logic box
that feeds nothing is a warning.

### Entries belong to a part of the storyline

Every entry (`talk`, `on_kill`, `on_pickup`) has `during`, which says in
which part of the quest it is offered, so that this no longer has to be
built from conditions:

| `during` | offered when |
|---|---|
| `"always"` | any time (the only value allowed in a story without `quest`) |
| `"before"` | the quest is not active (never begun, done or failed; a `check` can narrow it) |
| `"active"` | the quest is active, in any stage |
| `{ "stage": id }` | the quest is in this stage |
| `{ "stage": id, "ready": true }` | in this stage and all its objectives are met |
| `"done"`, `"failed"` | after it ended that way |

`when` narrows it further. `on_kill` and `on_pickup` default to `"active"`.

### Questlines

`quest` gains:

* `line`: the name of the storyline this quest belongs to ("" for none),
* `order`: its place in that line (a number),
* `requires`: keys of quests that must be done before this one can begin.
  The server refuses `start` otherwise, and entries with `during: "before"`
  are not offered while a required quest is not done. Circles are an
  error.
* `level`: a recommended level, shown only.

### What the editor shows (workspace "Stories")

* **Storyline first.** In a quest the stages are the spine: larger boxes in
  one row from the start to the end, joined by a thick quest line. Below
  each stage, in a framed lane named after it, are the entries that belong
  to it (`during`), with "Before it begins", "At any time while active" and
  "Afterwards" lanes at the sides. "Tidy up" arranges a story this way. An
  entry is moved to another stage by dragging it into that lane.
* **Logic boxes** are small, in their own colour and shape, with a logic
  pin; condition pins sit on the top or left edge of the boxes that have
  one and show "always" when nothing is attached. Dragging from a condition
  pin into empty space offers the logic boxes; dropping a second logic line
  on an occupied pin offers to join both with "and" or "or". A logic box
  shows its sentence ("carries at least 2 Sack of Flour"); a pin with a
  whole tree behind it shows the sentence of the tree as a tooltip, and
  "Try it" shows each logic box as yes or no for the pretended character.
* **Outline.** A panel that tells the open quest as numbered plain text:
  who offers it and when, each stage with its objectives, who must be
  spoken to, what is given and taken, how it can end. Clicking a sentence
  jumps to the box. It makes a missing or illogical step visible.
* **Storylines overview.** A second view of the workspace: every questline
  as a row with its quests as cards in `order`, arrows for `requires`, and
  on each card who offers it, the recommended level, the stages in short
  and the rewards. Quests without a line are in a row of their own; stories
  that are only talk are listed beside it by person. A double click opens
  the story; quests are put into a line, ordered and made to require each
  other by dragging.

## Revision 3: value boxes and slots (user, 2026-12-26)

Dev mode: the format changes again without keeping the old one. Where this
section and the text above differ, this section holds.

### Slots

Every field of a box that names a thing or a number is a **slot** with a
type. A slot holds either a value written into it (the editor shows a
dropdown or a number field of that type) or a line from a **value box** of
the same type. In the file: the plain value as before (`"item":
"flour_sack"`, `"count": 2`), or `{ "from": <node id> }`.

Types: `number`, `item`, `monster`, `person` (townsfolk and NPCs), `spot`,
`story`, and `yes/no` (the condition pins of revision 2).

### Value boxes (small; no flow; evaluated when asked; may feed many slots)

| kind | slots / fields | gives |
|---|---|---|
| `item` | `item` (chosen) | item |
| `monster` | `monster` (chosen) | monster |
| `person` | `person` (chosen) | person |
| `number` | `value` | number |
| `var` | `var` (chosen variable) | number: its value |
| `carried` | `item`: item slot | number: how many are carried |
| `gold`, `level`, `hour` | | number |
| `objective` | `n` | number: count of objective n of the current stage |
| `roll` | `from`, `to`: number slots | number, rolled by the server, once per run |
| `math` | `a`, `op` (`+`, `-`, `*`, `min`, `max`), `b`: number slots | number |
| `compare` | `a`, `op` (`=`, `!=`, `<`, `<=`, `>`, `>=`), `b`: number slots | yes/no |
| `is` | `what` (`quest`, `stage`, `stage_ready`, `weather`), its extra field, `value` | yes/no |
| `chance` | `percent`: number slot | yes/no |
| `and`, `or`, `not` | as in revision 2 | yes/no |

The `check` box of revision 2 is gone: "carries at least 2 flour sacks" is
`carried` (with the item written into its slot, or an `item` box plugged in)
into `compare`. For the common cases the editor offers ready pairs (see
below), so this is not more work for the writer.

### Slots on the other boxes

* `set` (writing a variable): `var` (chosen), `op` (`=`, `+`, `-`),
  `value`: number slot. It is drawn small, like the value boxes, but stays
  in the flow.
* `exchange`: each entry of `take` and `give` has an `item` slot and a
  `count` number slot; `take_gold`, `give_gold`, `give_xp` are number slots.
* `on_kill`: `monster` slot. `on_pickup`: `item` slot. `talk`: `who`,
  person slot.
* Objectives of a `stage`: `target` slot of the fitting type, `count`
  number slot.
* `say`: `speaker` may be a person slot.
* Texts may show any number box: `{box:<id>}`.

A slot whose value decides **when the server must listen** must be known
when the story is loaded: `talk.who`, `on_kill.monster`, `on_pickup.item`
and the targets and counts of objectives take only a written value or a
box that is constant (`item`, `monster`, `person`, `number` with a written
value). Everything else may change at run time (a reward of `math` of a
variable, for example). Negative or too large numbers where a count or
gold is needed are clamped to 0 and the allowed maximum, and reported in
the log.

Checks: a line must join equal types; value boxes must not form a circle;
depth and fan-in limits as in revision 2; a value box that feeds nothing is
a warning; the constancy rule above is an error with a plain reason.

### What the editor shows

* A slot with nothing plugged in is a dropdown (searchable, name and key)
  or a number field right on the box, not only in the inspector. With a
  line plugged in, the field is replaced by the sentence of what feeds it.
* Value boxes are small pills in the colour of their type; pins and lines
  carry the same colour (number, item, monster, person, yes/no each their
  own). A line can only be dropped on a pin of its type; others do not
  light up.
* Dragging from a slot's pin into empty space offers the boxes that give
  that type and connects the chosen one. Dragging a written value off its
  slot (or "turn into a box" in its menu) makes a value box holding it,
  already plugged in, so a value written three times can be made one box
  feeding three slots; "write into the slot" does the reverse.
* Ready pairs in the add menu: "Carries at least ..." (carried + compare),
  "Variable is at least ..." (var + compare), "Level is at least ...",
  "Between these hours" (two compares + and), each placed and joined at
  once.
* "Try it" shows the present value on every value box and line.
* Tidy up places value boxes close to the slot they feed, above or to the
  left, shared ones near their first user.

## Revision 4: the improvements (user, 2026-12-26)

Dev mode: change freely, no compatibility. Where this section and the text
above differ, this section holds. Migration 0004 has not been applied
anywhere that matters: change it in place instead of adding a migration.

### A. Canvas data: groups and notes

A story file may have `"canvas": { "groups": [...], "notes": [...] }`. The
server ignores it; the format keeps it stable like the rest.

* group: `id`, `name`, `colour`, `nodes` (ids), `folded`. A box is in at
  most one group. Unfolded it is a named coloured frame; folded it is one
  block with the pins of the lines that cross its border.
* note: `id`, `at`, `size`, `text`, `colour`. Free text on the canvas.

### B. Pieces: reusable parts

A file anywhere under `data/stories/pieces`, with a random `id` (decision 24)
that never changes; its `key` and the name of the file are only for people. A
piece has `name`, `inputs` (`id`, `name`, type, default; types as the slots
plus `variable`), one flow entrance, named flow exits, and boxes like a
story, among them `piece_in`, `piece_out { name }` and value boxes
`piece_input { input }`. A story uses it with a box `piece` { `piece` (the id),
`name` (for people), `slots` per input, one output per exit }.

Pieces are built in when stories are loaded, so the server never sees them.
They may contain other pieces (4 deep, no circles) but no entries and no
`stage`, `start` or `finish` (stage numbers are stored per character).
Problems inside a piece are reported once, at the piece.

### C. New boxes

* **Areas and objects of a map.** Map files get `[[area]]` (`id`, `key`,
  `name`, a circle or a polygon) and `[[object]]` (`id`, `key`, `name`,
  `model`, position, yaw). `AreaId`, `ObjectId`. Objects are entities the
  client shows and can use ("E Use the old trap").
* `on_enter` { `area` } and `on_use` { `object` }: entries like `on_kill`.
  Objectives `reach` (spot or area) and `use` (object).
* **Time.** A `stage` may have `time_limit` (seconds, constant) and then an
  output `timeout`; the deadline is stored with the quest and shown in the
  log and tracker. `wait` { `seconds` up to 60 } is a step in runs without a
  conversation; it is not stored and is lost when the character leaves.
* **Escort.** Objective `escort` { `who` person, `to` spot or area }: the
  person leaves their day, follows the player (with the avoidance) and the
  objective is met when both are there. The stage gets an output `lost`,
  taken when they are more than 30 m apart for 20 s, the player leaves the
  map or logs out. A person is escorted by one player at a time; they
  return to their day afterwards. Someone else who needs them is told by
  the stage's `busy` text and may try again later.
* **Answers that are gone once taken.** An option of a `choice` may have
  `once`: after the player has chosen it, it is not offered again. Stored
  with the story's variables in a reserved range.
* **Quests for a party.** `quest.share`: when someone begins it, the party
  members within 30 m who could begin it too are asked (a prompt, not a
  conversation) and begin it at its first stage if they accept.

### D. Regard

Per character and person a number from -100 to 100, 0 at first: what they
think of the player, across all stories. Value box `regard` { `who` },
step `change_regard` { `who`, `by` number slot }. Stored like variables.

### E. What the client is told

* **Marks.** For the people and NPCs a player sees, the server says what
  they have for this player: nothing, talk, a new quest, a step of an
  active quest, a quest to hand in. Worked out again only when something
  it depends on changed, at most once a second per player.
* **Quest log values.** A stage text may show number boxes; the server
  sends their values with the quest and again when they change (same
  limit).
* **Names of places.** Spots and areas have a display `name`.

### F. Reload while the server runs (development)

With `STORY_RELOAD=1` the core looks at `data/stories` every 2 s. Changed
files are loaded and checked; with errors the old stories stay and the log
says why. Otherwise they are swapped between two ticks, conversations end,
stored stages that are gone follow the existing rule, and clients are told
to read their story files again.

### G. Walk-through (in the story crate, used by the editor and `mmo stories`)

Plays a quest in every way the pretended character can: every answer, day
and night, with and without the items a branch asks for, killing, picking
up, reaching, using, waiting out a time limit, losing an escort. It reports
with the way that leads there: a state from which the quest cannot end, a
box that is never reached, a reward nobody gets, a required item the story
never gives and the world does not drop. It stops at a bound and says so.

### H. The editor

* Fold and unfold groups; make a group or a piece from a selection; open a
  piece on its own canvas; a list of pieces; drag a piece into a story.
* Notes and coloured frames.
* Search in the story (Ctrl+F) and in all stories (Ctrl+Shift+F), and
  "where is this used" for items, monsters, people, variables and pieces.
* A small map of the canvas in a corner.
* "Try it" for a whole storyline: one pretended character through all its
  quests, snapshots to go back, "jump to the start of this quest" (played
  by the walk-through), regard, time limits and escorts included.
* "Walk through": the findings as a list; a click replays the way in "Try
  it".
* "Rewards": a table of all quests with storyline, level, gold, experience
  and items, sums per storyline, cells editable where the reward is a
  written value, and the table out to and in from a CSV file.
* The new boxes and slots of this revision.
* The known faults: lines behind boxes, a condition line over the word
  "always", undo that does not scroll back to the change.

### Rulings after the pure part of revision 4

The interpretations in `crates/story/README.md`, "How the document was
read", hold. In addition:

* An escort has arrived when the player is within 3 m of the place and the
  follower within 6 m of the player. It is lost as written above (30 m
  apart for 20 s, leaving the map, logging out).
* A party member can join a shared quest only when it begins.
* A stage's time limit is a point in time stored with the quest; it also
  runs while the player is away, and is settled when they come back.
* Amounts of a story's exchange are fixed when it is asked for; a retry
  never asks the story again.

## Goals on the minimap

The client marks where the active stage sends the player
(`client/src/game/goals.rs`): the areas, spots and objects of its objectives that
are not met, the spawners of monsters to kill or that drop what is to be
collected, and the people whose `talk` entries belong to the stage and move the
quest on, or give the item. So a stage without objectives still points at
somebody. It cannot ask the conditions of entries; as soon as somebody is in
view, only the marks of the server count. A place that players are meant to find
by themselves is marked as well: leave out the objective `reach` there and use
an `on_enter` entry.
