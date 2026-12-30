# The editor

`mmo-editor` is the tool for the parts of the game that are data: the screens
of the interface, the effects (see [Effects](#effects)), what persons say
and quests (see [Stories](#stories)), and the maps (see [Maps](#maps)).

```
cargo run -p editor
```

It opens the screens in `assets/ui` (`--folder` names another folder) and
starts with `hud`, the screen in the world; `--screen death` starts with a
panel.

## The window

The window is the same whatever is worked on:

* **Menus** at the top. File: new panel, save, save all, close the tab, show
  the file in Explorer. Edit: undo, redo, and cut, copy, paste, duplicate,
  rename and delete for the chosen element. View: show and hide the Project
  panel and the Inspector, and what the open file has to show (snapping and
  outlines for a screen, the views and the light for an effect). Help: the
  keyboard shortcuts of what is open.
* **Project** at the left: the folders `assets` and `data` as a tree. A click
  on a folder opens it; a click on a screen, a component, `styles`, an effect,
  a story or a map opens that
  file in the middle. The variants of an effect are under it. A picture
  (`.png`), a model (`.gltf`, `.glb`) and a sound (`.wav`) open to be looked
  at: the picture with its size, the model in a scene that the mouse turns,
  the sound as its wave (the editor plays no sound). Files the editor has
  nothing to open with (tables) are listed greyed. A dot marks a file with changes that are not saved, a "!" one with
  errors or warnings; the mouse over a row says what the file is. "Search
  files" lists the files with those letters in their names, from all folders.
  Right click: open, show in Explorer, copy the path; rename, duplicate and
  delete for a file, "New folder…" for a folder. Components,
  effects and pieces have an id in their file that never changes, and that is
  what uses them by: they can be renamed and moved into subfolders, here or in
  Explorer, and no other file changes. A copy made here gets an id of its own;
  one made in Explorer has the same id as its original, and is marked with an
  error that names both files. What is still used cannot be deleted, and the
  editor says by what. An effect takes its variants along. For every other
  file, what names it elsewhere is not changed. What is
  deleted goes to the recycle bin. The screens have to be saved before one of
  their files is renamed, copied or deleted. `hud`, `styles` and the tables
  of the game cannot be renamed or deleted here. Files that are put into
  the folders or taken away while the editor is open follow by themselves.
* **Tabs** above the middle: one for every file that was opened. A click
  brings a file to the front, the cross (or the middle button, or Ctrl+W)
  closes it; the cross is a dot while the file has changes.
* **Inspector** at the right: the fields of what is chosen.
* **The line at the bottom**: what last happened, and at the right the open
  file and what the workspace measures (zoom, mouse, time).

The left and the right side can be made wider and narrower at their edges.
Closing a tab or the window with changes that are not saved asks first: save,
don't save, or cancel.

The Inspector of a picture or a sound has a part "Import": how large the
picture may be, whether it is compressed, has smaller versions, keeps its
pixels sharp and what it does outside of itself; whether a sound is made as
loud as the others and loses the silence at its ends. A change is written at
once, beside the file as `<name>.meta` if it differs from what the folder
says in `assets/import.json`, and "As its folder says" takes it away again.
The Inspector of a model shows what the import makes of it (points, the
triangles of its levels of detail) and what is wrong or unusual about the
file; View, "Level of detail" (or `--level 2`) shows one level, however
near the model is. `crates/engine/IMPORT.md` describes all of it. `--import-all` imports every
model and every picture of an effect without a window and stops.

A picture, a model or a sound that is open is read again when it changes on
disk: the file itself, its `.meta`, an `import.json` in a folder above it,
and for a model each picture it names (with the `.meta` and `import.json`
of those). The files are looked at once a second, with the folders of the
Project panel (`project::INTERVAL`), by their time and size; the camera and
the zoom stay as they are. A file that cannot be read just then (half
written) says so in the middle of the window and is shown again when it next
changes. `Open::look` and `sources` in `viewer.rs` are all of it.

A run without anything on the command line opens the files the last one had
open and lays the window out as it was (`.editor/session.json` beside the
assets, which is not checked in). `--open assets/models/barrel.glb` starts
with a file open, as a click on it would.

For whoever adds a workspace: `editor/src/shell.rs` is all of the above, and
`main.rs` hands a file to the workspace that opens it. A workspace gives the
shell what it can do (`can`), its tools (`toolbar`), its panels (`sides`) and
its middle (`center`), takes the commands of the menus (`run`), and says what
the Project panel shows beside its files (`marks`). `viewer.rs` is the
smallest example, `stories/mod.rs` the largest.

## Screens and panels

A screen is a tree of named elements. There are few types, and each does
one thing (see "Base elements" below): images, texts, buttons, bars, groups,
instances of components, and parts that the game still draws itself (the
action bar, the target, the party, the banner), which the editor shows as
dashed boxes. The format and the drawing are in `crates/interface`; the
client and the editor draw a screen with the same code.

There are two sorts, both in the Project panel:

* `hud` (`assets/ui/hud.json`) is on the screen all the time in the world.
* **Panels** (`assets/ui/panels/*.json`) are the windows: the inventory, the
  shop, a trade, the menu, the login and so on. The game reads a panel from
  its file when it is first shown and forgets it once a frame goes by without
  it. Several can be on the screen at once.

A panel has the frame, the fixed words and the buttons of a window. What
changes with the game (the places of the bag, a list of friends, a field to
type in) is a game part: a box in the panel that the game fills. Move and
resize the box; what is in it is code.

"New panel…" in the File menu (or "+" in the Project panel) makes one with a
frame and a title. For the game to show it:

1. Save it. It is `assets/ui/panels/<name>.json`.
2. Give it an entry in `PANELS` in `crates/interface/src/panels.rs`, with the
   values, actions and parts the game offers it (the editor then offers them
   too, with samples).
3. In the client, call `ui::window::show(ctx, "<name>", &values, body)` in
   every frame it is to be shown (`sheet` instead for one that blocks
   everything behind it). It returns the actions of the buttons that were
   clicked; `body` draws the game parts. `client/src/ui/shop.rs` is a short
   example.

## Base elements

As in Unity, what is seen and what does something are apart, and bigger
pieces are put together from them:

* **Image**: a picture. Its look is a box or a line of the styles, or a fixed
  shape (`coin`, `cross`, `medallion`). It can have a colour of its own.
* **Text**: words, with values of the game in braces.
* **Button**: only the place to click, with what the game does then. It has
  two fields that take other elements, "Image" and "Label": drag an image
  and a text onto them from the list of elements (or choose them). The
  button lays its colours over them while the mouse is on it, while it is
  pressed and while it is lit, and fades them while it does not work.
* **Bar**: only the value (0 to 1). Its field "Fill" takes an image, which
  is shown that much of its width.
* **Group**: holds elements together.

"Fills" under "Transform" lets an element be as wide or as high as what it is
in: that is how the face of a button follows the size of the button.

## Scripts

A script is code of the game that works with elements of a screen without
knowing their names. It says which elements it needs, its slots; under
"Script" an element is given a script, and the elements are dragged from the
list onto its slots (or chosen). A slot takes only what fits: a button slot
takes a button, or an instance that holds one. The problems list names an
empty slot, one whose element is gone, and a button that nothing listens to.

A script is declared in `crates/interface/src/script.rs`:

```rust
script! {
    pub struct Leaving = "leaving" at "Popup/LeavingView",
        "The countdown before the character leaves the world" {
        title: Text, "Where to, and in how many seconds";
        cancel: Button, "Stops leaving";
        quit_now: Button, "Closes the game at once";
    }
}
```

and added to `SCRIPTS` there. `"leaving"` is what screen files call it;
`at` is where the editor lists it and under which name, with folders, and can
be changed at any time. Every panel and the screen in the world has
one for its buttons; buttons have no actions by name any more. The client asks its slots
(`client/src/ui/leaving.rs`): `script.cancel.clicked(&sheet.clicked)`,
`Values::new().put(&script.title, ...)`. A new script or slot needs the
editor and the game built again; what is in a slot does not.

An image shows either a drawn look of the styles or a picture file: any PNG
in `assets/ui/images` is in its "Picture" list (a file put there while the
editor is open appears by itself, and a changed file is read again). The
colour tints the picture, also the colours a button lays over it. "Borders"
(left, top, right, bottom, in points of the picture) keep their size when the
picture is stretched, so one small frame serves at every size.

"Arranged" under "Children" lets any element put what it holds in a
row, in a column or in a grid, with a gap and a padding: a row of buttons, a
list, the slots of a bag. The order is that of the list of elements, and
their own positions do not count then. In a row, one that fills the height
is as high as the row; in a column, one that fills the width is as wide.

What used to be one element each is a component made of these, in
`assets/ui/components`: `button`, `main_button`, `confirm_button`,
`danger_button`, `close_button` (a button, an image, a text or a cross),
`bar` (a bar, a groove, a fill, a text) and `badge` (a medallion and two
texts). Open one to see how it is made, change it for every screen, or make
your own from the base elements.

## Components

A component is a piece that is made once and used in many places: a title bar, a
row of a list, a whole notice. It is a file of its own,
in `assets/ui/components` or a folder in it (`.component`, JSON, like the screens). A screen, or another
component, has *instances* of it: elements that only say which component and where it
stands: `"component"` is the id of the component, `"component_name"` its name for
people, which is brought up to date whenever the editor writes the file. Change the component and every instance changes with it, in the editor and
in a running game.

* **Make one:** right click an element, "Make a component of it". The element and
  all that is in it become the component, and an instance of it stays where it was.
* **Use it:** drag a component from the Project panel (`ui/components`) onto
  the screen.
* **Change it:** click it there (or "Open component" on an instance). It is
  worked on like a screen of its own size; saving updates everything.
* **Let go of it:** "Unpack" on an instance puts the elements of the component there
  as a group that no longer follows it.

An instance is moved, sized and named like any element, but what is in it is
changed in the component. A few things it has of its own, under "In this
instance": the words of its texts, what its buttons do and when they are lit
or work, the value of its bar, the colour of an image that has one. "reset"
makes one as in the component again. Components can hold instances of other
components; one that would hold itself shows nothing.

## Styles

The looks of images are in `assets/ui/styles.json`: boxes (a fill, a band, a
rim, corners, a shadow) and lines. An image names its look; `styles` in the
Project panel (`ui/styles.json`) opens the page where they are changed: the
list at the left below the files, the colours and widths of the chosen one at
the right, and samples in the middle.

* "New style" makes a copy of the chosen style under a new name. Elements
  Images choose it under "Look" in their fields; "Edit" there opens it.
* The styles the game was built with (`panel`, `slot`, `groove`, `main_button` and so on)
  can be changed and put back, but not deleted. A file only changes them
  and adds to them.
* A running game reads the file again when it is saved.

What the game draws itself (the places of the bag, the chat, the fields of
lists) does not follow the styles yet.

`mmo-editor --tidy` writes all files again as the editor saves them, after a
file was changed by hand.

## Working on a screen

* **Left, below the files ("Hierarchy"):** the elements. Later in the list is drawn in
  front. Drag an element to another place, or onto a frame or group to put it
  in. Double click or F2 renames. The triangle hides what is in an element.
* **Middle:** the screen for a window of 2560 x 1440. Click to choose; again
  on the same spot chooses what is below. Drag to move, pull a corner or side
  to resize; edges and middles snap to the neighbours (Alt: not, Shift: steps
  of 10). Scroll zooms, the middle button or Space with a drag moves the
  view, F fits it again. Right click: a menu, with "Add here". Double click
  on a text goes to its words.
* **Right:** the fields of the chosen element ("Transform" first; "Script",
  "Children" and "Visibility" are only there once the element is given them
  with "Add behaviour" below, whose list can be searched, and the cross takes
  them away again), or under "Preview values" the
  values the screen is shown with: change them to see a long name, an empty
  bar, a state in which something is hidden. They are not saved.
* **Top, below the menus:** add an element, snapping, outlines of everything,
  the shape of the window (to see how the anchors hold), and the zoom.

A running game reads a file again when it changes: save, and look at the
game.

## Places

An element is placed from a point (the anchor: one of nine) of the element it
is in; the same point of the element is put there, moved by the position. An
element at the bottom right with the position -16, -16 stays 16 from that
corner in every window. With "Placed from", an element is placed from a point
of another element instead, for example below it. Moving an element on the
screen or in the list never changes where it is; the numbers follow.

## References

Every element has a reference: the name of the screen and the names on the
way to it, as in `hud/own/health` or `death/notice/respawn`. The editor shows
it at the top right, with a button to copy it. Renaming or moving an element
keeps what hangs on it. Use references to name elements to someone who is to
change them, and in code (`Screen::find`, without the name of the screen).

## What the game offers

Values, actions of buttons and parts are listed with the samples the editor
shows: for `hud` in `crates/interface/src/hud.rs`, for a panel in its entry
in `panels.rs`. The client gives the real ones (`client/src/ui/hud.rs`).
Something new for a screen to show is added in both places.

## Effects

An effect is a `.vfx` file in `assets/vfx` (its pictures are in
`assets/vfx/pictures`); `crates/vfx/VFX.md` describes the file. Effects are
written by an AI and their files are not changed here: the workspace is for
looking at them. What an effect declares as its **variables** (a colour, a
size) can be set on the right, with a slider or a colour field each, and is
seen at once. Such settings are saved under a name as a **variant**, into
`NAME.variants` beside the file, which says by its id which effect it belongs to.
A variable that is not as the file says is shown brighter and has an arrow
that puts it back; the variants of an effect are also listed under it
in the Project panel; what is set for an effect is kept while another one is looked at,
and lost when the editor is closed without saving it as a variant.
An effect has an id and a name in its file; the name can be changed and the file moved
without any harm. The game plays effects by id. `--effects-folder` names another folder, `--effect explosion` starts with an
effect, `--effect campfire:blue` with one of its variants, and `--set
smoke=2` or `--set flame=0.2,0.5,1` sets a variable as the panel would (for
pictures).

* **Left:** the Project panel; the effects are in `vfx`, each with its
  variants under it. One whose file has errors or warnings is marked; the
  mouse over it says what they are. A file that is put there or changed while
  the editor is open appears by itself, and the open one plays again from its
  beginning.
* **Middle:** the effect in a small scene: a ground with squares of one metre
  (blocks of five are a little lighter or darker), the caster at its middle,
  looking along +Z, and a post 12 m in front of it as the target. Drag turns
  the view, right drag moves it, the wheel zooms, F puts it back. "Near" (1)
  shows the caster, "Mid" (2) 8 m around it, "Far" (3) the caster, the target
  and 20 m around them. "Dusk" is dark enough for light to glow, "Day" is
  daylight. "Camera shake" lets the effect shake the view as in the game. A
  `dim` layer darkens the scene as it does the game's, as far as this camera is
  within its reach, and a `flash` layer fills this view with its light in the
  same way (the panels are not covered). Tab hides and shows everything but
  the scene.
* **Bottom ("Timeline"):** restart (Home), play and pause (Space), "Loop" (begins again once
  the last particles are gone), the speed, and the time: drag the slider or
  the timeline to go to any moment, the arrow keys step by a thirtieth of a
  second. The timeline has one bar for every layer from its start to its end.
  Click a bar to see only that layer; click it again, or "All layers", for all.
* **Right:** what the file says: the description, the length, the points, the
  main numbers of every layer, and the errors and warnings of the file and of
  the player.

The points of an effect are made up here, from the time of the effect alone,
so that every moment can be shown again:

* `origin` is the feet of the caster, `target` the foot of the post.
* `blade_base` and `blade_tip` are the ends of a blade of one metre that
  sweeps in a wide arc in front of the caster at the height of the chest,
  while the ribbons of the effect are shown (in the first third of a second
  if it has none). That is how a sword trail is seen without the game.
* Any other point is at the origin.

### Pictures of an effect

For checks, and for whoever writes an effect to see it. No window is shown.

```
mmo-editor --effect explosion --at 4.2 --picture shot.png
mmo-editor --effect explosion --view far --bare --times 0.5,2,3.9,4.2,4.6,6 --pictures shots
```

* `--at SECONDS` shows the effect standing at that time (with `--picture` and
  without it: at the middle of the effect).
* `--times A,B,... --pictures FOLDER` saves one picture for each time in one
  run, as `FOLDER/<effect>_<seconds>.png` with two digits before and after the
  point: `explosion_04.20.png`.
* `--bare` hides the panels: the picture is only the scene.
* `--view near|mid|far` chooses the view; `--distance M`, `--pitch DEG`,
  `--angle DEG` (0 is in front of the caster) and `--look-at X,Y,Z` (metres;
  the target is at `0,0,12`) set it exactly.
* `--day` is daylight, `--no-shake` leaves the camera still, `--solo LAYER`
  shows only the layer of that name, `--size 2560x1440` is the size of the
  picture.
* The errors and warnings of the file are printed. An effect that is not
  there, or never was without errors, ends the program with an error.

The same command gives the same picture. Which way each particle flies is
chosen by the engine when the effect is put at a time; should two runs ever
differ, it is in that.

## Automated checks

`mmo-editor --picture FILE` saves a picture of the editor and ends, without
showing a window; `--select own/health` chooses an element first,
`--outlines` shows all outlines.

## Stories

```
cargo run -p editor -- --story wolves_at_the_gate
```

or click a story in the Project panel (`data/stories`; `--data` names another
folder of game data). A story is shown as boxes with
lines between them. A story is a conversation with somebody, a quest, or
both. What the boxes mean and how a story runs is in
[docs/story-graphs.md](../docs/story-graphs.md); the format, the checks and
the rules are in `crates/story`, which the server uses as well.

### The window

* **Left:** the Project panel lists the stories and, in `pieces`, the pieces,
  with what has problems and what is not saved; "+" makes a new story or
  piece, a right click renames, duplicates or deletes one. Below the files:
  the pieces, to drag into a story, and the
  **outline**: the open
  story told as text, stage by stage, with a mark where something is wrong. A
  click shows the box that is told about.
* **Middle:** "Story" has the boxes of the open story, "Storylines" all quests
  and how they follow each other, "Rewards" what all quests give.
* **Right:** "Box" has the fields of what is chosen, "Story" the name, the
  quest, its storyline and the variables, "Find" searches, "Try it" plays the
  story.
* **Bottom:** the problems, checked after every change, and what a walk
  through the story has found. A click shows the box. A story with errors can
  be saved, but the game server refuses to start with it.
* "Wide" (W) hides the panels at the sides. The **small map** in the corner
  shows all boxes as dots, the lanes, and what is on the screen as a frame:
  click or drag in it to go somewhere, M hides it.

### Lines and slots

* **What happens:** solid lines from the dots at the right of a box to the dot
  at the left of the next one. Green is where it begins, blue a conversation,
  red the quest, dashed yellow what happens without a conversation. An empty
  dot leads nowhere: there it ends.
* **Values:** thin dotted lines into the squares and diamonds at the left or
  the top of a box. Each kind of value has its colour: number, item, monster,
  person, yes or no. The legend below the canvas shows them.

Everything a box needs to know is a **slot**, a row with a pin in the colour
of its kind. With nothing attached, the value is set right on the box: a list
to search for an item, monster, person, place or story, a field for a number
(Enter or a click elsewhere takes it, Escape does not). With a line attached,
the row says what feeds it, for example `60 + 20 x "killed by night"`. The tab
"Box" at the right has the same fields. When the canvas is far away the fields
turn into plain text; zoom in to change them.

### Value boxes

The small round boxes give a value to the slots they are attached to: a
number, an item, a monster, a person, a variable, how many of an item are
carried, the hour, a sum. The violet ones answer yes or no: they compare two
numbers, look at the weather or a quest, or join others with **and**, **or**
and **not**. A box can feed any number of slots. The olive box in the flow,
"Remember", writes a variable.

* **Get one:** drag from the pin of a slot to an empty place. The menu offers
  only what fits, and attaches it. Or right click anywhere for all boxes; type
  to search.
* **Attach one:** drag from its pin to a slot, or the other way. Pins that fit
  light up; dropped elsewhere, the editor says why not.
* **Turn a value into a box:** drag it off its slot, or right click the slot,
  "Turn into a box". If the same value is written in other slots of the story
  as well, the editor asks: only this one, or all of them.
* **And back:** right click the slot, "Write into the slot"; for all slots of
  a box, right click the box, "Write into its slots".
* **Detach:** Alt and a click on the pin, or a click on the line and Del.
* **Ready made conditions** in the menu place several boxes at once, already
  attached to each other: "Carries at least ...", "Variable is at least ...",
  "Level is at least ...", "Between these hours".

Some numbers must be known when the game server loads the story, such as how
many wolves a stage asks for. Only a box with a fixed number can feed those;
the editor says so when something else is dropped there.

A reward that depends on a variable: at "gold" of a "Take and give", drag from
the pin to an empty place and take "Calculate", 60, "+". From its second pin
drag again, "Calculate", 20, "x", and from the second pin of that one
"Variable", "killed by night". The row at "gold" now says what is paid, and
"Try it" shows the amount.

A condition goes to the diamond of "Spoken to", "Monster killed", "Item
received", "Decide" or an answer. An empty one means always. For "at least 3
killed by night and a pelt" drag from the diamond to an empty place, "Variable
is at least ..."; right click, "Carries at least ...", and drag from the
diamond below it to the diamond that is taken already. The editor asks how the
two belong together: **and**, **or**, or **replace**. A third condition goes to
the free diamond that an "and" or "or" always has. The mouse over a diamond
says the whole condition as a sentence and lights up all that belongs to it.

### A quest along its stages

The stages stand in a row from "Start the quest" to "End the quest", joined
by a thick line. Below each stage is its **lane**: what a player can do or say
in this stage. Further lanes are "Before it begins", "At any time while it is
active", "After it is done", "After it has failed" and "Always, whether there
is a quest or not". A story without a quest has only "Always".

The lane is a field of the box that begins something ("In which part of the
quest" in the inspector), and is drawn from it. Dragging such a box into another lane
changes the field, and all that follows it comes along; a new box belongs to
the lane it is made in. For the end of a stage there is the choice "when all
objectives are met". "Tidy up" puts everything into its lane.

### Stages with a time, a companion or a place

A stage can ask to go to a place or an area, to use an object, or to bring a
person somewhere. Areas, objects and named places come from the map and are
chosen from lists. Two more outputs appear where they are needed:

* **"time ran out"**, once "seconds for it" is above 0 (0 means no limit);
* **"lost on the way"**, once a person is to be brought somewhere. "While busy
  with another" is what that person says while they walk with somebody else.

"Area entered" and "Object used" begin something like "Spoken to" does. "Wait"
lets seconds pass between two boxes, outside of a conversation. "Change regard"
says what a person thinks of the player from then on (-100 to 100), and the
value box "regard of" gives it back. An answer can be ticked "only once", a
quest "Shared with the party".

### Groups and notes

Choose some boxes and press **Ctrl+G**: they get a coloured frame with a name,
which is written at the right with its colour. Drag the bar of the frame to
move all of it; drag a box into it or out of it. The triangle **folds** the
group into one block that shows only the lines that lead in and out; it, or a
double click on the block, unfolds it again. "Fold all" above the canvas does so with all groups. To
look at something in a folded group, the outline, the search and "Try it" open
it for the moment. Deleting a group keeps its boxes. "Tidy up" keeps the boxes
of a group together.

A **note** is free text on the canvas: right click, "A note: free text". Drag
it, drag its lower right corner, and choose a colour at the right. Lines go
over it. Neither groups nor notes change anything in the game.

### Pieces

A piece is a group of boxes that several stories use, like "Take it and pay".
It has **inputs**, which each story fills, an entrance, and named ways out.

* **Use one:** drag it from the left (the Project panel or "Pieces") into the story, or right
  click, and take it from the menu. Its box has a slot for each input and a
  dot for each way out. A double click opens the piece.
* **Make one:** "New piece", or choose boxes in a story, right click, "Make a
  piece of it...". What they got from elsewhere becomes inputs, and where they
  led to becomes ways out. If that cannot be, for example with a stage in it,
  the editor says why and changes nothing.
* **Change one:** its tab "Piece" has the inputs, what they take and what is in
  them at first, and where the piece is used. When inputs or ways out were
  changed, the boxes in the stories do not fit any more. Nothing is lost by
  that; "Bring them up to date" adds what is new, and says first what would
  be dropped.

Stories go by the id of a piece, which is in its file and never changes. So a
piece, its key and its file can be renamed and moved; the name of the piece
that is written in a story is for people, and follows when that story is
saved. A duplicate is another piece with an id of its own. A piece that is
still used is not deleted.

Problems inside a piece are shown at the piece. A piece that was just made
from a story is saved together with it.

### Search

**Ctrl+F** searches in the open story, **Ctrl+Shift+F** in all stories and
pieces: names, texts, numbers of boxes. A click on a result opens the story and
shows the box, and the list stays. **"Where is this used?"** lists every place
of an item, monster, person, place, area, object, variable or piece; it is in
the menu of a slot (right click) and at the right.

### Storylines

Every storyline is a row of cards: name, who offers the quest, recommended
level, the stages in short, the rewards, and a mark for problems. Below are
the quests without a storyline, and the stories that are only talk.

* Drag a card to another place in its row or into another row.
* Drag from the circle at the right edge of a card to another card: that
  quest can begin only after this one is done. Click the arrow and press Del
  to take that back. What would go round in a circle is refused.
* Double click on a card opens the story, on the name of a row renames it.
* "+ New storyline" adds an empty row. It is kept once a quest is in it.

To put a new quest into a storyline: "New story…" (the "+" of the Project panel), tick "It is a quest", go to
"Storylines", drag its card from "Quests without a storyline" to its place,
and draw the arrow from the quest before. The tab "Story" has the same as
fields. A change to several stories is one step for Ctrl+Z.

### Rewards

A table of all quests by storyline: level, gold, experience and items, with a
sum below each storyline. If a quest can end in several ways, the sum says
from where to where. Drag a number, or click it and write; Ctrl+Z takes it
back. An amount that is worked out while the quest is played stands there as a
sentence and is changed at its box, a click on the number of the box goes
there. "Save all" writes the stories.

"Write it" makes a file for a spreadsheet, "Read it" takes over the levels and
numbers that were changed in it. If a row does not fit, the editor says which
and why, and changes nothing at all.

### A small quest

1. "New story…" in the "+" of the Project panel, a name, tick "It is a quest".
2. Right click in the lane "Before it begins", "Spoken to". At the right
   choose who, and write what the player chooses ("Do you need help?").
3. Drag from the dot of that box to an empty place, choose "Line", and write
   what is said. In the same way add "Answers" with "Yes" and "No".
4. From the dot of "Yes" drag to an empty place: "Start the quest", and from
   there "Stage": what the quest log says, and an objective such as killing
   three wolves.
5. In the lane of the stage a second "Spoken to" for the reward, "when all
   objectives are met". Then a "Line", "Take and give" (gold, items,
   experience), and from "it went through" to "End the quest". Lead "it was
   not possible" to a line that says the bag is full.
6. "Try it", see below. "Tidy up" puts the boxes in order; Ctrl+S saves. The
   server reads stories when it starts.

### Try it

Speak to persons, kill, pick up, go somewhere, and answer. The way that was
taken is lit up. Every value box and every line of a value shows what it is
for the pretended character: the number, the name, yes in green or no in red.
It changes at once with their level, gold, bag, hour or weather. What is not
offered now is pale, and the mouse over it says why: another part of the
quest, a condition that says no, or a quest that has to be done before. Other
quests can be set to done. Nothing of this touches the game or its database.

* **A whole storyline.** With "With all other stories" the pretended character
  stays the same when another story is opened. Under "The whole storyline",
  "To its start" plays all quests before one, and stops where it can begin.
* **Back.** Moments worth going back to are kept under "Go back to", among
  them the start and end of each quest; "Remember this moment" adds one. "One
  step back" takes back the last step.
* **Time.** What is left for a stage or a wait is shown; let a second, ten, a
  minute pass, or all of it.
* **More to do:** enter an area, use an object, say that the companion has
  arrived or is lost, leave the game and return, change what somebody thinks
  of the player, and let a member of the party join a shared quest and look
  at the story as that member.

### Walk through

"Walk through" at the bottom plays the open story in every possible way, "Walk
through all" all of them. It finds where a quest cannot end any more, what
nobody ever reaches or gets, and items that cannot be had. "Show the way"
opens "Try it" with the steps that lead there: go through them one by one, or
to the end.
A very large story is not played completely; it then says how far it went, and
that not everything has been looked at.

### Good to know

* Numbers of stories, boxes and variables are never used twice, because
  characters in the database refer to them. Deleting a story notes its number
  in `data/retired.toml`.
* Deleting a stage that is already saved asks first: players in it lose the
  quest.
* Persons, monsters, items and places are chosen from lists. A new one is
  added to the game data first; "Reload" then reads it.
* The name of a story can be changed at any time. Changing its key renames the
  file and every mention in other stories at once, which undo does not take
  back. Changing the key of a piece renames its file and nothing else.
* If a file was changed by somebody else since it was opened, saving asks
  whose version is to stay. A file that cannot be read completely is not
  shown and never written.
* Help > Keyboard shortcuts lists the mouse and the keys. Save, undo and
  redo are in the menus, as for every file.

### Pictures without a window

`--picture FILE --size 2560x1440` works here too, with `--story KEY` and

| Option | |
|---|---|
| `--box NUMBER` | chooses a box |
| `--part X,Y,WIDTH,HEIGHT` | shows this part of the canvas |
| `--wide` | without the panels at the sides |
| `--tidy-up` | puts all in order first; nothing is saved |
| `--storylines` | the storylines instead of the boxes |
| `--slot "BOX,SLOT[,all]"` | opens the field of a slot, named as in the inspector: `"24,item given 1"`. With `all`, turns it into a box and asks for which slots |
| `--add-menu SEARCH` | opens the menu for new boxes |
| `--join BOX,CONDITION` | asks how a second condition is to be joined |
| `--play STEPS` | tries the story |
| `--scrolled PIXELS` | how far down "Try it" is scrolled |
| `--rewards` | the table of rewards instead of the boxes |
| `--find WORDS` | searches in all stories and pieces |
| `--used ITEM` | lists where an item is used |
| `--fold` | folds all groups |
| `--walk` | walks through the story |
| `--follow FINDING,STEPS` | the same, and goes so many steps to a finding |

`--story pieces/FILE` opens a piece (the file without `.json`, with its folders).

Steps are `talk:guard,next,1,kill:wolf,item:wolf_pelt,go:gate_post`,
`enter:AREA`, `use:OBJECT`, `pass:SECONDS`, `arrive`, `lose` and `party`; a
number is the answer that is chosen. `hour:22`, `done:QUEST`, `stage:NUMBER`
and `regard:20` change the pretended character, `start:QUEST` plays all quests
before that one.

### In the code

`editor/src/stories`: `library` (the files, and steps over several of them),
`history` (undo), `graph` (what can be done with boxes, lines and
values), `vars`, `plan` (which box belongs to which lane), `layout`
("Tidy up"), `words` (all that is said about a box), `boxes` and `canvas`
(drawing and the mouse), `fields` (what can be changed on a box), `paint`,
`ways` and `route` (the lines, around the boxes), `groups`, `canvas/ground`
(frames, notes and the small map), `extras` (their fields), `pieces`, `find`,
`storylines` and `rewards` (the other views), `menu`, `inspector`, `pick`
(fields), `tryit` and `playing`, `walking`, `dialogs`, and `mod` (the window).
The boxes are drawn with egui directly and not with a library for node
graphs, so that the story file is the only model: nothing has to be
converted, and what was not changed is saved as it was.

## Maps

```
cargo run -p editor -- --map town
```

or a click on a `.map` in the Project panel. A map is drawn as the game draws
it, with the same code (`crates/scenery`). People, monsters, effects, the
weather of the hour and sound are missing: only the game has them.

A map consists of **instances** of **components**. A component ("House",
"Bench") says which model it is, what blocks and where one can sit; an
instance says where one stands. `docs/maps.md` describes the files.

### The window

* **Scene** in the middle. A click chooses what is under the mouse, with its
  group; a double click goes inside the group and chooses one of it, Esc goes
  out again. A drag on empty ground chooses all in a frame; Shift and Ctrl add
  and take away. The right button looks around and flies with W A S D Q E, Alt
  and a drag turns around what is looked at, the middle button moves the view,
  the wheel zooms to the mouse. F shows what is chosen, T looks from above.
* **Bar** above it: Move, Turn, Size (W, E, R), the grid and the steps of the
  angles (off while Ctrl is held), "Add" for all that is no component (spots,
  areas, monsters, portals ...), "Show" for the overlays, and the hour of the
  day. The hour is only for looking and is not saved.
* **Hierarchy** at the left: all that is on the map, instances by group or by
  category. It can be searched; a click chooses, a double click also shows it.
* **Groups** can lie in each other: a garden lies in the group of its house and
  moves with it. A click chooses the outermost group, each double click goes one
  group farther in, Esc one out. Ctrl+G makes a group (groups chosen as a whole
  stay as they are in it), Ctrl+Shift+G takes the outermost apart. The inspector
  gives it a name. Free spots can be in a group too.
* **Components** below: all of them with small pictures. Drag one into the
  scene; a double click places it in the middle of the view. The one that is
  chosen says where it is used. **Problems** beside it: the check of all maps,
  a moment after every change. A click on a problem shows what it is about.
* **Inspector** at the right: the fields of what is chosen, or of the map if
  nothing is: its name, its size, where players appear, sky, light, fog, wind,
  and what lies around it.

Things stand on the ground by themselves; "Lift" is how far above it. Several
chosen things move and turn as one. Copy and paste also work from one map to
another.

### While a map loads

The tab is there at once, and so is everything in the panels. The view fills in
steps: the sky, the ground and the water, then all instances, then trees, plants
and grass, then the light. A box at the top of the view and the line at the
bottom say which step it is and how far ("Models 140 of 276"). One can look
around and edit meanwhile; what was changed shows when the picture is complete.

* Another map or another workspace can be gone to: the picture goes on being made.
  Closing the tab gives it up.
* Changes of the size, the water or the coast, and "Draw the scene again", make a new
  picture the same way. The old one is shown until it is ready.
* When a stroke or a drag ends, the ground, the instances and the grass are right
  at once. Trees, plants beside the painted ground, shade and what blocks follow
  about half a second later, without the window waiting for them. Saving and
  walking always go by the map as it is now.

### The ground

* **Paint** (B) lays cobbles, earth or grass, or says where grass grows; the
  inspector shows the brushes with radius, strength and softness. `[` and `]`
  make the brush smaller and larger, Esc puts it away.
* **Shape** (H) raises, lowers, smooths and flattens for as long as the button
  is held. Shift turns raise and lower around. Flatten takes the height where
  the stroke begins, or a fixed one: Shift and a click takes that from the
  ground. What stands there goes along; the deck of a bridge stays.
* A stroke is one step back.
* When a thing is moved, added or deleted, the grass follows: it grows where
  the thing was and goes where it is, as a part of the same step. A component
  says with `bare` or with its solids what ground it covers. Places painted
  bare by hand stay bare.
* A map without painted ground (the meadow) has paths to its portals by
  itself, and they follow the portals. "Paint it by hand" in the inspector
  makes pictures of them that can be painted; the paths stay then.

### Walking

"Walk" at the left of the bar, or P, puts the player's character on the map: at
what is chosen, or in the middle of the view, on the nearest place where one can
stand. W A S D or the arrows go, the right button turns the camera and the wheel
zooms, down to the face, as in the game. Esc, P or the button ends it, and the
view, the tool and what is chosen are as before.

* What blocks is worked out as the server does it, from the map as it is now,
  changes that are not saved included. The steps and the camera are the code of
  the client (`crates/character`, `crates/collision`), not a copy.
* The box in the scene says where one is, how high, how fast, and what one pushes
  against: an instance with its number, an invisible wall, ground that is too
  steep, water that is too deep, the edge of the map.
* "What blocks" and the hour can be changed meanwhile, and Ctrl+S saves. Nothing
  else can: the panels are grey until it ends. Another map ends it.
* Nobody else is there: no people, monsters or effects, and portals lead nowhere.

### Saving

Save checks **all** maps together, as portals lead from one to another. What
the server would refuse is refused here too, with the reasons; warnings do not
stop it. If the ways of the people no longer fit, they are found again first.
All of this is done beside the window, which stays usable; the line at the
bottom shows what is going on. "Show, Ways of the people" draws them.

Stories name areas, objects, spots and people by a word. As long as a story
does, that word cannot be changed and the entry not deleted; the editor says
which story it is. Numbers of deleted entries are never given out again.

If a file changes on the disk, the maps are read again. A map with changes
that are not saved stays, and the editor asks which one is to count.

A map with mistakes in it opens all the same, so that they can be put right.
Only a file that is no map at all does not.

"New map…" (the "+" of the Project panel) makes a flat meadow with a wood
around it, in which players can walk at once. It is up to 2048 m wide, with a
height of the ground every 0.25, 0.5, 1 or 2 m (at most 4097 along a side). To
be reached, it needs a portal on another map.

"Show, Server areas" draws the borders and the numbers of the areas into which
a large map is cut for the server.

### The days of the people

"Days" below the scene shows the days of everybody on one scale of hours.

* A border between two blocks is pulled to another hour, in quarters; it stops
  before the next one. A block that is clicked is chosen, also in the
  inspector. The right button splits the day there, or takes a part out.
* The scale of hours sets the hour of the scene, and "Play" lets it go by.
  Small rings with a pole show where everybody is then, also on the way.
* The inspector has every field: the hour (typed as 7:30 or pulled), what is
  done, the spot from a list, or "Pick" and a click on a spot in the scene;
  also the round, where to go in the rain, and the home.
* "Person +" (or Add) makes somebody new; Ctrl+D, Ctrl+C and Ctrl+V copy
  people like all else. On another map a copy keeps only the parts of its day
  whose spots were copied along.
* A moment after a change the ways are searched beside the window, and what is
  wrong is in the list of problems at once: a spot that nobody can get to, a
  way that is missing, hours that are not in order (all these are refused by
  the game or lead nowhere), a walk that takes longer than there is time, and
  two on the same seat. Saving uses the ways that were found.

### Components of maps

A `.component` in `data/maps/components` opens in a tab of its own (from the
Project panel, or "Edit" beside the list of components). It is worked on like a
small map: the model stands in the middle, and its parts, solid shapes and
marks have the same handles, fields, copies and steps back as what is on a map.

* Nothing chosen: title, category, where it belongs, its model, what it does,
  how it moves in the wind.
* "Add" makes a solid box or cylinder (for everybody, or only for the people of
  the map), a mark (door, seat, place to do something), and the ground on which
  no grass grows. Parts are dragged from the list below.
* "Stretched: never" keeps a box as long as it is where an instance is stretched,
  as with the town wall, whose pieces are fitted between two corners.
* The list says where it is used, and leads there.
* A new component is a copy of another one (the menu of its file in the Project
  panel): the copy has an id of its own, and nothing uses it yet.
* A moment after each change all maps are checked with it, the ways of people
  included. Saving is refused if something would be wrong that was not before
  (a mark that somebody lives at is gone, a component contains itself), and
  writes the ways that are others with the component.

### Not yet

* The ground cannot get higher or lower than the pictures of its map reach
  (`low` and `high`), and a new map has no other size than it was made with.
* Grass that is painted on a map does not follow a component whose solid shapes
  or ground were changed; a brush or moving the instance puts that right.
* Walking has no people and no monsters. "Play on <map>" (see [Play](#play)) begins
  where players appear there, not at a place chosen on the map.

### Pictures without a window

`--picture FILE --size 2560x1440 --map KEY --map-script "STEP; STEP"`. With
`--data FOLDER` it works on a copy of `data`; use one for every step that
changes something. `@FILE` instead of the steps reads them from a file.

| Step | |
|---|---|
| `camera X,Z DISTANCE ANGLE PITCH`, `raise METRES` | where to look |
| `top`, `all`, `frame` | from above; the whole map; what is chosen |
| `hour 18.5` | the hour of the day |
| `choose KIND NUMBER`, `choose spawn`, `also KIND NUMBER`, `group NUMBER` | kinds: `instance`, `area`, `object`, `spot`, `person`, `wall`, `monsters`, `portal`, `npc`, `water`, `bridge` |
| `tool move`, `turn` or `size` | the handles |
| `fly X,Z FRAMES` | moves the view by so many metres, and says how long the pictures took |
| `show NAME`, `hide NAME` | an overlay, or `everything` |
| `ghost COMPONENT X,Z`, `place COMPONENT X,Z` | holds one there; puts it there |
| `move X,Z`, `delete`, `save` | what is chosen; the map |
| `brush NAME RADIUS STRENGTH SOFTNESS`, `brush off` | takes a brush by the word on its button |
| `stroke PACE X,Z X,Z ...` | goes over these places with it, in PACE pictures for each metre, and prints how long they took |
| `open FILE` | another map, or a component as `components/NAME.component` |
| `watch FOLDER` | as the first step: pictures of the window at every step of loading |
| `soon FRAMES` | the step after it is done so many frames later, whatever is still loading |
| `close` | gives up what is loaded of the map, as closing its tab does; it then begins again |
| `undo`, `redo`, `again` | `again` makes the whole picture anew |
| `mouse X,Y` | the mouse over a point of the window |
| `edit COMPONENT` | opens it in its tab; the steps after it work there |
| `components WORDS`, `days`, `problems`, `tree WORDS`, `inspector Y` | the panels |
| `new-map NAME`, `make NAME` | the question; a new map without it |
| `walk`, `walk X,Z`, `walk X,Z ANGLE PITCH DISTANCE`, `walk off` | walks, from the view or from a place; the camera as in `camera` |
| `hold KEYS` | the keys of `wasd` that are held from now on; `hold` alone lets go |
| `wait FRAMES` | while walking, a frame is a 60th of a second |
| `measure FRAMES`, `drag FRAMES` | turns the view (or the camera while walking), or drags what is chosen, and prints how long the frames took |

`stroke` and `drag` also print how long the frames after their end took, the first six
one by one. `MMO_FRAMES=25` in the environment lists every frame of more than 25 ms with
what it was spent on.

### In the code

`editor/src/maps`: `store` (all maps, the check, saving), `doc` (one map with
undo), `brush` (strokes on the ground), `days` (the people), `bench` (components in tabs), `acts` (what can be done to what is chosen), `fresh` (a new map),
`stage` (the scene and where things are in it, and the threads that make both), `camera`, `gizmo` (handles),
`shapes`, `lines` and `overlay` (what is drawn over the scene), `view` (the
mouse), `walk` (going over a map on foot), `tree`, `shelf` and `thumbs` (the components and their pictures),
`inspector`, `names` (what everything is called), `script`, and `mod` (the
window).

## Play

**Play > Play** (F5) starts the game in a window of its own, without a
server and straight in the world; **Play on <map>** begins on that map,
**Stop** (Shift+F5) closes it. It is `mmo-client --play [MAP[@X,Z]] --watch`
with the editor's `assets` and `data`, so a file that is saved in the editor
shows in the running game. The game's program has to be built beside the
editor's (`cargo build -p client`).
