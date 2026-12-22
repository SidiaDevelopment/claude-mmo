# The editor

`mmo-editor` is the tool for the parts of the game that are data. It has one
workspace so far: the screens of the interface. Effects and the placing of
things on maps are meant to follow as further workspaces in the same program.

```
cargo run -p editor
```

It opens the screens in `assets/ui` (`--folder` names another folder) and
starts with `hud`, the screen in the world; `--screen death` starts with a
panel.

## Screens and panels

A screen is a tree of named elements: frames, texts, bars, badges, icons,
buttons, dividers, groups, and parts that the game still draws itself (the
action bar, the target, the party, the banner), which the editor shows as
dashed boxes. The format and the drawing are in `crates/interface`; the
client and the editor draw a screen with the same code.

There are two sorts, both listed at the top left:

* `hud` (`assets/ui/hud.json`) is on the screen all the time in the world.
* **Panels** (`assets/ui/panels/*.json`) are the windows: the inventory, the
  shop, a trade, the menu, the login and so on. The game reads a panel from
  its file when it is first shown and forgets it once a frame goes by without
  it. Several can be on the screen at once.

A panel has the frame, the fixed words and the buttons of a window. What
changes with the game (the places of the bag, a list of friends, a field to
type in) is a game part: a box in the panel that the game fills. Move and
resize the box; what is in it is code.

"New panel" makes one with a frame and a title. For the game to show it:

1. Save it. It is `assets/ui/panels/<name>.json`.
2. Give it an entry in `PANELS` in `crates/interface/src/panels.rs`, with the
   values, actions and parts the game offers it (the editor then offers them
   too, with samples).
3. In the client, call `ui::window::show(ctx, "<name>", &values, body)` in
   every frame it is to be shown (`sheet` instead for one that blocks
   everything behind it). It returns the actions of the buttons that were
   clicked; `body` draws the game parts. `client/src/ui/shop.rs` is a short
   example.

Buttons have a style (plain, the golden main button, green to agree, red for
what cannot be undone, the cross that closes) and can be told when they work
and when they are lit. A text can run over several lines. An element can be
shown only while a yes-or-no value of the game is yes.

## Styles

How frames, buttons, bars and dividers look is in `assets/ui/styles.json`.
An element names its style; "Styles" below the list of screens opens the
page where the styles are changed: the list at the left, the colours, widths
and fonts of the chosen one at the right, and samples in the middle (a
button also under the mouse, pressed, chosen and switched off).

* "New style" makes a copy of the chosen style under a new name. Elements
  choose it under "Style" in their fields; "Edit" there opens the style.
* The styles the game was built with (`panel`, `plain`, `main` and so on)
  can be changed and put back, but not deleted. A file only changes them
  and adds to them.
* A running game reads the file again when it is saved.

What the game draws itself (the places of the bag, the chat, the fields of
lists) does not follow the styles yet.

`mmo-editor --tidy` writes all files again as the editor saves them, after a
file was changed by hand.

## Working on a screen

* **Left, below the screens:** the elements. Later in the list is drawn in
  front. Drag an element to another place, or onto a frame or group to put it
  in. Double click or F2 renames. The triangle hides what is in an element.
* **Middle:** the screen for a window of 2560 x 1440. Click to choose; again
  on the same spot chooses what is below. Drag to move, pull a corner or side
  to resize; edges and middles snap to the neighbours (Alt: not, Shift: steps
  of 10). Scroll zooms, the middle button or Space with a drag moves the
  view, F fits it again. Right click: a menu, with "Add here". Double click
  on a text goes to its words.
* **Right:** the fields of the chosen element, or under "Preview values" the
  values the screen is shown with: change them to see a long name, an empty
  bar, a state in which something is hidden. They are not saved.
* **Top:** save, undo, add an element, snapping, outlines of everything, the
  shape of the window (to see how the anchors hold), the zoom, and the list
  of all shortcuts.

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

## Automated checks

`mmo-editor --picture FILE` saves a picture of the editor and ends, without
showing a window; `--select own/health` chooses an element first,
`--outlines` shows all outlines.
