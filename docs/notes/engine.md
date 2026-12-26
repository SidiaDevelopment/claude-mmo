# The engine and egui

## Problems

### A picture of a model is compared pixel by pixel and differs a little

**Cause:** the client and the editor keep pictures compressed (BC7).
**Fix:** `"compress": false` for that picture or its folder; see
[assets-and-import.md](assets-and-import.md).

### Anisotropic filtering with a nearest filter is refused by wgpu

**Cause:** the device wants all three filters linear for an
`anisotropy_clamp` above 1.
**Fix:** set it to 1 for a sampler with `FilterMode::Nearest`.

### A compressed texture is refused

**Cause:** the sides of its largest level must be multiples of four, and
the device must have `Features::TEXTURE_COMPRESSION_BC`.
**Fix:** `Mips::imported` leaves such pictures as they are; do the same in
new code. Smaller levels may have any size: their blocks are filled up.

### A switch for development has no effect

Seen: `LevelView::forced` did nothing, because the code that draws took a
shortcut for "no levels" before it asked the view.
**Fix:** when a new mode is added beside an "off" state, look for every
early return that tests the off state. Two pictures that are the same to
the byte (`cmp a.png b.png`) show at once that nothing changed.

## Tips

### egui 0.38, as it is used here

* Panels: `egui::Panel::left/right/top/bottom(id).show(&mut ui, ..)` on a
  root `Ui`, not on the context.
* A modal: `egui::Modal::new(id).show(ctx, ..)`, closed when
  `.should_close()`.
* A menu under a button: `egui::Popup::menu(&response).show(..)`; open it
  from code with `egui::Popup::open_id(ctx,
  egui::Popup::default_response_id(&button))`.
* `Id::unique(..)`, not `Id::new`.
* A row that is to be seen at once:
  `response.scroll_to_me_animation(Some(Align::Center),
  egui::style::ScrollAnimation::none())`. With the usual animation a
  picture taken in the first frames shows the list before it has scrolled.
* Dragging something between panels: `egui::DragAndDrop::set_payload` and
  `payload::<T>()`.

### The engine draws behind the panels

A workspace that shows a 3D scene leaves the middle panel without a frame
and tells the camera which part of the window is free (`Room` in
`editor/src/effects/orbit.rs`), so that what it looks at is in the middle
of that part.

### Hashes that name what is kept

`DefaultHasher::new()` gives the same number in every run of the same
compiler. That is enough for a folder that can be thrown away, and not
enough for anything that is checked in or sent.
