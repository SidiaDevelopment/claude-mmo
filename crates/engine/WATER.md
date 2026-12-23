# Water

A sea or lake with waves that break on a beach, and boats that float on it. Without
`set_water` nothing here runs, and every picture is as before.

```rust
let png = std::fs::read("assets/models/beach.height.png")?;
let shore = Shore::from_height_map(&png, (min, max), (-6.5, 0.5), -0.6)?; // once
ctx.set_water(Some(Water {
    level: -0.6,
    sea_state: 0.0,             // 0 calm, 0.5 waves of a metre, 1 storm
    direction: Some(towards),   // without: that of the wind
    time: Some(server_clock),   // without: ctx.elapsed()
    shore: Some(Arc::new(shore)),
    quality: WaterQuality::Medium,
    ..Water::default()
}));
```

`cargo run -p engine --example demo -- --beach --screenshot sea.png` shows it; see
`--help` for `--sea-state`, `--water` and `--lamps`.

## What the client has to set

- **The clock.** The sea follows from the time alone. Players who should see the same
  waves need the same `time`; a time of day in seconds is fine, days as well.
- **The direction**, if the wind of the scene turns: another direction is another
  sea at once, so change it only where nobody looks. `sea_state` may change slowly.
- **Ground below the water** as far as one can see it from above. The water has no
  ground of its own. Where the beach models end, go on with a plane that slopes down.
- `camera.far` can stay as it is: the sea is drawn up to the horizon anyway.

`ctx.water_time()` is what it costs on the graphics card (a part of
`GpuTimes::scene`, only with `set_detailed_stats`).

## The shore

`Shore` says how deep the water is at each place of a rectangle. Beyond it, the
values at its edge go on, so its edge in the sea should be at least 6 m deep.
Leave out piers, posts, rocks and boats: waves would treat them as land.

| From | |
|---|---|
| `Shore::from_height_map` | a grey PNG with 8 or 16 bits whose pixels lie on the corners of the rectangle, as `beach.save_height_map` in `tools/blender` writes it. Give it the numbers of the `.json` beside it, with the position of the beach added to `min` and `max` |
| `Shore::from_heights` | a function of X and Z |
| `Shore::from_meshes` | the ground's meshes; the highest counts at each place |
| `Shore::new` | heights in rows |

Cells of 0.25 to 1 m are right. Each time a new `Arc<Shore>` is set it is uploaded,
so keep one. Land that lies lower than the dune in front of it stays dry.

Below 6 m of depth, waves of their own run to the beach, one every 6 seconds. They get slower,
shorter and steeper, break where they are half as high as the water is deep, and run
up the sand. Everything drawn as a mesh gets darker where they were and dries within
24 seconds; for the first 3 of them it also shines. This needs nothing from the client.

The water ends where the drawn ground is, not where the map says: it fades out over its
last 3 cm of depth, a little earlier here than there. If the map is wrong, foam and wet sand are
in the wrong place, but there is no gap.

## Open water

Where it is deeper than 2 to 5 m, no two places are alike:

- **High and low waves come in groups.** Four slow, long waves (`GROUPING` in
  `water/waves.rs`) say how high the others are, each a different two of them. This is real height:
  boats, `height_at` and the shader all know it.
- **Gusts and slicks**: patches of 10 to 200 m that drift with the wind. In a gust, short
  waves and ripples are steeper, so it is darker and does not mirror; a slick mirrors the
  sky, and the sun in it is a clear path. This only changes the light. The short waves are
  centimetres high, and nothing that floats would notice.
- **Clearer and darker water** in patches of the same kind, so the border between
  turquoise and blue is not a line along the beach.
- **White crests** only from a `sea_state` of 0.35, and only in gusts.

All of it is calculated at the corners of the net, not in each pixel.

## Foam

`render/foam_pattern.rs` makes a picture of a film with holes of all sizes, whose
heights are evenly spread: where the shader wants 30 % foam it shows the highest
30 %. So foam does not fade out, it tears into threads. The picture is read at two sizes,
drawn out along `Water::direction`, and once more for bubbles close to the eye; each wave has
its own part of it. Foam depends only on the clock and the place. It is lit like
everything matte, and has no light of its own. `WaterLook::foam` is how much there is.

## Boats

```rust
let marks = load_gltf_marks("boat.gltf")?;  // empty nodes: name and transform
let floats = marks.iter().filter(|m| m.name.starts_with("float_")).map(Mark::position);
let hull = Hull::on_floats(floats, 0.2, 0.62);          // draught, height
let mut boat = Floating::new(hull, x, z, yaw).moored(Mooring { post, on_hull, rope });
let rim = boat_rim(&load_gltf("boat.gltf")?);           // once
// In every frame:
if let Some(waves) = ctx.water_waves() {
    let at = boat.follow(&waves, ctx.water_clock());
    ctx.draw(&mesh, at, Color::WHITE);
    ctx.keep_dry(&rim, at);
}
```

- The origin of the model is on its water line.
- It is calculated in fixed steps, so the frame rate changes nothing. After a jump of
  the clock it begins 12 seconds earlier: that takes some milliseconds, once.
- It does not collide with anything. Leave room around it: in a storm it is moved by
  metres. The rope itself is not drawn.
- `keep_dry` hides the water behind the opening of the hull. Without it, waves that
  are higher than the floor are seen inside. What is higher than the rim still
  covers the boat.

`Waves` and `Floating` need no graphics device; a server can use them too.

## Quality

| | Low | Medium | High |
|---|---|---|---|
| Ground seen through it | bent | and blurred, with lines of light | same |
| Reflects | the clear sky | clouds and things on the screen | with more steps |
| Net of the surface | coarse | coarse | fine |

Water is drawn after everything solid and before particles. It reads a copy of the
picture and its distances (12 bytes for each pixel, 44 MB at 2560 x 1440), because no
pass can read what it draws into. The copy takes one sample at each pixel.
With no water in view there is neither copy nor pass.

What stands in front of the water is in that copy too. The copy's alpha is the distance, so
each place that is read can be checked: nothing closer than the surface is ever
shown as if it were below it. Keep it that way for new samples; a lantern above the sea
has a bright fringe otherwise.

## For later

- **Breakers that curl.** `Sea::surf(x, z)` says which wave is at a place, how
  old it is, where it goes, its height and whether it breaks. Its number is the
  same along the whole crest: spawn one shape for each `crest` where `breaking`
  passes 0.3, move it with `direction` and `speed`, and lower the plain wave there. That
  place is marked with `BREAKERS` in `render/water_model.wgsl`; whatever is changed there
  has to be changed in `water/waves.rs` as well (a test compares them).
- **Weather** only has to move `sea_state`; `Water::look` has colours and foam.
- **Spray** at posts and hulls: there is only a thin edge of foam, from the
  depth of the scene. Particles could start where `Surf::age` is near 0.

## What it cannot do

- Cameras below the surface.
- Caves or cellars below the level of the sea and near it: water would be in them.
- Reflections of what is not on the screen; there the sky is reflected.
- Light of lanterns falls on the water, but is not coloured by it on the ground.
- Ground with displacement now uses 15 of 16 textures: one is left.
