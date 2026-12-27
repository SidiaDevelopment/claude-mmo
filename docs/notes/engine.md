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

### Which blocks for which picture

BC7 for colours. BC5 for two numbers that have nothing to do with each
other (a direction; roughness and metallic), BC4 for one. A BC4 picture
reads as (number, 0, 0, 1), so a shader that reads two numbers needs no
other code for it. `intel_tex_2` has all three (`bc5::compress_blocks`
takes an `RgSurface` with two bytes for a pixel) and is as fast in a dev
build as in a release build: its code comes ready-made.

### One more texture read for each pixel of the ground is not free

Seen: with two pictures instead of one for the detail of each ground
layer, the scene of `demo --surface` took 0.72 instead of 0.60 ms at
2560x1440. Every read is filtered 16 times at a flat angle.
**Fix:** measure with `--gpu-times --no-vsync --frames 600` and compare
the "10%" numbers of several runs; the median jumps by a factor of four
when another agent uses the graphics card.

### A switch for development has no effect

Seen: `LevelView::forced` did nothing, because the code that draws took a
shortcut for "no levels" before it asked the view.
**Fix:** when a new mode is added beside an "off" state, look for every
early return that tests the off state. Two pictures that are the same to
the byte (`cmp a.png b.png`) show at once that nothing changed.

### `draw_animated` logs "the animator belongs to another model"

**Cause:** an `Animator` holds the `Arc<Rig>` of the model it was made for,
and the engine compares the pointers. A model that is loaded again (a
changed file) has another one, also if the skeleton is the same.
**Fix:** make the animators anew when a model is replaced; the client does
it in `Actors::forget`.

### The first picture of a landscape takes 0.3 s

**Cause:** water (its wave patterns and pipelines, 200 ms), clouds, the pattern of the
sky and rain are only made when something first needs them.
**Fix:** `Context::make_ahead` has threads make them. What is not ready when it is
needed is waited for, so pictures are the same.

### Boats cost 130 ms in one frame

**Cause:** where a boat floats is simulated from 12 s before in steps of 1/120 s
whenever the time has jumped.
**Fix:** `ShoreScene::catch_up` does it on the thread that makes the scenery; and
whoever shows a sea now and then must stop its clock meanwhile, as `Stage::pass` does.

### A thread that loads and the window wait for each other

**Cause:** a thread holds a lock while it asks the window to upload something
(`assets::Gpu`), and the window wants the same lock before it serves the thread.
**Fix:** never ask with a lock held: look up, unlock, load, lock again to put it in
(`things::models::Models::get`).

## Tips

### A picture for egui may be at most 2048 wide

`egui::Context::load_texture` panics on a larger one ("the maximum texture
side is 2048", from `input.max_texture_side`). A screenshot of a 2560 wide
window is too large: halve it first (`view/backdrop.rs` of the client does).

### Uploading from another thread

`assets::load` gives a thread a `Gpu`. Meshes and animated models are made on that
thread with their textures (`Context::uploads`), after the window has given it its turn;
grass is made by the window. The first time a texture is used its smaller versions are
made and it is compressed, up to 0.8 s for one model: `Textures` holds no lock
meanwhile, and nothing else may either.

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
enough for anything that is checked in or sent. The bytes of a picture's
file are hashed with BLAKE3 (fast, and the hash a bundle has anyway); only
the numbers made of that hash and the settings come from `DefaultHasher`.

### Reading the size of a picture without decoding it

`engine::import::picture_size(bytes)` (PNG and JPEG) needs only the first
bytes of the file. The `image` crate does it:
`ImageReader::with_format(Cursor::new(bytes), format).into_dimensions()`.

### The `gltf` crate reads no file if it is not asked to

`Gltf::from_slice` parses, `buffer::Data::from_source_and_blob(source,
None, &mut blob)` takes the part inside a `.glb` or a `data:` address, and
`gltf::buffer::Data(bytes)` wraps bytes that came from anywhere (filled up
to a multiple of four, as the crate does). `image::Data::from_source`
wants a folder even for a picture inside the model; any path will do.
