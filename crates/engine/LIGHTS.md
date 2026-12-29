# Light

First local lights; then
[light from the sky and from what is around](#light-from-the-sky-and-from-what-is-around),
and [what the weather sets](#for-the-weather).

# Local lights

Lanterns, windows, fires, portals and spells light what is around them: models
(with normal maps and highlights), ground, grass and particles. To see them,
always with `--night 22,0.5 --clouds 0.2,100 --bloom 0.3 --emissive 5`:
`--lit fire|wall|portal|spot|many`, `--street --lamps --lights 11`, or `--grass
--lights 1`.

## Use

```rust
// Shines until the LocalLight is dropped. Keep it.
let lantern = ctx.create_light(PointLight::lantern(glass));

ctx.place_light(&torch, hand);          // every frame, for what moves
ctx.set_light_on(&lantern, night);
ctx.change_light(&portal, PointLight::portal(place, blue));

ctx.draw_light(PointLight::spell(at, blue));        // this frame only
ctx.flash(PointLight { intensity: 25.0, radius: 10.0,
    ..PointLight::spell(hit, orange) }, 0.5);       // once; fades by itself

ctx.set_local_lighting(LocalLighting { shadows: 0, ..ctx.local_lighting() });
ctx.set_light_time(Some(12.5));  // scripted runs: always the same picture
```

## Values

`intensity` is how bright a white surface facing the light is at one metre, in
the unit of the sun (white in full daylight is about 1). It falls with the square
of the distance and reaches exactly zero at `radius`. Take the closest one and
change it: `PointLight { radius: 8.0, ..PointLight::lantern(place) }`.

| | Intensity | Radius | Shadows | Place it |
|---|---|---|---|---|
| `lantern` | 8 | 12 | yes | in the middle of the glass |
| `window` | 2.5 | 6 | no | 0.2 to 0.3 m in front of the glass |
| `campfire` | 11 | 14 | yes | 0.7 m above the ground |
| `torch` | 4 | 9 | no | in the flame |
| `portal` | 8 | 12 | no | a little in front of its middle |
| `spell` | 5 | 7 | no | at the spell |
| a strike, with `flash` | 15 to 30 | 8 to 12 | never | a little off the wall |

A light does not make its source glow: the glass still needs its emissive
strength (4 to 6), a fire its particles.

**Day and night.** The game changes nothing. Daylight outshines the lights in the
shader (`LocalLighting::daylight`): full strength at night, also under a full
moon, clear at dusk, almost nothing at noon. It follows the sun and sky colours of `set_light`. Set it to 0
for rooms under a bright sky.

**Colour.** The ready flames are redder than they look on white: on green grass a
yellow light turns olive. Grass reflects no red to speak of, so its lit part stays
ochre at best.

**Flicker** (`Flicker::FIRE`, `LANTERN`) follows from the time alone. Lights made
with `create_light` do not flicker together.

## Shadows

Every light with `shadows: true` has a *plain* shadow: six small maps (128 texels)
with everything that is large and stands still, but nobody who walks. So light never
shines through walls, however many lights there are (up to 128; of more, the closest).
Those closest to what the camera looks at have a *sharp* one as well, which takes its
place: `LocalLighting::shadows`, 2 by default, 0 to 32. It comes and goes in 0.6 seconds,
and all that is seen of it is that the shadow gets sharper or softer. With 0 there are no
plain ones either. Places that are left over go to the closest lights that are not in
view. Each map (six for a light, one for a cone up to 65 degrees
at each side) is drawn again only when something in it changed, at most
`shadow_updates` in a frame. Those with somebody who walks where the camera is aimed at,
so the player's own character, come first and do not count (up to 24, within 70 % of
the radius of the light). Of the others the closer ones wait less. A lantern in an empty street costs nothing after the
first frame; one with a walking character costs the maps the character is in, and of these
only the character, not the houses, and only while they can be seen; see
[SHADOWS.md](SHADOWS.md#maps-of-lamps).

- Things closer than `shadow_start` throw none: it keeps the housing of a lantern
  from darkening the street. Too large, and legs beside a fire lose their shadow.
- Give no shadows to a light that is carried: it redraws all maps every frame.
- `draw_light` and `flash` never have them.
- Grass receives shadows but throws none. Plants throw the shadow of calm air.
  Particles ignore shadows.

Plain maps are drawn when a light is new, at most 12 in a frame, and compared with the
world for 8 lights in a frame, in turn. They have 0.4 MB for each light: 42 MB for the
112 lanterns and fires of the town.

The sharp maps are kept too, six of `shadow_resolution` squared for each:
32 lights at 512 texels are 200 MB, at 256 texels 50 MB. Up to half as much again, but
at most 48 MB, is for what stands still in them. For a place with many
lanterns take more lights with smaller maps, so that none in view is without: the game
takes 32 from its "Lighting" Medium on. In the town at night (2560x1440, RTX 3090) that
costs up to half a millisecond more than 8. The plain ones cost another 0.3 to 0.6 there.

Before there were plain shadows, the lights without a sharp one shone through walls, and
whole roofs got lighter or darker whenever it was another one's turn: over the town 75 of
the 112 are in view at once. Shortening lights that have no shadow, instead of letting them shine through walls at
their full reach, was tried: most of what they light is in the open, so their light then
grew visibly with every shadow that came, and pictures were farther from the right one.

A light with `capped: true`, as `PointLight::lantern` has it, lights nothing above
itself while it has no shadow. That only helps against the roof it hangs under:
to the sides its light still passes through walls.

Light of a light without `shadows` passes through walls. Keep the radius of such lights
in rooms small.

## Cost

A light that adds less than 0.004 to a white surface is left out, and fades up to twice
that (`UNSEEN` in `lights.wgsl`): most lights that reach a place are that weak, and each
costs a look at its shadow. Faint light (`FAINT`) and what is further than 20 m from the
camera do without the good filter, and so does a light that adds less than a quarter of
what the lights before it in the cell add up to (`MINOR_LIGHT`).

The view is divided into 20 x 12 x 24 cells; each pixel looks only at the lights
of its cell. So the cost follows the lights **that overlap at a place**, not
their number in the map. Small radii are the cheapest improvement. At most 512
lights in view and 255 in a cell; the nearest stay. Without any light in view the
picture is bit for bit the one without this system.

`ctx.local_light_stats()` has the numbers; `shadow_time` is part of
`GpuTimes::shadows`.

## For who changes the shaders

`lights.wgsl` comes after `shadow.wgsl`. Its data is in group 2, bindings 5
(lights), 6 (cells) and 7 (shadow maps). Everything stands behind
`has_local_lights()`. Local light is added after ambient occlusion, which
therefore does not darken it. A wrong order of the files fails only at run time:
run the demo with `--sky` and with `--glow` and look for `graphics error`.

# Light from the sky and from what is around

Ambient light knows the shape of the world. Under a roof, between houses, under
trees and under the pier less of the sky arrives, and what the sun lights throws
soft light in its own colour onto what is near it. All of it is worked out while
the game runs, from the meshes that are drawn: nothing is baked, and nothing has
to be done when a map or a model changes.

```rust
// Once for each map: what stands there and does not move.
let around = Surroundings::new(low, high, things);  // (Mesh, Mat4, Color)
// When the map is shown. The same one again costs nothing.
ctx.set_surroundings(Some(&around));
ctx.set_lighting(Lighting::Medium);
```

`low` and `high` are the corners of the space in which it is worked out. Outside
of it everything sees the whole sky, and the border fades. Begin below the lowest
ground and end above the roofs. Leave out what is thin (grass, flowers) and what
moves (characters, boats): they receive this light, but do not change it.

| | Low | Medium | High |
|---|---|---|---|
| Hidden sky | yes | yes | yes |
| Light thrown back by what the sun lights | no: only that of the plain ground | yes | yes |
| Cells | 1 m | 0.6 m | 0.5 m |
| Directions for sky / sun | 24 / 0 | 48 / 64 | 80 / 128 |

If the space needs more than 3.2 million cells, they get larger.
`ctx.surroundings_stats()` says how large they are.

## How it works

`render/surroundings.rs` begins with the steps. In short: the meshes are drawn
into cells, each cell looks for the sky in a few dozen directions, and then for
the sun and for sunlit cells. The result is one picture in three dimensions that
holds **shares of light, not light**: they are multiplied with the sky and the sun
of the moment in `ambient_at` (`sky.wgsl`). So dusk, the shadows of clouds and a
flash count in the same frame without any work. Only the *direction* of the sun is
in the picture. After it has moved by 0.4 degrees that part is calculated again,
spread over frames.

- One bounce, and no light of lamps in it. What was thrown back more often is a share of
  the light of the open sky (`MORE_BOUNCES` in `sky.wgsl`), larger where less of the sky
  is seen: it is what one sees by deep under a roof.
- A wall thinner than a cell is one cell thick, and very thin things (a fence, a
  rope) hide only a part. Light does not leak through closed walls of houses, but
  corners are as soft as the cells are large. What is smaller than that is the job
  of the ambient occlusion on the screen (`POST.md`), on top of it.
- Shiny things reflect less of the sky where less of it is seen.

# What the light of the surroundings costs

Town, 2560x1440, RTX 3090, best frame of 4 seconds: with baked light 2.56 ms, now
2.47 (Low), 2.55 (Medium), 2.63 (High). When the sun has moved by 0.4 degrees, the
sunlit surroundings are calculated anew over several frames. One of these takes
about 0.3 ms longer on Medium and 0.9 on High; Low has nothing to calculate. With a
day of 20 minutes that is a few frames about every second.

# For the weather

Two calls each frame. In the game both are in `crates/scenery/src/skies.rs`:
`change_light`, and `Ground::show` for the flash.

```rust
ctx.set_light_levels(LightLevels {
    sun: 0.15,   // factor on sun or moon
    sky: 1.0,    // factor on the light of the sky
});
ctx.set_weather(Weather {
    lightning: Some(Lightning { place, light: 0.7, color: Lightning::WHITE, bolt }),
    ..weather
});
```

- `sun` counts for everything that comes from the sun or moon: light, highlights,
  the light on clouds, and what sunlit ground and walls throw back. Shadows keep
  their shape and get fainter by themselves.
- `sky` counts for the ambient light and for reflections of the sky, not for how
  the sky looks. `Sky::brightness` changes both, so an overcast day needs only that.
  The game uses `sky` to keep a little more light on stormy nights than the black
  sky would give, or nobody away from a lamp would be seen.
- `Lightning` has a place, a strength and a colour. While it is stronger than the
  sun it is the light that throws shadows. The rest of its light comes from the
  whole sky: it gets to where the sky is seen, and hardly under a roof.
- All of it counts in the same frame. The factors stay until they are changed;
  `LightLevels::default()` is fine weather.
- To try it: the demo with `--outdoors --sky --levels 0.2,0.5`.
