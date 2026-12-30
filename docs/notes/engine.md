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
50 to 80 ms are left (light of the sky and of the surroundings), so the client's intro
draws the map for the first time while nothing in it moves (`Intro::draws_map`).

### Boats cost 130 ms in one frame

**Cause:** where a boat floats is simulated from 12 s before in steps of 1/120 s
whenever the time has jumped.
**Fix:** `ShoreScene::catch_up` does it on the thread that makes the scenery; and
whoever shows a sea now and then must stop its clock meanwhile, as `Stage::pass` does.
When the time jumps later, `ShoreScene::draw` lets a thread do it, and the boats lie still
for a moment; not with a clock that stands still, as in scripts, whose first picture
therefore takes longer than a player's.

### A thread that loads and the window wait for each other

**Cause:** a thread holds a lock while it asks the window to upload something
(`assets::Gpu`), and the window wants the same lock before it serves the thread.
**Fix:** never ask with a lock held: look up, unlock, load, lock again to put it in
(`things::models::Models::get`).

### "Animated" is not "moves"

**Cause:** what a character holds is drawn as a plain mesh with a new transform in
every frame, so `mesh.is_skinned()` does not find it.
**Fix:** whoever keeps what stands still apart has to look at whether a thing was the
same in the frames before (`LocalShadows::moves`), or everybody with a sword spoils it.

### A pass goes on reading a picture that no longer exists

**Cause:** its bind group is kept as long as the *size* is the same, but the texture
was made anew for another reason (another number of samples, another scale).
**Fix:** keep bind groups by `Targets::id()`, or by the texture view they were made of.

### 2x MSAA is refused

**Cause:** wgpu allows it only with `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES` and if the
card can do it for that format; the pretend device of the tests takes only 1 and 4.
**Fix:** ask with `Gpu::samples`, and look at 2x on a real card.

## Tips

### A picture for egui may be at most 2048 wide

`egui::Context::load_texture` panics on a larger one ("the maximum texture
side is 2048", from `input.max_texture_side`). A screenshot of a 2560 wide
window is too large: halve it first (`view/backdrop.rs` of the client does).

### A window that opens in fullscreen gets a key press that nobody made

**Problem:** the intro, which any key ended, was gone as soon as the client
started in fullscreen.
**Cause:** winit presses Alt itself when a window is created in fullscreen
(`force_window_active`), to be allowed to bring it to the front. The event is
not marked as synthetic.
**Fix:** do not let "any key" count, or not Alt.

### Uploading from another thread

`assets::load` gives a thread a `Gpu`. Meshes, grass and animated models are made on
that thread with their textures (`Context::uploads`); the window is asked only once. Do
not let it wait for the window with every mesh: that was done before, with a few
milliseconds in each frame, and the thread spent most of its time waiting. The first time
a texture is used its smaller versions are made and it is compressed, up to 0.8 s for one
model: `Textures` holds no lock meanwhile, and nothing else may either.

### A part of the screen jumps for one frame

**Cause:** an egui `Area` that hangs by its lower or right edge (`anchor`, `pivot`) is
placed by the size it had in the **last** frame. The action bar stood 48 px off for a
frame whenever the hint "E Talk to ..." above it came or went; the messages above the
chat jumped with every line.
**Fix:** what comes and goes gets an area of its own, or the size is worked out before
and the area is put there with `fixed_pos` from its upper left corner. The test
`the_bar_stays_where_it_is_when_a_hint_comes_and_goes` in `client/src/ui/hud.rs` shows
how to compare the places of an area frame by frame without a window.

### Names blink while one walks

**Cause:** whether a name is behind something is asked of the obstacles for walking, and
those of thin things are much thicker than what one sees (the maypole of the town: 1.2 m).
**Fix:** `NARROW` in `client/src/view/nameplates.rs`: things up to 1.4 m wide hide no
name, and others only after 0.3 s. To find such a case, print each change of
`Sight::hidden` with the obstacle that was hit; pictures do not show it.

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

### A picture of the caustics

The code calls them "net of light" (`water_light.rs`), so a search for "caustic" finds
nothing there. They need `effect water high`, `weather clear`, a high sun (`time hour 11`) and
water 0.2 to 1.5 m deep; most of the beach is under foam. `eye -30 1.4 62 -33 -1.6 65.5 55`
in the town shows them. The sea stands still in scripts, so waiting for less foam does not help.

### Look at the picture of the minimap without the game

`MMO_CHARTS=FOLDER cargo test -p scenery chart -- --ignored --nocapture` writes
one `.ppm` for each map and prints how long it took.

### `ground::covers` goes below 0 and above 1

The shader of the ground finds the edge between two covers in it. Whoever mixes
colours with it has to clamp it first, or grass turns black and cobbles pink.

### Models made by a thread

`Assets` and `Handle` belong to the thread of the window. A thread makes the raw `Mesh`
or `AnimatedModel` (`client/src/view/stock.rs`); the window shelves it with `*_made` and
holds those handles until the users have theirs: the shelf only keeps weak references.

### Streaming sounds cost a thread each

kira's `StreamingSoundData` starts a thread for every sound that plays, which wakes
every millisecond. With a dozen loops in a town that is worse than the memory it saves.

## Finding out what a shader costs

Building the client for each variant takes one to two minutes. Let `mesh_pass.rs` and
`grass.rs` read `lights.wgsl` from a path in an environment variable for the time of the
search (`.replace(include_str!("lights.wgsl"), &text)` behind the `concat!`), and run
`measure` with one variant after the other. Variants that leave a part out show where the
time goes: the 9 lookups of the good filter at lamps were 0.6 ms of 2.6, the number of
lamps nearly all the rest. Computing a place in a lamp map without its matrix saved
nothing. Do not measure while anything else runs: the same scene took 13 ms and 9.8 ms.
`measure` also shows how many lamp shadow maps wait (`waiting`) and for how many frames
the oldest (`oldest`) and the own character's (`own`) are out of date.

## Many small triangles cost shading, not only vertices

The raised cobblestones (a point every 5 cm up to 16 m) took 3.4 of 9.6 ms at
night. The figures of the shader parts did not show it: only switching
`surface_detail` to `normal_maps` did. With 4x MSAA every triangle edge shades
its pixels again, at night with all lamps. **When the scene is slow, try the
settings one by one before looking at the shader**, and compare triangles in
view with pixels. Two things that did *not* help: a depth pass ahead of the
scene (0.4 to 0.5 ms slower) and sorting front to back (0.04 ms). All figures:
[frame-time-review.md](../plans/frame-time-review.md).

The tiles now have a point every 10 cm, up to 9 m from the *camera*, and a thread
makes them (`crates/scenery/src/cobbles.rs`). Two things to know when changing the
range: the camera is 10 m from the character at the usual zoom, so most of what
`FADE` changes is only seen with a nearer one; and pictures of two versions need the
same `eye`, or the view makes more difference than the stones.

## Hitches: record the worst frames with their parts

The mean hides them. What worked: timers that also keep the parts of the current
frame, and at the end the three longest frames with their five largest parts. It
showed that looking for changed effect files takes 4 to 6 ms every 0.4 s when the
game runs from the project folder, and a tile of raised stones up to 15 ms. A
script's `walk_to` has hitches of its own (15 to 20 ms, finding the way): do not
blame the game for them. `samply` and `cargo flamegraph` need administrator rights
on Windows (they use its event tracing); timers in the code do not.

## A flame graph on Windows

`samply record` wants `xperf`, but `samply import` reads what `wpr` records, and that comes
with Windows. Only `wpr` needs administrator rights, so the user has to start it:

1. In a shell with those rights, while a scripted client runs: `wpr -start CPU -filemode`,
   12 seconds later `wpr -stop town.etl`.
2. `samply import town.etl --name mmo-client --save-only -n -o prof.json`. The release
   build has the line tables that this needs; keep the `.pdb` where it was built.
3. The names of the functions are not in the file. `samply load prof.json` shows it in a
   browser; a script gets them from `/symbolicate/v5` of the server that this starts.

The `.etl` holds what every program on the computer did: do not pass it on.

## Processor times can be three times as long from one run to the next

`c.game` and `c.draw` of the same build went from 3.5 to 12 ms within minutes (a laptop, no
other program to be seen), while the graphics card's times stayed within 1 %. Compare the
processor's only in runs right after each other, with the old build first **and** last.

## Trying a weak graphics card on a laptop with two

`VK_LOADER_DRIVERS_SELECT='*igvk*' WGPU_BACKEND=vulkan` lets the client see only the Intel
chip. What saves 1 ms on the big card can save 25 ms there, so measure options for weak PCs on it.

## A new field in a public struct of the engine

`cargo test --lib` does not build the examples. `ShadowQuality { .. }` is also written out in
`examples/demo/options.rs`: only `cargo clippy --all-targets` finds that.

## The slow first frame of a map is only there in scripts

A scripted run showed 0.2 to 1.6 s for the first frame of a map. Players do not have it, for
two reasons that only hold for scripts:

- The client waits for everything (`Client::waits`), so people and sounds of the map
  (`Ahead::serve`) load within that one frame: 0.2 to 0.45 s. In the game they come in small
  shares, without holding up a frame.
- The clock stands still (`wind_time`), so `Adrift::at_once` works out the boats in the frame
  instead of on a thread: 0.13 to 0.57 s, once.

To time what a player gets: `MMO_LOADING=background`, and `stand_still_at off` at the start of
the script. The first frame of a map then takes 16 to 29 ms on an RTX 4070, of which the sky has 15.

On an Intel Iris Xe it is 22 to 290 ms, and one frame of the loading screen before it took
550 ms. Nearly all of that is in `queue.submit`, probably because what was loaded goes to
the card there (not looked into). Nobody sees more of it than the loading screen standing still.

## Pictures with baked lamps need a wait

After `effect shadows baked` the lamps are worked out for 3 to 6 seconds while the old ones
still shine: `wait 7` before a picture or a `measure`, or choose it before `enter`.

## `measure` says "no times" when frames are very slow

With frames of 150 ms no times of the graphics card arrive within the 3 seconds. Print the
clock in each frame instead and take the mean of the differences.

## Another `Surroundings` while somebody looks

The ambient light of a new place takes some 10 ms of the graphics card if it is all done in one
frame. If there is one already, the engine now works the new one out beside it over some 20
frames and then swaps them; behind a loading screen (`prepare_unseen`) it is still done at once.

The swap itself could be seen: the light around the camera stays the same, but 70 to 110 m
away, where only one of the two places knows the light, woods got darker by up to 37 of 255 in
one frame. That part now goes before the swap and comes after it, 0.8 s each (`Fade`).

**To see such a change without the camera moving:** the window of the light moves when the
camera is 28 m off its middle, so a camera 20 m from two middles keeps the one it came from.
Go there once from each side with `eye`, take a picture each time, and compare the two.

## A thread that asks "is it there yet" about something else than what is drawn

Pieces are built around the camera, and the camera stands some 10 m beside the character. The
loading screen asked for the character's place with the same distances, a few pieces were one
level too coarse for ever, and it ran into its limit of 30 s. Leave some room between the two.
