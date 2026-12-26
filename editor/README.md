# The editor

`mmo-editor` is the tool for the parts of the game that are data: the screens
of the interface and the effects (see "Effects" below). The placing of things
on maps is meant to follow in the same program.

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
* **Project** at the left: the folder `assets` as a tree. A click on a folder
  opens it; a click on a screen, a component, `styles` or an effect opens that
  file in the middle. The variants of an effect are under it. Files the editor
  has nothing to open with yet (models, sounds, maps, pictures) are listed
  greyed. A dot marks a file with changes that are not saved, a "!" one with
  errors or warnings; the mouse over a row says what the file is. "Search
  files" lists the files with those letters in their names, from all folders.
  Right click: open, show in Explorer, copy the path. Files that are put into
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

For whoever adds a workspace: `editor/src/shell.rs` is all of the above, and
`main.rs` hands a file to the workspace that opens it. A workspace gives the
shell what it can do (`can`), its tools (`toolbar`), its panels (`sides`) and
its middle (`center`), takes the commands of the menus (`run`), and says what
the Project panel shows beside its files (`marks`).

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
`assets/ui/components/<name>.component` (JSON, like the screens). A screen, or another
component, has *instances* of it: elements that only name the component and say where it
stands. Change the component and every instance changes with it, in the editor and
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
  with "Add behaviour" below, and the cross takes them away again), or under "Preview values" the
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
`NAME.variants` beside the file; the game plays one as `NAME:VARIANT`.
A variable that is not as the file says is shown brighter and has an arrow
that puts it back; the variants of an effect are also listed under it
in the Project panel; what is set for an effect is kept while another one is looked at,
and lost when the editor is closed without saving it as a variant.
`--effects-folder` names another folder, `--effect explosion` starts with an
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
