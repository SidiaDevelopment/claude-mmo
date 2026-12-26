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
| The files as they are, for the editor | `GameData::load_with_story_files(dir)?` → `StoryFiles { files, keys, names, titles }` |
| Reading and writing one file | `file::parse(key, text)` → `Parsed { story, problems }`, `StoryFile::to_json()` |
| Checking while somebody edits | `check(&story_file, &names)` → `Vec<Problem>`, errors and warnings |
| Stories in plain English | `Words::new(&story_file, &titles)`; `StoryFiles::titles` has the names |
| One story told in order | `outline(&story_file, &titles)` → `Outline` |
| The storylines, and changing them | `overview(files, &titles)` → `Overview`; `put_in_line`, `rename_line`, `require`, `remove_requirement` |
| Making a story runnable | `compile(&story_file, &names)` → `(Story, warnings)` or all problems |
| What begins | `Stories::talk`, `on_kill`, `on_pickup`, and `ready` of quest events |
| Running | `Run::talk`, `Run::silent`, `advance` → `Turn { run, effects, visited }` |
| Quests of one character | `QuestBook::change`, `happened`, `status`; stored per story as `Quest` |
| A pretended character, "try it" | `Sandbox` |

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
    character.quests.change(stories, flour, step, |_item| 0).unwrap();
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
   story, or a stored run or stage that no longer fits it.

10. **Before a waiting `Run::silent` begins, ask `Stories::is_due`**: a run
    before it may have moved the quest on, and the entry then belongs to a part
    of the quest that is over.
11. **`View::objective`** is `QuestBook::objective`.

The weather is `story::Weather`; the server translates it from
`worldclock::weather::State` (same names, `Thunderstorm` is `Storm`).

To be stored: per character and story a `Quest` (phase, stage, counts), and per
character, story and variable an `i32`. A `Run` is serialisable, but a
conversation need not survive a restart.

## For the editor

* Keep `StoryFile`s, not `Story`s. After each edit set
  `names.stories[key] = KnownStory::of(&file)` and call `check`; do it for the
  other stories too if stages or the id changed.
* Write a file back only if `Parsed::problems` was empty: nodes that could not
  be read are missing from it.
  Do the same with `titles.stories[key] = StoryTitle::of(&file)`.
* `Kind::NAMES` lists all kinds, `Check::NAMES` everything that a `check` can
  ask, `Turn::visited` the nodes a try-out went through.
* `Kind::is_entry`, `is_logic`, `leads_to` (outputs), `asks` (attached logic
  boxes), `change_asked` (boxes that are deleted or copied); `Check::vars`,
  `vars_mut`; `StoryFile::node`, `other_stories`, `rename_story` (checks and
  `requires`).
* "Try it": `Story::answers(&view, dice)` says yes or no for every logic box,
  by node id, for example with `Sandbox::view`; `Story::why_not(entry, &view,
  dice)` says why an entry is not offered, or None if it is.
* All of these also work on stories with mistakes, except `Story::answers` and
  `Story::why_not`, which need a compiled one.

Words, the outline and the storylines:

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
assert_eq!(words.logic_box(&words.node(NodeId(41)).unwrap().kind).unwrap(), "both are so");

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
* **`chance`** has a `value` but no `op`. A logic box is asked at most once for
  each condition pin, so one `chance` attached twice is one roll. Two pins
  that ask the same box are two rolls.
* **`and` and `or`** stop at the first input that decides.
* **`quest`, `weather`, `stage` and `stage_ready`** take only `=` and `!=`.
* **A `value` that is a variable** always means one of the same story.
* **`during: "before"`** is whenever `start` would not be refused: the quest is
  not active, all that it requires is done, and it is not done itself unless it
  is repeatable. A quest that has failed can be offered again.
* **An empty `and`** says yes, an empty `or` no, both with a warning; a `not`
  without an input is an error, like more than 32 logic boxes behind each other.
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
  who sells nothing, a list that is empty or has more than 32 parts, counts and
  weights of 0, undeclared variables, unknown `{...}` in a text.
* **Further warnings**: empty texts, an exchange of nothing, a `done` on a
  stage without objectives, a quest without `start` or without `finish`.
* **Several wrong values inside one node**: only the first is reported, until
  it is corrected. Unknown fields of the node itself are all reported.
