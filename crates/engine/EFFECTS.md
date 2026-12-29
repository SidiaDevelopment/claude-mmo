# Surfaces of light

Circles of runes, bolts, pillars, shockwaves, domes and the trail of a blade:
flat or simple shapes with a picture on them that only add light or hide what is
behind them. They are not lit, cast no shadow and are seen from both sides. To
see them: `cargo run -p engine --example demo -- --vfx --bloom 0.25`.

Particles (`PARTICLES.md`) are for many small things; these are for the few large
ones. A spell usually needs both, and a light (`LIGHTS.md`: `draw_light`,
`flash`), because a surface lights nothing around it.

## Use

```rust
// Once. Grey pictures are masks; see below.
let runes = ctx.load_effect_picture("assets/vfx/runes.png")?;
let noise = ctx.create_effect_picture(width, height, &rgba)?;

// In every frame in which it is seen.
let look = EffectLook {
    picture: Some(runes.clone()),
    color: Color::linear(3.0, 1.0, 6.0),
    alpha: fade,                       // the game counts the time
    ..EffectLook::default()
};
let place = Mat4::from_translation(ground) * Mat4::from_rotation_y(age * 0.3)
    * Mat4::from_scale(Vec3::splat(radius));
ctx.draw_effect(EffectShape::Quad, place, &look);

// The trail of a blade: the edges of the last moments, the newest first.
ctx.draw_ribbon(&points, &trail_look);
```

Nothing is kept from frame to frame: what is not drawn again is gone, and what
moves, moves because the game gives other numbers. The engine has no clock for
surfaces; a scripted run that gives the same numbers gets the same picture.

## Shapes

Every shape has the **radius 1** (a `Quad` is 2 by 2) and is made larger, turned
and placed by the transform: `Mat4::from_scale(Vec3::splat(3.0))` gives a ring
with a radius of 3 m. `u` and `v` say where the picture's left to right and top to
bottom end up, both from 0 to 1.

| Shape | Where it is | `u` | `v` |
|---|---|---|---|
| `Quad` | flat, facing up: -1 to 1 along X and Z | along X | along Z: upright for somebody who looks down on it with X to the right |
| `Billboard` | a square that faces the camera, around the place of the transform | to the right on the screen | down on the screen |
| `Beam` | a strip from the origin to 1 along Y that turns around that line to face the camera | across | along Y, 0 at the origin |
| `Ring { inner }` | flat around the Y axis, from the radius `inner` (0 to 1) to 1 | once around | 0 at the inner edge, 1 at the outer |
| `Sphere` | a ball | once around | 0 at the lowest point, 1 at the highest |
| `Dome` | its upper half | once around | 0 at the rim, 1 at the top |
| `Tube { top }` | a wall around the Y axis from the origin to 1 along Y, open at both ends: radius 1 below and `top` above (0 a cone, 1 a pipe, more a funnel) | once around | 0 below, 1 above |
| `Decal` | nowhere itself: a box of -1 to 1 along X, Y and Z, and the picture is laid on whatever of the world is inside it, as seen from above | along X | along Z |

- `u` goes around from +X towards +Z.
- On `Sphere`, `Dome` and `Tube` the top row of a picture is **below**, because
  `v` runs upwards. `uv_scale.y: -1.0` turns it over. For noise and streaks it
  makes no difference.
- **Billboard**: the scale along X and Y is its size on the screen, and a turn
  around Z (`Mat4::from_rotation_z`) turns the picture on the screen. Any other
  turn is of no use.
- **Beam**: the scale along Y is its length and along X half its width:
  `Mat4::from_translation(from) * Mat4::from_quat(Quat::from_rotation_arc(Vec3::Y,
  direction)) * Mat4::from_scale(Vec3::new(0.2, length, 1.0))`. Seen from the end
  it is a line; put a billboard there.
- **Decal**: for marks on the ground. It is drawn as a sheet close before the
  camera that looks up the depth of the world behind each pixel, so it lies on
  slopes and steps and is seen from inside its box as well. It fades out
  towards the top and the bottom of the box; keep the box low (a small scale
  along Y), or what stands in it is painted too. `rim`, `softness` and
  `distort` do nothing on it.
- A flat shape that should stand is turned by the transform
  (`Mat4::from_rotation_x(PI / 2.0)` for a gate).

## Ribbons

`draw_ribbon(points, look)`: each `RibbonPoint` is one edge across the strip, in
the world: `a` and `b` are its two sides (the base and the tip of a blade), and
`along` is where it is from the newest end (0) to the oldest (1). `u` is `along`,
`v` goes from `a` (0) to `b` (1).

The game samples the blade in every frame, keeps the last points (a quarter of a
second is a good trail), drops the old ones and sets `along` to `age /
longest_age`, newest first. The engine rounds the strip between them (eight steps
on a curve through the points, fewer if there are more than 64 points), so that a
fast swing at a low frame rate is an arc and not a polygon. Fewer than two points
draw nothing.

A trail wants `fade_u: [0.0, 0.9]` (it fades towards the old end) and a `fade_v`
that is soft at the base. A bright line where the tip went is a second ribbon of
the last tenth of the blade.

## Pictures

`create_effect_picture(width, height, rgba)` and `load_effect_picture(path)` (PNG:
grey or coloured, with or without alpha, 8 or 16 bits) return an `EffectPicture`.
It is cheap to clone, repeats in both directions, has smaller versions for what is
far away, and is freed with its last clone. Colours are sRGB, as painted.

- **A picture that is grey everywhere and has no alpha is a mask**: its grey is
  how much is seen, and the colour comes from the look. That is the usual kind:
  one picture of runes for spells of every colour. It does not matter whether the
  file is stored as grey or as RGB.
- **Any other picture** brings its own colours, which the look's colour
  multiplies, and its alpha is how much is seen. With `Additive` black adds
  nothing, so it needs no alpha.
- No picture is plain white: the shape, the fades and `rim` alone make rings,
  glows and beams.

Make pictures that fit themselves at the edges if they are to scroll.

## The look

`EffectLook` is plain numbers; `..EffectLook::default()` is white light that only
adds.

| Field | | Default |
|---|---|---|
| `picture` | `None` is white | `None` |
| `uv_scale`, `uv_offset` | how often the picture repeats along `u` and `v`, and by how many of itself it is moved. Add to the offset in every frame to let it run; negative scale turns it over | 1, 0 |
| `mask`, `mask_scale`, `mask_offset` | a second picture that the first is multiplied with, with its own scale and offset: noise that drifts through a pillar | `None`, 1, 0 |
| `dissolve` | eats the surface away, from 0 (all there) to 1 (all gone): first where the mask is dark, or the picture if there is no mask | 0 |
| `dissolve_edge` | how soft the eaten edge is, as a part of the range from dark to bright; 0 is hard | 0.1 |
| `dissolve_glow` | how much brighter a thin line along the eaten edge is: 3 to 6 burns | 0 |
| `color` | linear; above 1 it glows with `set_bloom` (3 to 10 is usual). Its alpha is how much is seen | white |
| `alpha` | a factor on that, 0 to 1: to fade the whole in and out | 1 |
| `blend` | `Additive` adds light: fire, magic. `Alpha` hides what is behind: smoke, dark things | `Additive` |
| `rim` | 0: the same from every side. Positive: only where it is seen at a flat angle, as the shell of a dome or a bubble; 2 to 4, the larger the thinner. Negative: only where it is seen face on, fading to the outline: a core; -1 to -4 | 0 |
| `fade_u`, `fade_v` | the parts of `u` (and `v`) over which it fades in from the beginning and out to the end: `fade_v: [0.6, 0.15]` on a ring is a soft inner and a sharper outer edge | 0, 0 |
| `softness` | metres in front of something solid over which it fades, so that a dome does not cut a line into the ground: 0.2 to 0.5 | 0 |
| `distort` | bends the picture of what is behind it; see below | 0 |

- For `rim`, a `Billboard` counts as a ball and a `Beam` as a pipe: `rim: -2.0` on
  a plain billboard is a soft ball of light, and on a beam a round ray with soft
  sides. Bright colours need more (-4) before the sides look soft.
- `dissolve` needs something uneven to eat along: a noise as `mask`. With
  `dissolve_glow` nothing glows before it begins.
- With `Alpha`, the colour is that of the thing and `color.a` how dense it is.
  Fog covers it as it covers everything; of additive light the fog only takes away.
- Broken numbers do no harm: they count as the default.

## Bending what is behind

`distort` is in metres: what is behind the surface seems pushed by that much,
where the look is at its strongest (picture, mask, fades, `rim` and `softness`
count, `alpha` and `color` do not). The way it is pushed:

| Shape | Pushed |
|---|---|
| `Quad`, `Ring` | away from the middle, in its plane: a shockwave along the ground |
| `Sphere`, `Dome`, `Tube` | away from the surface: a bubble that magnifies |
| `Billboard` | away from its middle on the screen |
| `Beam` | away from its line |
| ribbon | the way that it went |

- `alpha: 0.0` with `distort` is only the bending: heat, a shockwave in the air.
  With both, the surface is drawn over what it bends.
- A scrolling noise as `mask` makes it shimmer.
- A negative `distort` pulls in.
- 0.2 to 0.6 is plenty. Nothing is taken from more than a fifth of the picture
  away, and nothing that stands in front of the surface is pulled into it.
- What it bends is the scene with water and rain, but **not other surfaces and
  particles**: those are drawn on top, unbent.
- Of a `Sphere`, `Dome` or `Tube` only one wall bends: the near one for a camera
  outside, the far one for a camera inside.

## Darkening the world

```rust
// In every frame in which it should be darker: 0 changes nothing, 1 is black.
ctx.dim_scene(0.6);
```

The amount is meant roughly as the eye sees it: with 0.5 the picture of the
world looks about half as bright, for which a third of the light is left
(`(1 - amount)` to the power of 1.5). From 0.9 on the tone mapping leaves
little but black of what no lamp lights.

For a spell that draws the light to itself. Like surfaces it is for one frame:
not called again, the world is as bright as ever. Of several calls in a frame
the strongest counts (they do not add up), and `ctx.scene_dim()` says what was
asked for so far.

- **Darker**: the light of the sun or moon with its highlights (also a flash of
  lightning that stands in for it), the ambient light of sky and ground and
  what the surroundings throw back, the sky itself with sun, moon, stars and
  clouds, the fog, what water and wet or shiny things reflect of the sky, and
  with all that everything lit by it: meshes, ground, grass, water, rain, and
  particles as far as they are `lit`.
- **Not darker**: local lights (`create_light`, `draw_light`, `flash`) and what
  they light, glowing materials (`Vertex::glow`), surfaces of light, ribbons
  and particles that are not `lit`, lightning bolts, and the interface. So a
  circle of runes keeps its brightness and its bloom, and a `draw_light` beside
  it still lights the ground of the darkened world.
- Local lights are weaker beside daylight (`LocalLighting::daylight`), and that
  follows the darkened light: by day a lamp gains while the world is dim, up to
  what it has at night. At night nothing changes for them.
- There is no automatic exposure that could undo it: `Atmosphere::exposure` is a
  fixed number, and the colours of the night (`PostSettings::night`) follow the
  night and the weather, not how bright the frame is.
- It is done where the light is added up, not afterwards on the picture: the
  five colours of the scene (sun, sky light, ground light, sky and fog) are
  multiplied before they reach the shaders, and what a calculated sky gives
  (ambient light, haze, reflections, the picture of the sky and clouds) is
  multiplied in the shaders with `scene_light()` of `common.wgsl`. What is kept
  from frame to frame (the light of the sky, the clouds, the surroundings) is
  not touched, so nothing has to be worked out again and nothing lags behind.
  It costs nothing.
- Fog over a surface of light or a lamp far away is as dark as the rest of the
  fog.

## Light that fills the picture

```rust
// In every frame in which it should be there: 0 changes nothing, 1 leaves
// nothing but the colour.
ctx.flash_scene(Color::linear(1.0, 0.95, 0.85), 0.7);
```

The white-out of a huge explosion. A surface of light cannot do it, however
large and bright: it is in the world, and whatever stands in front of it hides
it. This is not in the world. It is done in the last pass (`post.wgsl`,
`fs_finish`) on the finished picture of the scene, so it covers the ground,
meshes, water, the sky, particles and surfaces alike. The interface is drawn
afterwards and is not covered.

Like `dim_scene` it is for one frame: not called again, there is none. Of
several calls in a frame the strongest counts, with its own colour (they are
not added and their colours are not mixed), and `ctx.scene_flash()` says what
was asked for so far. The colour is the one the screen shows at 1: red, green
and blue from 0 to 1, beyond that they are cut off; alpha is not used.

What an amount `a` does to the light `c` of a pixel, with the flash colour `f`:

1. Before the night colours and the tone mapping, after the bloom was added,
   as light: `c * (1 + 8 e) + f * 0.03 * e / exposure`, with
   `e = a * a / (1.02 - a)`. That is an exposure so many times longer, which
   burns out what is bright first and reaches what is dark last, plus a little
   light for what is black and would stay black. `e` is 0.13 at 0.3, 0.48 at
   0.5, 1.5 at 0.7, 6.8 at 0.9 and 50 at 1.
2. After the tone mapping, as a colour: the picture is mixed with `f` by
   `smoothstep(0.1, 1, a)` to the power of 1.5 (0.05 at 0.3, 0.27 at 0.5, 0.64
   at 0.7, 0.95 at 0.9, 1 at 1), as the screen shows them (both to the power
   of 1/2.2, mixed, and back), so that a little of it over a dark picture is
   no grey veil. The film alone burns out to white, never to a colour, and
   never quite; this is what makes 1 exactly `f` in every pixel.

- With multisampling it is done for each sample, like the tone mapping.
- The bloom is spread before it: the glow around a lamp is over-exposed with
  the rest, the flash itself glows around nothing.
- Without tone mapping (`Effects::tone_mapping` off) the first step ends cut
  off at 1 instead of on the film; the second is the same.
- It costs a few multiplications in a pass that is there anyway, and nothing
  while there is no flash.

## Smoke with a body

`Context::draw_plume(transform, &Plume)` draws a cloud that the camera looks
into, for one frame: a `PlumeForm::Ball` or a `PlumeForm::Mushroom` (foot, stem
and a cap that rolls). The fragment shader walks along the line of sight
through the box of the form (`plumes.wgsl`, 72 steps), asks at each step how
much smoke is there (the distance to the outline, eaten into by the lumps of
the two noise pictures that the sky's clouds are made of), takes four steps
towards the sun for the shadow the cloud throws on itself, and adds the light
of `fire` where `heat` says it burns: deep inside, and seen through the gaps
between the lumps. It stops at whatever solid thing is in front.

That is done at half the width and height of the frame, for each cloud into a
picture of its own and only in the part of the screen where its box is
(`PlumeSight`). In the pass of the particles, when it is the cloud's turn, its
picture is laid over the scene (`plume_join.wgsl`): each pixel mixes the four
nearest ones of the picture, and of these mostly those behind which the scene is
as far away as behind itself, so that edges of solid things in and before the
smoke stay sharp. The smoke itself is a little softer than the scene. Particles,
also large ones of smoke, and surfaces are drawn at the full size.

`roll` turns the lumps of the cap around the ring it is made of and `rise`
moves those of the stem upwards; add to them in every frame. Sun, sky,
`dim_scene` and fog change it; local lights do not. Up to 8 in a frame: the first
ones that the camera sees. Those out of view take no place and cost nothing.

The two noise pictures are made on a thread by `Context::make_ahead`, or else in
the frame of the first cloud.

Lanterns, fires and the lights of spells light such smoke only after
`ctx.set_plume_lights(true)` (off at first; the client's option "Lights in
smoke"). Up to eight of the lights near each place in the cloud count; they
throw no shadows in it, and deep inside little of them arrives. A cloud then
costs up to a third more where lights reach it.

## What is drawn when

After everything solid, water and rain, in one pass with the particles, before
bloom and tone mapping. Nothing here writes depth; solid things in front hide it.

1. Everything that bends, the farthest first.
2. All surfaces, ribbons, plumes and particles as one list from far to near.
   A plume counts by the place its transform puts it (a mushroom: where it
   stands); of two at one place, the one asked for first is drawn first. A surface or
   ribbon counts as a whole by one place: where its transform puts it (a beam:
   its middle; a ribbon: the middle of its points). Each is drawn after the
   particles that are farther than that, and before those that are closer.

For light that only adds, the order makes no difference. For `Alpha` it does:
two that reach into each other, or smoke particles inside a large dark dome, are
only right as seen from one side. Give the larger thing `Additive`, or keep them
apart. Within one shape the far wall is not always drawn before the near one,
which shows only with `Alpha`.

## Cost

- What is out of view costs next to nothing: a box around each surface, ribbon
  and plume is tested first. No corners are made of it, and with `distort` it
  causes no copy of the scene.
- The main thread builds all corners anew for each frame: a `Quad` 4, a `Ring`
  130, a `Tube` 66, a `Dome` 297, a `Sphere` 561, a ribbon of 8 points 114.
  Measured: 32 surfaces with 4,800 corners take 0.1 ms. 48 bytes for each corner
  are uploaded.
- One draw call for each run of surfaces with the same picture and mask, and one
  more wherever particles lie in between.
- The graphics card pays for the pixels: **a dome that fills the screen costs as
  much as a few thousand sparks.** Both walls of a `Sphere`, `Dome` or `Tube` are
  drawn.
- `distort` in any surface in view copies the scene once (8 bytes for each
  pixel, 29 MB at 2560 x 1440; kept once it was needed). Without it there is no
  copy.
- A plume costs what its box covers of the screen, at a quarter of the pixels.
  Kept once they were needed: 8 bytes for each of these for every plume that was
  seen at once (7 MB at 2560 x 1440), and 4 for the distances.
- Without surfaces, plumes and particles there is no pass.

`RenderStats::surfaces` has the number of surfaces in view (`instances`), draw calls,
triangles and corners of the previous frame. Their time is in
`PostTimes::particles`, with that of the plumes and their pictures.

The scene of `--vfx` (28 surfaces, 5,000 triangles, 220 particles, 16 to 19 draw
calls), on the PC it was written on, short samples, so only roughly. The times
are those of the whole pass, particles included:

| | 1280x720 | 2560x1440 |
|---|---|---|
| All of it, seen from 14 m | 0.04 ms | 0.11 ms |
| With the dissolving dome filling the picture | 0.05 ms | 0.17 ms |
| With a bending ball filling the picture (copy of the scene included) | 0.07 ms | 0.23 ms |

## What it cannot do

- Light what is around: add a `draw_light` or a `flash`.
- Shapes of its own: a mesh as a surface, or a beam that bends.
- Sheets of several pictures that are played as a film (particles have two
  that do: `ParticleSprite::Blaze` and `Puff`).
- Sort the triangles within one shape.
- Bend other surfaces and particles.
