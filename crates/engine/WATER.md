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
so keep one.

**Water is only where it could have come from the sea.** Land that lies lower than the
ridge in front of it stays dry until a wave gets over that ridge, and is then filled from
that side, a little later with each metre. Hollows below the level of the sea without a
way to it, of at least 1 m² and 5 cm, are pools: they always hold still water at the level
of the sea, without waves, surf or foam, and do not fill or empty. Smaller ones are dry.

Below 6 m of depth, waves of their own run to the beach, one every 6 seconds. They get slower,
shorter and steeper, break where they are half as high as the water is deep, and run
up the sand.

No wave breaks along a line. Real seas come from several directions at once, which makes
crests short; and high stretches break further out than low ones. Here (`Stretch` in
`water/waves.rs`):

- Each wave has high and low stretches of 10 to 30 m, others than the wave before. The
  break begins at the highest place and runs sideways. Over a bar high stretches
  break and low ones pass; over a channel nothing breaks; behind the bar it is deeper, the
  wave closes again and breaks once more at the beach. All of this follows from the depth.
- Waves come in sets: some higher ones, then some lower ones, about 40 seconds.
- High stretches run a little ahead, so crests are bent, also where the ground is even.
- The water runs up the beach in tongues of a few metres. The wet sand keeps the outline of
  the last five waves.
- Foam stays for about ten seconds, drifts out, is pulled apart, and is covered by the next
  wave where that one breaks. `Low` leaves out the foam of the wave before.

`Sea::breaking_near(x, z, radius)` says how much is breaking around a place right now, 0 to
1, for its sound. It asks for 48 places, so once in a frame for the listener is fine.

Everything drawn as a mesh gets darker where they were and dries within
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

## Rocks, posts and hulls

```rust
// Once: every part of the model that stands in the water, such as each post of a pier.
let rocks = WaterObstacle::from_mesh(&mesh, transform, level, 1.0, 1.0); // foam, spray
Water { obstacles: rocks.into(), ..water }      // keep the Arc, a new one is learnt anew
// In every frame, for what floats:
ctx.water_obstacle(&outline, at);               // WaterObstacle::from_rim(&rim, 0.6)
```

- **Foam** gathers on the side the waves come from while the water rises there, drifts past
  the obstacle, tears and is gone after some seconds. In the trough little is left.
- **Spray** flies where a crest arrives at a rock: some centimetres to half a metre at a
  `sea_state` of 0.35, metres in a storm. `spray: 0.0` for posts and hulls. Stones
  behind or within others get less. It is lit like all matte things, so it is dark at night.
- **A dark wet band** is on everything that is drawn as a mesh, up to a little above the
  water. The inside of boats stays dry (four of them at one time).
- Leave out what only hangs above the water or lies in front of it: only what is in the list
  gets this foam. Things that are not in it keep a thin edge of foam.

`water/contact.rs` looks at the sea every quarter of a second of the water's clock and
keeps the last seven seconds, so everybody sees the same splash at the same moment, also
those who just came. The waves themselves do not change because of an obstacle.

The shader knows the 250 obstacles next to the camera (16 KB, which is all that some
graphics cards allow for such a list), and at most four at one place. `Low` has no spray.
Foam and spray together cost about 0.05 to 0.08 ms at `Medium` and 2560 x 1440 (RTX 3090).

## Light on the ground and on what stands above

Waves gather sunlight into a net of bright lines on whatever lies below them: sand, rocks,
posts, hulls. It leans away from the sun, is strongest from 0.2 to 1.5 m, gets softer below
and is gone at 4.8 m and 60 m away from the camera. It follows the sun alone: none at
night, none in the shadow of clouds or under an overcast sky (`LightLevels::sun`).

- **High** calculates it in every frame (`render/water_light.rs`, `water_light.wgsl`). Two
  million rays go through the surface as it is in this moment, are bent by its slope and
  counted where they arrive. So lines run along with a swell, bunch below its crest, merge
  and part, and a rough sea has a wild net. There are two squares of 1024 x 1024 texels in
  front of the camera, 20 m and 82 m wide; the small one fades into the large one. They
  move by whole texels, so the net stays where it is when the camera moves.
- **Medium** has two nets that were calculated once at the start
  (`render/water_pattern.rs`), one times the other. The waves carry them to and fro,
  ripples pull them out of shape, and crests make them brighter.
- **Low** has none.

Not all of it is as in nature, because that would hardly be seen: long waves bend light 2.5
times as much as they should beside the ripples, and shallow water as much as deep water.
The rays also go through twelve short waves that cross each other (`SHORT` in
`water_light.rs`). The surface is not drawn with these: its own ripples only slide, and a
net made of them alone would slide too.

Posts, rocks and hulls below the water are lit at their own depth, on High. The place comes
from what the scene has there, not from the map of the shore. The rays are counted only for
the ground, so the net for something higher is made from that of the ground: wider and
weaker, as light has had less way to come together, and none right below the surface.

**Above the water** (`render/glint.wgsl`, only High) the sea throws light up onto hulls,
posts, stones and the underside of a pier. The same rays are also reflected by the same
surface and counted once more, so this net follows the waves too.

- It is on every mesh that does not lie flat, most of all on what faces down, over or beside
  water of the sea, up to 2.4 m above its calm level (weaker from 0.9 m on) and 45 m away
  from the camera. Nothing of it is inland, at pools or at streams.
- It comes from the side of the sun: a place looks up where on the water its light was
  thrown back. A side of a hull that is turned away from the sun gets hardly any.
- Where that water is in the shade, 45 % is left: deep below a pier it is dimmer than at its
  sunny edge, but not gone. No light at night, hardly any below clouds.
- It is stronger than in nature (`GLINTS_SHARE`), and the lines have the width they would
  have about a metre above the water, whatever the height. Long waves are not made steeper
  for it: the net would flash over a hull with each of them.
- Grass, particles and the reflection in the water of what is off the screen know nothing
  of it.

Rays are calculated before the scene is drawn, as meshes read the result, and also when only
things above the water are in view. They cost about 0.3 ms, whatever the size of the
picture, of which some 0.05 ms are for the light above the water; reading that costs meshes
up to 0.04 ms at 1920 x 1080 (RTX 3090). With no sun or no water within 60 m there are no
rays. They need 16 MB for counting and 11 MB for the picture.

## Boats

```rust
let marks = load_gltf_marks("boat.glb")?;  // empty nodes: name and transform
let floats = marks.iter().filter(|m| m.name.starts_with("float_")).map(Mark::position);
let hull = Hull::on_floats(floats, 0.2, 0.62);          // draught, height
let mut boat = Floating::new(hull, x, z, yaw).moored(Mooring { post, on_hull, rope });
let rim = boat_rim(&load_gltf("boat.glb")?);           // once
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
| Ground seen through it | bent | and blurred | same |
| Net of light on it | no | calculated once, moved by the waves | calculated from the waves |
| Light thrown up onto things | no | no | yes |
| Reflects | the clear sky | clouds and things on the screen | with more steps |
| Net of the surface | coarse | coarse | fine |
| Spray at rocks | no | yes | yes |

Water is drawn after everything solid and before particles. It reads a copy of the
picture and its distances (12 bytes for each pixel of the scene, 44 MB at 2560 x 1440), because no
pass can read what it draws into. The copy takes one sample at each pixel.
With no water in view there is neither copy nor pass.

**Nor if it is all behind something** (`render/water_seen.rs`). At the end of the scene,
boxes around the water in view are compared with the depth of what was drawn (an occlusion
query). The answer comes a few frames later and nobody waits for it, so it errs towards
drawing:

- Water is left out after 8 answers in a row that nothing of it is seen, and drawn again
  after a single other one. While water is seen only one frame in 8 asks: the boxes cost
  0.1 ms where it fills the picture. While it is hidden, every frame does.
- The boxes are 1.5 m larger to each side and 8 % of their distance on top, so that water
  that comes out from behind a wall is there before it can be seen. Close to a wall (less
  than about 6 m from the camera) and while running, its edge can still be up to a few
  frames late.
- If the camera jumps or moves more than half a metre in a frame, turns by more than 0.3
  degrees in one, or the water, its map or the size of the picture is another one, it is
  drawn until there are new answers. So there is no gain while the player turns.
- Frames that are captured or filmed always have it: a picture does not depend on those
  before it.

The light that waves throw on things and the wet sand do not depend on this. The copy is as
large as the scene also for a small pond: from Medium on, water reflects what is anywhere
on the screen, and reads the copy there.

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
- A strong storm (`sea_state` above 0.9) runs up 0.6 m and more: flat land must be higher.
- **Weather** only has to move `sea_state`; `Water::look` has colours and foam.

## What it cannot do

- Cameras below the surface.
- Waves that are thrown back by a rock, or calm water behind it.
- Caves or cellars below the level of the sea and near it: water would be in them.
- Reflections of what is not on the screen; there the sky is reflected.
- Light of lanterns falls on the water, but is not coloured by it on the ground.
- Ground with displacement now uses all 16 textures that a shader may have, as the water
  itself does: whoever needs another one has to put two into one.
