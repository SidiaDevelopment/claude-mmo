# Localisation ("loca"): concept

Status: proposal, nothing built. Written for stories first, but meant for
every text a player reads.

## Aims

* A writer keeps writing in one language, right in the box, and never
  manages text keys by hand.
* Every player sees the game in their own language, also two players
  standing next to each other.
* A changed sentence is noticed: its translations are marked as outdated,
  never silently wrong.
* Translations can be drafted by AI, corrected by a person, or sent out as
  a spreadsheet, and the editor shows how far each language is.

## Where the words live

**The source language stays where it is written.** A line in a story file,
the name of an item in `data/items.toml`, the caption of a button in a
panel: all stay in the file that defines the thing, in the source language
(English today).

**Every text gets its address by itself.** Things already have permanent
numbers (decision 21), and boxes in a story have numbers that are never
reused. So the address of a text follows from where it is:

| Text | Address |
|---|---|
| line of box 23 in story 3 | `story 3 / box 23 / text` |
| second answer of box 46 | `story 3 / box 46 / answer 2` |
| name of item 13 | `item 13 / name` |
| name of townsperson 3, their role | `person 3 / name`, `person 3 / role` |
| caption of a button in a panel | `panel shop / element buy / text` |

Nobody invents or types these. Moving a box or renaming a story's key does
not change them; deleting a box retires its addresses for good.

**Translations are separate files per language**, next to the data:
`data/loca/<language>/stories/<story>.json`, `.../items.json` and so on.
Each entry holds the address, the translation, a fingerprint of the source
sentence it was made from, and its state:

| State | Meaning |
|---|---|
| missing | no translation yet: the source language is shown |
| draft | translated by machine, not yet read by a person |
| done | translated or approved by a person |
| outdated | the source sentence changed since (the fingerprint differs): the old translation is still shown, and marked for review |

Files are readable text, one entry per line group, sorted by address, so
changes can be reviewed and merged. When the game or the server loads them
they become one table per language, looked up by number.

## Who turns addresses into words: the client

Today the server sends a line as finished text. With localisation it sends
**the address and the values to fill in**, and each client puts the
sentence together in its own language:

```
TalkLine { text: story 3 / box 23 / text, values: [3] }
```

* Two players in one party can read different languages.
* The server needs no language files and no language setting per player.
* It is the same principle as decision 21: numbers on the network, words on
  the screen.
* What players type (chat, names of characters and guilds) is never
  translated.

The price: all story texts ship with the game, so someone could read ahead
in the files. That is already true for item and monster data.

## What a sentence can contain

* **Values**: `{player}`, a number box `{box:12}`. A translation must use
  the same ones; the check refuses a translation that drops or invents one.
* **Names of things**: `{item:13}`, `{monster:1}`, `{person:3}` insert the
  translated name, so a renamed item is renamed everywhere.
* **Number forms**: `{box:12|one wolf|# wolves}` picks the form by the
  number, with as many forms as the language has (Russian needs three,
  Japanese one).
* **Grammar of names** (needed for German and most other languages): a name
  can have forms in a language file, for example its article and cases, and
  a sentence asks for one: `{item:13|accusative}`. A language that needs no
  forms has none; English mostly does not.
* **Speaker's and player's gender**, where a language needs it, as a choice
  like the number forms. Only if characters get a gender at all.

## In the editor

* **A language switch** at the top: every box, the outline, "Try it" and
  the storylines overview show the chosen language; missing texts are shown
  in the source language in a different colour.
* **A "Languages" view**: per language and story how much is missing, draft,
  done or outdated; a table with source and translation side by side,
  filtered to what needs work; the box a sentence belongs to one click
  away, because a translator needs to see who says it and what was said
  before.
* **Draft by AI**: fills what is missing or outdated for a story or a whole
  language as "draft", with the conversation around each line and a word
  list as context.
* **A word list per language** (glossary): names and fixed terms with their
  agreed translation, used by the AI drafts and checked against (a
  translation that calls the "Meadow" something else in two places is
  listed).
* **Spreadsheet out and in**: one language as a table (address, context,
  source, translation, state) for a translator who does not use the editor;
  importing it back updates only what fits and reports the rest.
* **Checks**, also in `mmo stories`: missing values, unknown forms, texts
  much longer than the source (answers and buttons have little room), and
  an untranslated language that is marked as released.
* **Pretend language**: shows every text lengthened by a third and with
  accented letters, to find windows that are too small and texts that are
  not translatable at all, before any real translation exists.

## Beyond stories

The same files and the same view cover: names and descriptions of items,
monsters, skills, people, places and maps; the panels of the interface
(their elements have names already); notices and error messages of the
server (sent as an address with values, like lines); the help texts.

Later, a voice recording for a line can be filed under the same address.

## What has to change

1. Text addresses in the story crate and the data holders (derived, nothing
   new in the files).
2. Protocol: lines, answers, notices and server messages as address plus
   values in place of text.
3. A loca crate: the language files, the forms, putting a sentence together,
   the checks.
4. The client: a language setting, loading its language, fonts that have
   the needed letters (Cyrillic, Greek and East Asian scripts need more
   than the present font).
5. The editor: the switch, the "Languages" view, drafts, spreadsheet out
   and in, the pretend language.

A sensible order: addresses and protocol first (cheap now, expensive once
many stories exist), then the language files with the checks and the
pretend language, then the editor view, then the first real language.

## Decisions to make

1. Which language comes first after English. German would test articles
   and cases early.
2. Whether AI drafts are wanted, and whether a draft may be shown to
   players or only "done" texts.
3. How far grammar of names should go at first: only number forms, or
   articles and cases too.
4. Whether characters get a gender that sentences can refer to.
