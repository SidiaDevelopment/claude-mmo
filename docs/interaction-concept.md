# Talking to the townsfolk: concept

Status: proposal, nothing built. Once decided, the agreed parts move into
`architecture.md` and `decisions.md`.

## What it is for

A person who does not program can give any townsperson or NPC something to
say and do: greetings that depend on the hour or the weather, questions with
answers to choose from, a shop, small errands with a reward. They write one
text file per person, save it, and it works in the game.

## The proposal in one paragraph

Each person gets a **talk file**, written in a small language of our own
that reads like a screenplay. The files live with the other game data and
are read **only by the server**. The server checks every file when it
starts, runs the conversations, and decides everything that happens in
them. The client only shows the lines and sends back which answer was
clicked.

## What a talk file looks like

```
# data/talk/baker.talk
person baker

== start
if hour < 6 or hour >= 18
    Osric: The oven is cold. Come back in the morning.
    end

if not met
    Osric: A new face! I am Osric. Best bread in the harbour.
    set met
else
    Osric: Back again, {player}?

choice
    "What do you sell?"                      -> wares
    "Do you need a hand?"   if not done flour -> flour
    "Goodbye."                               -> end

== wares
shop bread, sweet_roll, health_potion

== flour
if has flour_sack 2
    Osric: That is the flour! Here, for your trouble.
    exchange
        take flour_sack 2
        give gold 40
        give sweet_roll 3
        finish flour
    end
Osric: The miller owes me two sacks of flour. Would you fetch them?
choice
    "I will."      -> accept
    "Not today."   -> end

== accept
begin flour
Osric: Bless you. The mill is up the hill, past the stream.
```

The whole language:

| Piece | Meaning |
|---|---|
| `== name` | A section. A conversation begins at `start`. |
| `Name: text` | The person says a line. `{player}` and similar are filled in. |
| `choice` | Answers the player can click. Each may have an `if`. |
| `-> name`, `end` | Go to a section, or end the conversation. |
| `if` / `else` | Depends on: hour, weather, level, gold, carried items, things remembered, errands, a dice roll. |
| `set`, `clear`, `count` | Remember something about this player (per person or for the whole world). |
| `begin`, `finish`, `done` | Errands: start one, complete one, ask whether it is done. |
| `shop` | Open the shop window with these goods. |
| `exchange` | Take and give items, gold and experience, all or nothing. |

There are deliberately no loops, no arithmetic beyond counting, and no way
to call other programs.

## Why our own small language and not Lua or similar

| | Own small language | General scripting (Lua, Rhai) |
|---|---|---|
| Who can write it | Anyone who can write a dialogue | Somebody who programs |
| Mistakes found | When the server starts, with file and line | Mostly when a player reaches that line |
| Can it stall the world | No: it cannot loop | Yes, unless fenced in with effort |
| Can it duplicate items | No: only `exchange` moves things | Only as careful as each script's author |
| Can it do anything at all | No, only what the table above lists | Yes |

The last row is the price. When the language cannot express something, a
programmer adds a new word to it (for example `teleport` or `play_sound`).
That is slower than scripting it, but every word is then safe for everyone
who uses it. A general scripting language can still be added later for
special events without changing the talk files.

## How it respects the rules of the project

- **The server decides.** The client sends "talk to this person" and "I
  pick answer 2". It never sends a line, a reward or a section name. The
  server checks that the player is close enough, alive, and that answer 2
  was really on offer.
- **Nothing is lost or duplicated.** An `exchange` is one database
  transaction, like a purchase today, and is written to the audit table. The
  memory that an errand is finished is saved in the same transaction as its
  reward, so a crash can never give the reward twice or not at all.
- **The world never waits.** A conversation is a bookmark ("player X is at
  line 14 of the baker") that the server moves forward when an answer
  arrives. While an `exchange` is being saved the conversation waits, the
  world does not.
- **Hostile messages do no harm.** Unknown answers, talking from far away
  or flooding are refused; a conversation ends by itself after a while
  without an answer.
- **Data files.** Talk files are data like items and maps. Item names,
  person names, sections and errands are all checked at start: a typo stops
  the server with a message such as `baker.talk line 23: no item
  "flour_sak"`. The quick check (`mmo check`) runs the same test.

## What happens in the world

- The player clicks a person within a few metres. The person stops, turns to
  the player and stays while somebody is talking to them, at most about a
  minute past their schedule; then they excuse themselves and walk on.
- Several players can talk to the same person at once; each has their own
  conversation.
- Walking away, fighting, dying, changing map or logging out ends it.
- People who are indoors or asleep cannot be talked to. Their file can
  greet differently by hour and weather.
- A person without a talk file says one of a few general lines for their
  role, so nobody is mute.

## What has to be built

1. **Language and checker** in its own crate, without networking or
   database (like the item rules): reads the files, reports mistakes.
2. **Protocol** (new version): talk to, pick an answer, leave; and from the
   server: a line, the answers on offer, open shop, ended.
3. **Server**: conversations in the world simulation, the townsperson
   pausing, the `exchange` through the existing transaction path.
4. **Database**: a table for what is remembered per character, and the
   errands.
5. **Client**: a dialogue window (by the UI session), a marker over people
   who have something to say, an errand list.
6. **Tools**: `mmo talk check` to test files without starting anything, and
   a reload command for a running development server so a writer sees a
   change in seconds.

Suggested order: first lines, choices, memory and the shop (the existing
merchant moves to a talk file); then exchanges and errands; then the editor
view and other triggers (entering a place, using an object) with the same
language.

## Open decisions

1. Own small language (recommended) or a general scripting language.
2. Errands with rewards in the first version, or talk and shops first.
3. Whether a person interrupts their routine while spoken to (recommended:
   yes, limited to about a minute).
4. Who writes the files: by hand in a text editor, in our editor, or
   written by AI and only reviewed (as with the effects).
