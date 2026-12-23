# Grass

Fields of real blades, several hundred thousand around the camera. The plants
are uploaded once and stay on the graphics device; each frame the game only says
which patches to draw. To see it: `cargo run -p engine --example demo -- --grass`
(`--help` lists its options).

## Use

```rust
// Once: how the grass looks.
let grass = ctx.create_grass(&GrassStyle {
    blades: 3,        // per plant
    radius: 0.05,     // metres in which they stand
    root, tip,        // linear colours at the bottom and the top of a blade
    dry,              // the top of a blade that has turned to straw
    ground,           // mean colour of the ground texture below
    bend: 0.35,
})?;

// Once for each 8 x 8 m of ground.
let patch: GrassPatch = ctx.create_grass_patch(&grass, &plants, &light)?;

// When a scene begins.
ctx.set_wind(Wind { strength: 0.35, ..Wind::default() });
ctx.set_grass_view(GrassView::default());

// Every frame.
ctx.set_grass_pushers(bodies.map(|b| (b.position, 0.75)));
for patch in &patches {
    ctx.draw_grass(patch, density); // 0 to 1, from the options
}
```

Draw all patches of the map: those out of view or too far away are skipped after
one comparison each. Without `draw_grass` nothing of this costs anything.

## Plants

A `GrassPlant` has a position, a rotation, the slope of the ground under it (its
blades still grow upwards, but their roots follow the ground and they are lit
like it), the height of its tallest blade, the
width of a blade at the bottom, and a tint that multiplies all colours of the
style (up to 2), and `dry`: how far its tips have turned to the style's straw
colour, 0 to 1. On the graphics device it takes **16 bytes**:

| Bytes | Contents |
|---|---|
| 8 | X, Y, Z in the box of the patch: 16 bit each; 1 bit for level or not, then 15 bits of rotation, or 5 each of rotation and slope along X and Z |
| 4 | height and width as parts of the largest in the patch, two random numbers for wind and lean: 8 bit each |
| 4 | tint, 8 bit for each colour, and `dry` |

The engine puts the plants of a patch in random order. The first half of them is
therefore the same patch at half the density, and no density needs new data.
The same list always gives the same patch.

## What to choose

| | |
|---|---|
| Patch | 8 x 8 m. Smaller ones cost draw calls, larger ones are drawn when only a corner is in view |
| Meadow | 60 to 100 plants of 3 blades per square metre. Below about 40 the ground shows clearly between them |
| Blade | 0.1 (lawn) to 0.6 m (wild meadow) high, 0.010 to 0.025 m wide |
| Distances | `full` 12, `fade_start` 35, `fade_end` 55 m. For a weak card 8, 20, 30 |
| Pushers | radius 0.6 to 0.9 m for a person or a wolf |
| Wind | strength 0.2 to 0.5; 0.8 is a storm |

- **Colours**: `ground` is the average of the ground texture *in linear light*
  (convert each pixel, then average), times whatever the ground mesh multiplies
  it with. The grass takes this colour on before it ends; if it is wrong, there is
  an edge. `root` about 0.65 and `tip` about 1.7 times `ground` works well. The tint
  is for variation: its average should be about 1.
- Where the ground changes (paths, stones), leave plants out or make them
  shorter towards the edge. The engine does not know what the ground is made of.
- **Different lengths** make a field look natural: patches of lawn beside patches
  of tall grass, from smooth noise of the place on two or three scales. Give tall
  plants wider blades, a lighter and warmer tint, some `dry`, and about a quarter
  fewer of them: they cover more, and the cost stays the same. The engine looks at
  the height in metres, not at the other plants of the patch: from 0.1 to 0.5 m
  blades lean and sway more and more (0.7 to 1.25 times), and up to 0.35 m their
  tips get lighter. The game does all this in `client/src/view/turf/length.rs`,
  where `PATH_EDGE` says how much taller the grass is along paths.
- **Height**: a root is 3 cm below `position`, so put plants on the undisplaced
  ground. Slopes are fine; blades always grow straight up.

## Light

- Sun with the shadow map, with the light of the sun shining through when it is
  behind the blades. The grass itself casts no shadows.
- `GrassLight::lightmap` says how the light map coordinates of the *ground* follow
  from X and Z (`Vertex::lightmap_uv = at_origin + x * per_x + z * per_z`, then the
  `LightmapRect` the ground is drawn with). It is read at each root. One patch has
  one such function: do not let a patch cross ground meshes with different ones.
- Without a light map: `GrassLight::cube`, otherwise the sky of the `Atmosphere`,
  which is also used while `Effects::baked_light` is off.
- Fog and tone mapping are those of everything else.

## With the distance

- From `full` on fewer blades are drawn (`full / distance` of them), each up to
  twice as wide. A blade shrinks before it is left out.
- From `fade_start` to `fade_end` blades get shorter until nothing is left. A
  patch that is entirely beyond costs nothing.
- Blades have 5, 3 or 1 triangles, chosen for each patch from their height in
  pixels. They never get much narrower than a pixel, or they would glitter.

## Wind

The picture depends only on the time, not on the frame rate. `Wind::time` sets it
for scripted runs; `None` is `Context::elapsed`. Changing `speed` while the grass
is seen makes the blades jump.

## Passes and costs

Grass is drawn in the scene pass, after the meshes, so its time is part of
`GpuTimes::scene`. `RenderStats::grass` counts it separately; an instance is a
plant, not a blade.

Not in the depth for the ambient occlusion: with it that pass takes many times as
long, for a slightly darker ground that the dark roots already suggest.
`GrassView::occlusion` and `GrassView::shadows` switch both on for comparison.
