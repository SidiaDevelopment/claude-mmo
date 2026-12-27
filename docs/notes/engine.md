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

## Tips

### A picture for egui may be at most 2048 wide

`egui::Context::load_texture` panics on a larger one ("the maximum texture
side is 2048", from `input.max_texture_side`). A screenshot of a 2560 wide
window is too large: halve it first (`view/backdrop.rs` of the client does).

### The first frame of a map takes long, although the map is loaded

**Problem:** the intro stopped for 350 ms as the town came, which had been
loaded on another thread.
**Cause:** what is made when it is first used: the pipelines of water,
clouds and rain (200 ms), twelve seconds of waves for each boat (140 ms),
the cover from the rain (40 ms).
**Fix:** `Context::warm_up` makes the pipelines on threads (ask `is_warm`
before you draw), `ShoreScene::settle` moves the boats on one, and
`Scenery::new` makes the cover. 50 to 80 ms are left (light of the sky and
of the surroundings), so the intro draws the map first when nothing moves.
**Finding such things:** print `ctx.frame_dt()` and `ctx.cpu_times()` for
every frame; `app` is the game's part and `render` the engine's. A script
stops the clock of the sea (`client.wind_time`), and then the boats are
moved at once, so its first frame is longer than a player's.

### A window that opens in fullscreen gets a key press that nobody made

**Problem:** the intro, which any key ended, was gone as soon as the client
started in fullscreen.
**Cause:** winit presses Alt itself when a window is created in fullscreen
(`force_window_active`), to be allowed to bring it to the front. The event is
not marked as synthetic.
**Fix:** do not let "any key" count, or not Alt.

### Uploading from another thread

`Context::loader()` gives a `Loader` that makes meshes and grass on any
thread, on several at once. Animated models still need the `Context`. Do not
hand uploads to the window in small portions instead: that was done before,
6 ms in each frame, and the thread that loads spent most of its time waiting.
For loading a map see `crates/assets/ASSETS.md`.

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
