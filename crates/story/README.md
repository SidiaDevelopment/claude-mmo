# story

NPC interactions and quests as node graphs. The contract for format and
behaviour is [docs/story-graphs.md](../../docs/story-graphs.md); this file is
for whoever builds on the crate. Pure like `crates/rules`: no files, network,
database, clock, async or randomness of its own. It depends only on `ids`,
serde, `serde_json` and `thiserror`; `gamedata` depends on it and reads the
files.

## Where things are

| For | Use |
|---|---|
| All stories, loaded and checked | `GameData::load(dir)?.stories`, a `Stories` |
| The files as they are, for the editor | `GameData::load_with_story_files(dir)?` → `StoryFiles { files, keys, pieces, piece_files, names, titles, world }` |
| Reading and writing one file | `file::parse(key, text)` → `Parsed { story, problems }`, `StoryFile::to_json()`; for a piece `parse_piece` → `ParsedPiece`, `PieceFile::to_json()` |
| Checking while somebody edits | `check(&story_file, &names)` → `Vec<Problem>`, errors and warnings |
| Stories in plain English | `Words::new(&story_file, &titles)`; `StoryFiles::titles` has the names |
| One story told in order | `outline(&story_file, &titles)` → `Outline` |
| The storylines, and changing them | `overview(files, &titles)` → `Overview`; `put_in_line`, `rename_line`, `require`, `remove_requirement` |
| Making a story runnable | `compile(&story_file, &names)` → `(Story, warnings)` or all problems |
| Pieces: built into the stories that use them | `compile` does it; `PieceFile`, `StoryFile::cut_out`, `check_piece` |
| What begins | `Stories::talk`, `on_kill`, `on_pickup`, `on_enter`, `on_use`, and `ready` of quest events |
| The mark above a head | `Stories::mark(who, &view)` → `Mark` |
| Whether an object is good for something now | `Stories::is_useful(object, &view, dice)` |
| The numbers in a stage text | `Story::stage_values` at the server, `Text::fill_in` at the client |
| Running | `Run::talk`, `Run::silent`, `advance` → `Turn { run, effects, visited }` |
| Slots, and changing lines and boxes | `Kind::slots`, `put`; `StoryFile::can_plug`, `turn_into_box`, `add_ready` ... |
| Quests of one character | `QuestBook::change`, `happened`, `status`; stored per story as `Quest` |
| A pretended character, "try it" | `Sandbox` |
| Playing a story in every way | `walk`, `way_to_start` |
| Finding things | `search`, `where_used` |
| What all quests give | `rewards_table`, `set_reward`, `set_level`, `rewards_to_csv`, `rewards_from_csv` |

From the command line: `scripts\mmo.ps1 stories`, or
`cargo run -p storycheck [data folder]`.

## A conversation and a quest from the outside

`Sandbox` is the shortest way, and `src/sandbox.rs` is the model for the
server: it performs every effect, in the right order.

```rust
use gamedata::GameData;
use story::{Effect, Happened, Phase, Sandbox, Who};

let data = GameData::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data")).unwrap();
let (stories, people) = (&data.stories, &data.people["town"].persons);
let guard = Who::Person(people["guard"].id);
let watchman = Who::Person(people["watchman"].id);
let mut character = Sandbox { player: "Ann".into(), level: 3, ..Sandbox::default() };

// The guard wants somebody who has helped the baker first: that quest is required.
use story::{Outcome, QuestStep};
let flour = stories.by_key("flour_for_the_baker").unwrap().id;
for step in [QuestStep::Start, QuestStep::Finish(Outcome::Done)] {
    character.quests.change(stories, flour, step, 0, |_item| 0).unwrap();
}

// She says a line, then there are answers; the first one starts the quest.
let talked = character.talk(stories, guard);
assert!(matches!(talked.effects().next(), Some(Effect::Line { .. })));
character.answer(stories, Happened::Continued).unwrap();
character.answer(stories, Happened::Chosen(0)).unwrap();
let hunt = stories.by_key("wolves_at_the_gate").unwrap();
assert_eq!(character.quests.get(hunt.id).unwrap().phase, Phase::Active);

// Talking to the watchman meets the objective; the next stage counts wolves.
character.talk(stories, watchman);
character.kill(stories, data.monsters["wolf"].id);
assert_eq!(character.quests.get(hunt.id).unwrap().counts, [1]);
```

Without the sandbox, a caller implements `View` for its character, passes dice
(a function that returns a number from 0 to below its argument) and does this:

```rust
use story::{advance, Dice, Effect, Entry, Happened, Run, Stories, View, Who};

fn begin(stories: &Stories, entry: Entry, who: Who, view: &dyn View, dice: &mut Dice) -> Option<Run> {
    let turn = advance(stories, &Run::talk(entry, who), Happened::Begun, view, dice)
        .expect("a new run waits for Begun");
    for effect in &turn.effects {
        match effect {
            Effect::Line { .. } | Effect::Options(_) => { /* to the client */ }
            Effect::Exchange { .. } => { /* to the database; then advance with the outcome */ }
            _ => { /* perform it now */ }
        }
    }
    turn.run // Keep it until the player continues, chooses or leaves.
}
```

## Rules for the caller

1. **Perform effects in order, and before the next `advance`** for that
   character: the view must show what they did. Within one `advance` a run
   sees its own changes by itself.
2. **`Effect::Exchange` is always the last effect of its turn.** Advance the
   run with `ExchangeOk` or `ExchangeFailed`. If the player leaves meanwhile,
   keep the run until the outcome is known and advance it once more, or what
   comes after `ok` (such as entering the next stage) is lost.
3. **`with` in an exchange** holds what the `set`, `start`, `stage` and
   `finish` nodes directly after it do, up to the first node of another kind.
   Do it in the same transaction, in order, and only if the exchange works; it
   is not handed out again. In memory: first change the items, then call
   `QuestBook::change` for each (a stage that is entered counts what is carried
   now), and only then report the changed items with `Event::Carries`.
4. **`advance` returns `Err(Unexpected)`** for an input the run does not wait
   for, such as an option that was not shown. The run is unchanged. This is
   safe for anything a client sends.
5. **`Stories::talk` can return `Choose(topics)`**, always at least two. The caller remembers which
   were offered and accepts only those.
6. **Order when something happens**:
   * speaking to somebody: `Event::Talked`, the runs that this makes ready,
     and only then `Stories::talk`;
   * a kill: the runs of `Stories::on_kill`, then `Event::Killed`, then the
     runs that this makes ready. So the last kill is in the variables before
     the stage is over;
   * received items: the same with `on_pickup` and `Event::Carries`.
7. **`Event::Carries` after every change of an item count**, more or less,
   with the new total. Items that an exchange gave count for objectives, but
   `on_pickup` is not asked for them: a story that gives what it reacts to
   would never end.
8. **Whatever is `ready`** (from `happened`, or returned by `change`) gets a
   `Run::silent`. It happens each time a stage becomes ready, so again if a
   collected item is lost and found. Store the new counts together with what
   that run does, or a crash between the two leaves the stage ready without its
   `done` having run.
9. **`Effect::Ended(Some(fault))`** goes into the log. It is a mistake in a
   story, or a stored run or stage that no longer fits it. So does
   **`Effect::Report(fault)`**, but after it the run goes on: an amount was
   worked out that is not possible, and the nearest one is used.
10. **Before a waiting `Run::silent` begins, ask `Stories::is_due`**: a run
    before it may have moved the quest on, and the entry then belongs to a part
    of the quest that is over.
11. **`View::objective`** is `QuestBook::objective`.
12. **The amounts of an exchange are numbers, not boxes.** They were worked out
    when the effect was made. If storing it fails or its answer is lost, try
    the same `Effect::Exchange` again; do not ask the story again, or a `roll`
    or a changed variable could give another amount.

## Areas, objects, escorts, time, regard, the party

`Sandbox` does all of this, with a method for each thing that can happen.
What a host has to do:

| When | Do |
|---|---|
| a character comes into an area (not while it stays; after entering the game or the map it counts as coming in) | runs of `Stories::on_enter`, then `Event::Entered(area)`, then what is `ready` |
| it uses an object, and is near enough | runs of `Stories::on_use`, then `Event::Used(object)`, then what is `ready`. Offer the use only where `is_useful` says so, and ask again when it is used |
| it comes to a spot | `Event::Reached(spot)` as before. An objective has a `Place`: a spot or an area |
| a stage is entered, or a character returns to the game | nothing for the time: `Quest::deadline` is set. Look at `next_deadline()` |
| the time of the clock passes `next_deadline()` | `QuestBook::time_over(now)`, then a `Run::silent` for each entry. It hands out each of them once; `is_due` then says no if the stage was entered again meanwhile |
| the character begins to need an escort | compare `QuestBook::escorts(stories)` before and after each `change` and `happened`, and on each talk with that person: somebody new in the list starts to follow, somebody who is no longer in it goes home |
| that person is with somebody else | they do not follow, and the player is told `Story::busy_text`. The next talk to them tries again |
| the one who follows is at `Escort::to`, near the character | `Event::Escorted { who, to }`, then what is `ready` |
| the one who follows is lost: too far away, the character dies, changes the map or leaves the game | `QuestBook::lost(stories, escort)`, then a `Run::silent` for the entry it returns. They go home |

`now` in `QuestBook::change` is any clock in whole seconds that never goes back
and that goes on while the character is away, such as Unix time. `deadline` is a
moment of the same clock and has to be stored with the quest.

| Effect | Do |
|---|---|
| `SetRegard { who, value }` | store what somebody thinks of the character: 0 without an entry, already between -100 and 100. It belongs to the character and the person, not to a story. In `with` of an exchange it is part of the transaction |
| `Wait { seconds }` | the run waits (`Waits::Time`): advance it with `Happened::Waited` after that time. Unlike an exchange it holds up nothing, and several can wait at once. It is forgotten when the character leaves the game. Runs with a conversation never have it |
| `Share(entry)` | offer the quest to those of the party who are near and for whom `is_due(entry, view)` holds. For whoever says yes, ask `is_due` again and begin `Run::silent(entry)`. In `with`: after the transaction, and only if it worked |
| `SetVar` with a variable from `FIRST_ONCE_VAR` on | nothing special, store it like any other: it says which answers are gone |

```rust
use gamedata::GameData;
use story::{By, Effect, Entry, Mark, NodeId, Outcome, QuestStep, Sandbox, Who};

let (data, files) = GameData::load_with_story_files(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data")).unwrap();
let stories = &files.compile().unwrap();
let clerk = data.people["town"].persons["clerk"].id;
let men = stories.by_key("the_men_behind_the_wolves").unwrap().id;
let mut character = Sandbox::default();
let mut enter = |character: &mut Sandbox, step| {
    character.quests.change(stories, men, step, character.now, |_item| 0).unwrap();
};
for quest in ["flour_for_the_baker", "wolves_at_the_gate", "the_scarred_pelt"] {
    let id = stories.by_key(quest).unwrap().id;
    for step in [QuestStep::Start, QuestStep::Finish(Outcome::Done)] {
        character.quests.change(stories, id, step, 0, |_item| 0).unwrap();
    }
}
let captain = Who::Person(data.people["town"].persons["captain"].id);
assert_eq!(stories.mark(captain, &character.view(stories)), Mark::New);

// A stage with a time limit, entered at 0.
enter(&mut character, QuestStep::Start);
enter(&mut character, QuestStep::Stage(NodeId(61)));
assert_eq!(character.quests.next_deadline(), Some(90));
let late = character.quests.clone().time_over(90);
assert_eq!(late, [Entry::new(men, NodeId(61)).by(By::Timeout)]);
let fire = files.names.objects["signal_fire"];
assert!(stories.is_useful(fire, &character.view(stories), &mut |_sides| 0));
let used = character.use_object(stories, fire);
assert!(used.effects().any(|e| matches!(e, Effect::SetRegard { value: 10, .. })));

// The clerk follows as soon as he is asked, and is lost on the way.
enter(&mut character, QuestStep::Stage(NodeId(67)));
character.talk(stories, Who::Person(clerk));
assert_eq!(character.escorts[0].who, clerk);
character.lose(stories, clerk);
assert_eq!(character.quests.get(men).unwrap().stage, Some(NodeId(70)));
```

**The mark** changes only with what `View` gives: quests and their counts,
variables, regard, what is carried, gold, level, and the hour and the weather
for conditions that ask for them. So ask again, for everybody in sight, when one
of the first six of the character changed, and at each full hour and change of
the weather. A `chance` counts as true: nothing is rolled for a mark.

**The numbers of a stage text**: `Story::stage_values(stage, &view, dice)` gives
those that are not known from the file, in the order in which the text shows
them. Send them with the state of the quest; the client puts them in with
`Text::fill_in(player, &numbers)`, which shows a "?" for one that is missing.
They change with the same things as a mark.

The weather is `story::Weather`; the server translates it from
`worldclock::weather::State` (same names, `Thunderstorm` is `Storm`).

To be stored: per character and story a `Quest` (phase, stage, counts,
deadline), per character, story and variable an `i32`, and per character and
person or NPC the regard. A `Run` is serialisable, but a
conversation need not survive a restart. What its `roll` boxes gave is in it.

## For the editor

* Keep `StoryFile`s, not `Story`s. After each edit set
  `names.stories[key] = KnownStory::of(&file)` and call `check`; do it for the
  other stories too if stages or the id changed.
* Write a file back only if `Parsed::problems` was empty: nodes that could not
  be read are missing from it.
  Do the same with `titles.stories[key] = StoryTitle::of(&file)`.
* `Kind::NAMES` lists all kinds, `Question::NAMES` everything that an `is` can
  ask, `Turn::visited` the nodes a try-out went through.
* `Kind::is_entry`, `is_value`, `leads_to` (outputs); `StoryFile::node`,
  `other_stories`, `rename_story` (questions and `requires`).
* "Try it": `Story::values(&view, run, dice)` says what every value box gives,
  by node id, for example with `Sandbox::view`; with the `run` that is going on
  a `roll` shows what it has given there. `Story::why_not(entry, &view, dice)`
  says why an entry is not offered, or None if it is.
* All of these also work on stories with mistakes, except `Story::values` and
  `Story::why_not`, which need a compiled one.

### Slots and lines

`Kind::slots()` lists the slots of a box in the order in which they are read:
`SlotInfo { at, takes, constant, holds }`. `at` (a `SlotAt`, such as
`GiveCount(0)`) is the name of the slot in all other calls, `takes` its
`SlotType`, `constant` whether it has to be known when the story is loaded,
`holds` what is in it: `Held::Empty`, `Number`, `Key` or `Box`.
`SlotInfo::fed_by()` are the kinds that can feed it, for the menu of a line that
is dropped on nothing. `Kind::put(at, held)` fills a slot and says whether that
was possible. A slot of an `and` or `or` is one of its inputs; there is always
an empty one more, for the next line.

`Kind::gives()` is what a value box gives, None for a step; `VALUES` has it for
all kinds. `is_constant()`: whether it may feed a slot that is `constant`.
`plugged()` are the boxes in the slots, `shown()` those in the texts, `uses()`
both; `change_used` changes them when boxes are deleted or copied.

What changes several boxes returns a `StoryEdit { added, changed, removed,
summary }` and leaves the story as it is; `apply` it as one step of the undo
history. `result()` is the box that gives what was asked for. `Unfit` is a
sentence for the person who edits.

| For | Use |
|---|---|
| May this line end here? | `can_plug(to, at, from)` |
| Which slots light up while a line is dragged | `slots_for(from)` |
| Which boxes could feed a slot | `boxes_for(to, at)` |
| Which slots a box feeds | `fed_from(id)` |
| Where the same is written | `same_written(node, at)` |
| "Turn into a box", for one or all of these | `turn_into_box(&slots, place)` |
| "Write into the slot", one or all | `write_into_slots(id, only)` |
| Boxes that are needed together | `add_ready(&Ready::..., place)` |

```rust
use gamedata::GameData;
use story::{Held, NodeId, Ready, SlotAt, SlotType, Unfit, Words};

let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data");
let (_, files) = GameData::load_with_story_files(data).unwrap();
let mut stories = files.files.iter().filter_map(|file| file.story.clone());
let mut wolves = stories.find(|s| s.key == "wolves_at_the_gate").unwrap();

// The reward is worked out, the experience is written.
let reward = NodeId(24);
let kind = &wolves.node(reward).unwrap().kind;
let gold = kind.slot(SlotAt::GiveGold).unwrap();
assert!(matches!(gold.holds, Held::Box(_)) && gold.takes == SlotType::Number);
let words = Words::new(&wolves, &files.titles);
assert_eq!(words.slot(&gold), "the lower of 60 + 20 x \"killed by night\" and 160");
assert_eq!(kind.slot(SlotAt::GiveXp).unwrap().holds, Held::Number(200));

// The experience becomes a box, and goes back into its slot.
let edit = wolves.turn_into_box(&[(reward, SlotAt::GiveXp)], [3500, 200]).unwrap();
let number = edit.result().unwrap();
edit.apply(&mut wolves);
assert_eq!(wolves.can_plug(reward, SlotAt::GiveGold, number), Ok(()));
let refused = wolves.can_plug(reward, SlotAt::GiveItem(0), number).unwrap_err();
assert!(matches!(refused, Unfit::Type { .. }));
wolves.write_into_slots(number, None).unwrap().apply(&mut wolves);
assert!(wolves.node(number).is_none());

// "Between these hours", over midnight, ready to be attached.
let hours = Ready::BetweenHours { from: 21, to: 5 };
let edit = wolves.add_ready(&hours, [0, 0]).unwrap();
let night = edit.result();
edit.apply(&mut wolves);
let words = Words::new(&wolves, &files.titles);
assert_eq!(words.condition(night), "it is 21:00 or later or it is before 5:00");
```

`Words` says a whole tree with `condition(when)` and `value(id)`, what is in a
slot with `slot(&slot_info)`, one box by itself with `value_box(&kind)`, and a
reward with `amount`: "40 gold" if it is known, "gold: 40 + 10 x "helped"" if
it is worked out.

### Pieces

A piece is a file in `data/stories/pieces` or a folder in it, with an `AssetId`
that stories refer to, inputs, one `piece_in` and a
`piece_out` for each way out. `compile` puts its boxes in the place of the `piece`
box, so nothing behind a compiled `Story` knows about pieces, except that
`Turn::visited` can have a box that is in no file: `Story::inside(node)` says in
which `piece` box it is (`at`) and where there (`path`).

* `names.pieces[id]` is the `PieceFile` itself. After an edit of a piece set it
  and `titles.pieces[id] = PieceTitle::of(&piece)`, and check the stories again
  that use it (`where_used` with `Sought::Piece`).
* `check_piece(&piece, &names)` reports what is wrong with the piece; a story
  that uses a wrong one has one error, at its box. What is only wrong as it is
  used there is reported at the box that uses it.
* To edit a piece with the tools for stories: `as_story()`, and
  `take_back(story)` afterwards. An undo step is the same `StoryEdit`.
* `new_box()` is the box to add to a story, `renew(&kind)` one with the pins that
  the piece has now, everything that still fits kept.
* `Kind::slots` has the inputs of a `piece` box as `SlotAt::Piece(i)`, and
  `Kind::outputs` its ways out with their names, as for all other boxes.
  `Words::piece_box(&kind)` says the box in a sentence.
* A `piece` box has the name of its piece beside the id, for people.
  `refresh_labels(&names)` on a story or a piece brings it up to date; call it
  before a file is written.
* `cut_out(&nodes, id, key, name)` makes a piece from boxes of a story: `Cut {
  piece, edit }`. `Uncut` is a sentence.

### The canvas

`StoryFile::canvas` has the groups and the notes. The game does not know them,
so all mistakes in them are warnings. `StoryEdit::apply` takes deleted boxes out
of their groups; a new box is in none.

### Walking, searching, rewards

```rust
use gamedata::GameData;
use story::file::StoryFile;
use story::{
    rewards_from_csv, rewards_table, rewards_to_csv, search, set_reward, walk, way_to_start,
    where_used, Bounds, NodeId, PieceFile, Sandbox, SlotType, Sought,
};

let (_, files) = GameData::load_with_story_files(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data")).unwrap();
let stories: Vec<StoryFile> = files.files.iter().filter_map(|f| f.story.clone()).collect();
let pieces: Vec<&PieceFile> = files.pieces.iter().filter_map(|p| p.piece.as_ref()).collect();
let all = files.compile().unwrap();

// Every way through a story. A finding has the steps that lead there.
let wolves = all.by_key("wolves_at_the_gate").unwrap().id;
let walked = walk(&all, &files.world, wolves, Bounds::default()).unwrap();
assert!(walked.findings.is_empty() && !walked.stopped);
let mut character = walked.start.clone();
for step in walked.done.as_ref().unwrap() {
    println!("{}", step.words(&all, &files.names, &files.titles));
    character.step(&all, step);
}
// Or from nothing to where a quest of a storyline can begin.
let way = way_to_start(&all, &files.world, wolves, Bounds::default()).unwrap();
let mut new = Sandbox::default();
way.iter().for_each(|step| {
    new.step(&all, step);
});

let hits = search(&stories, pieces.iter().copied(), &files.titles, "somebody who is not afraid");
assert_eq!(hits.len(), 1);
let camp = Sought::Thing(SlotType::Place, "crew_camp".into());
assert_eq!(where_used(&stories, pieces.iter().copied(), &camp)[0].node, Some(NodeId(59)));

// Four quests in one storyline, some with several rewards.
let rows = rewards_table(&stories, &files.names, &files.titles);
let first = &rows[0];
assert_eq!((first.story.as_str(), first.gold.text.as_str()), ("flour_for_the_baker", "40"));
let edit = set_reward(&stories[1], first.gold.edit.unwrap(), 45).unwrap();
let mut flour = stories[1].clone();
edit.apply(&mut flour);

// A spreadsheet gives an edit for each story in which something changed.
let text = rewards_to_csv(&rows).replacen(",40,80,", ",45,80,", 1);
let edits = rewards_from_csv(&text, &stories, &files.names, &files.titles).unwrap();
assert_eq!(edits.keys().collect::<Vec<_>>(), ["flour_for_the_baker"]);
```

* **`walk`** visits every state that the quest and the character can be in once,
  the nearest first, and tries in each everything that the story reacts to. It
  begins where all required quests are done, with nothing in the bag. What the
  story asks for beyond that (hour, weather, level, gold, a full bag, regard,
  other quests, dice) is tried on both sides of each number that is written in
  the story, so a condition that only holds for a number that is worked out can
  be missed. `stopped` says that it gave up at one of the `Bounds`; then nothing
  is said about what is never reached.
* It reports: `Stuck` (no way leads to an end any more), `NeverReached`,
  `NobodyGets` (an exchange that gives something never works), `NoSource` (an
  item that nobody gives, drops or sells) and `Broken` (a run ends with a
  mistake).
* In the **table of rewards** a cell with `edit` is a plain number in the story
  and can be changed there. All others are worked out, or belong to a piece.
  The CSV has a row for each reward; only level, gold, experience and the counts
  of items can be changed in it, anything else is refused with the line.

### Words, the outline and the storylines

```rust
use gamedata::GameData;
use story::file::StoryFile;
use story::{outline, overview, put_in_line, require, NodeId, Refused, Words};

let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data");
let (_, files) = GameData::load_with_story_files(data).unwrap();
let stories: Vec<&StoryFile> = files.files.iter().filter_map(|f| f.story.as_ref()).collect();
let wolves = *stories.iter().find(|s| s.key == "wolves_at_the_gate").unwrap();

// Everything behind a condition pin, and what one box says by itself.
let words = Words::new(wolves, &files.titles);
let both = "\"killed by night\" is at least 3 and carries at least 1 Wolf Pelt";
assert_eq!(words.condition(Some(NodeId(41))), both);
assert_eq!(words.value_box(&words.node(NodeId(41)).unwrap().kind).unwrap(), "both are so");

// The story in order. Each part has the id of its node, to jump there.
let told = outline(wolves, &files.titles);
assert_eq!(told.stages[1].objectives, ["Kill 8 Wolf"]);
for line in told.lines() {
    println!("{:indent$}{}", "", line.text, indent = 2 * usize::from(line.indent));
}

// The storylines, and a quest that is dragged to the first place of its own.
let seen = overview(stories.iter().copied(), &files.titles);
assert_eq!(seen.lines[0].quests[1].name, "Wolves at the gate");
let edits = put_in_line(stories.iter().copied(), "wolves_at_the_gate", &seen.lines[0].name, 0).unwrap();
assert_eq!(edits.len(), 2); // It is the first, and the baker's quest the second.
let refused = require(stories.iter().copied(), "flour_for_the_baker", "wolves_at_the_gate");
assert!(matches!(refused, Err(Refused::Circle(_))));
```

`put_in_line` and the others change nothing: they return an `Edit { key, quest }`
for each story whose `quest` is to be replaced, so that one step of the undo
history can hold them all. `Refused` is a sentence for the person who edits.
* A new node gets the id `last_node + 1`, and `last_node` grows with it. The
  same for variables with `last_var`.

## How the document was read

Where `docs/story-graphs.md` leaves something open, this is what the crate does:

* **Hour** is a whole number, 0 to 23, as the clock shows it. `hour <= 8` holds
  until 8:59.
* **Weather** is one of `clear`, `fair`, `overcast`, `mist`, `rain`,
  `heavy_rain`, `storm`, compared exactly: `rain` does not include
  `heavy_rain`.
* **Condition pins** hold the bare id of a box (`"when": 7`, `"inputs": [7, 8]`)
  or null: there is nothing else that could be written there. All other slots
  hold a value or `{ "from": id }`.
* **Always written**: places, objects and stories, which no box gives (within a
  piece an input can give all but a story); `n` of `objective`; the weights of `random`; the stage of
  `during`; and what an `is` asks.
* **`is`** has no `op`: the opposite is a `not` behind it.
* **`objective`** is about the quest of its own story.
* **A box is worked out when it is asked for**, at most once for each condition
  pin, text or exchange, however many lines lead to it. `and` and `or` stop at
  the first input that decides.
* **`chance`** is one roll for each condition pin, so attached twice behind the
  same pin it is one roll, and two pins that ask the same box are two.
* **`roll`** is one roll for the whole run, also after a wait, whoever asks. A
  condition of an entry and a topic are asked before there is a run: they roll
  for themselves (a warning for a topic). `from` and `to` may come in any order
  if they are worked out.
* **Numbers** have 64 bits and stop at the ends. A variable has 32 and stops at
  its ends, too, without a report.
* **Amounts of an exchange** are 0 to 65535 for items and 0 to 4294967295 for
  gold and experience. What is worked out beyond that is used as the nearest
  possible, with an `Effect::Report`. 0 of an item is no part of the exchange,
  if it is worked out; written, it is an error. A `percent` beyond 0 to 100 is
  never or always.
* **`set` directly after an exchange** is decided together with it. It sees the
  gold and the items as the exchange will leave them, but not the level.
* **The count of an objective** is known only if it is written or from a
  `number` box, not from a `math` of two written numbers.
* **A mistake in a box** is reported there, once, and not at all that use it.
* **The quest log**: the server sends the numbers in the text of a stage. The
  summary comes from the files of the client only: a number that changes is a
  "?" there, and a warning. A `roll` in the text of a stage is a warning, too:
  it would be another one each time.
* **`reach`** has a spot or an area as its target. A key that is both is an
  error.
* **One escort for a stage**, with the count 1, and only persons: NPCs never
  leave their place.
* **`busy`** is said when the person is with somebody else, `lost` begins a run.
  After `lost` the stage goes on, unless the run leaves it: an escort can then be
  asked for again by talking to the person.
* **`time_limit`** 0 is none. It begins anew each time the stage is entered,
  also from itself. A stage that is complete but was not left still runs out.
* **`wait`** is 1 to 60 seconds; what is worked out beyond that is used as the
  nearest possible, and 0 does not wait. A way from a `talk` to a `wait` is an
  error, whether or not the conversation could be over by then.
* **`once`** is stored as a number for each `choice`, one bit for each answer, in
  a variable of the story from `FIRST_ONCE_VAR` on: 0x8000 and the id of the box.
  The answers are counted by their place, so moving them in a released story
  moves what is gone, too. Own variables stay below. It is stored when the answer
  is chosen, whatever comes after it.
* **Regard** is one number for each character and person or NPC, for all stories
  together. `change_regard` adds to it.
* **`share`**: whoever joins begins at `start` without a conversation, so the way
  from there to the first stage must not need one; that is an error. They must
  fulfil what the quest requires, but not what the `talk` before `start` asks for.
* **Pieces** cannot have entries, stages, `start`, `finish`, answers that are gone
  once, own variables, or an `is` that asks for a stage. They can use other pieces,
  `MAX_NESTING` deep.
* **`during: "before"`** is whenever `start` would not be refused: the quest is
  not active, all that it requires is done, and it is not done itself unless it
  is repeatable. A quest that has failed can be offered again.
* **An empty `and`** says yes, an empty `or` no, both with a warning; a `not`
  without an input is an error, like more than 32 value boxes behind each other.
* **`objective`** counts from 1. It is 0 while the quest is in no stage or in
  one with fewer objectives.
* **`requires`** is also checked by `start` and before an exchange that a
  `start` belongs to, whatever led there. Quests that are active already are
  not touched by it.
* **Lists of items** are objects: `"take": [ { "item": "flour_sack", "count": 2 } ]`.
  `count` may be left out and is then 1, also in objectives.
* **Topics**: of several entries without a topic that hold, only the one with
  the lowest story and node id counts. Next to entries with a topic it is
  offered as the last one, "Something else." (`OTHER_TOPIC`). A single entry
  begins at once, with or without a topic.
* **`collect`** counts what is carried now, so it can go down again, and items
  the character already has count at once.
* **`stage_ready`** is false for a stage without objectives. It stays true
  while the quest waits in a stage whose `done` leads nowhere: that is how
  "go back and report" is made.
* **`stage` and `finish` while the quest is not active**, and a refused
  `start`, end the run with a fault. If they belong to an `exchange`, the run
  ends there, before anything is exchanged. A failed quest can be started again.
* **Starting again does not reset variables**; a story does that with `set`.
* **Loops**: an `exchange` does not count as waiting, nor does a stage that
  only collects, because everything may be there already.
* **Further errors**: an output that leads to an entry, `shop` for somebody
  who sells nothing, a list that is empty or has more than 32 parts, written
  counts and weights of 0, undeclared variables, unknown `{...}` in a text.
* **Further warnings**: empty texts, an exchange of nothing, a `done` on a
  stage without objectives, a quest without `start` or without `finish`.
* **Several wrong values inside one node**: only the first is reported, until
  it is corrected. Unknown fields of the node itself are all reported.
