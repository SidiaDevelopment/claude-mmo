# The editor

`mmo-editor` is the tool for the parts of the game that are data. It has one
workspace so far: the screens of the interface. Effects and the placing of
things on maps are meant to follow as further workspaces in the same program.

```
cargo run -p editor
```

It opens `assets/ui/hud.json`, the screen in the world. `--screen FILE` opens
another file.

## Screens

A screen is a tree of named elements: frames, texts, bars, badges, icons,
buttons, and parts that the game still draws itself (the action bar, the
target, the party, the banner), which the editor shows as dashed boxes. The
format and the drawing are in `crates/interface`; the client and the editor
draw a screen with the same code.

* **Left:** the elements. Add, copy, delete, change the order (later is drawn
  in front), move into or out of another element. Below: the values the game
  offers; a click copies one, to paste into a text as `{player.name}`.
* **Middle:** the screen for a window of 2560 x 1440, with sample values.
  Click to choose, drag to move, pull a corner or side to resize. Arrow keys
  move by 1, with Shift by 10. The bar at the top switches to other window
  shapes to see how the anchors hold.
* **Right:** the fields of the chosen element.

Ctrl+S saves, Ctrl+Z and Ctrl+Y step back and forth, Ctrl+D copies, Del
deletes. A running game reads the file again when it changes: save, and look
at the game.

## Places

An element is placed from a point (the anchor: one of nine) of the element it
is in; the same point of the element is put there, moved by the offset. An
element at the bottom right with the offset -16, -16 stays 16 from that
corner in every window. With "Hangs on", an element is placed from a point of
another element instead, for example below it.

## References

Every element has a reference: the name of the screen and the names on the
way to it, as in `hud/own/health`. The editor shows it at the top right, with
a button to copy it. Renaming or moving an element keeps what hangs on it.
Use references to name elements to someone who is to change them, and in
code (`Screen::find`, without the name of the screen).

## What the game offers

Values, actions of buttons and parts are listed in
`crates/interface/src/hud.rs`, with the samples the editor shows. The client
gives the real ones in `client/src/ui/hud.rs`. Something new for a screen to
show is added in both places.

## Automated checks

`mmo-editor --picture FILE` saves a picture of the editor and ends, without
showing a window; `--select own/health` chooses an element first.
