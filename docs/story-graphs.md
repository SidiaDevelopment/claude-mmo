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

## Server, protocol, database, client

Specified by the lead after the runtime exists: conversations in the core
(distance, time limit, the townsperson pausing), quest state and variables
in the database (migration 0004), protocol 6 (talk to, continue, choose,
leave; line, options, ended, quest changes), a dialogue window and a quest
log in the client.
