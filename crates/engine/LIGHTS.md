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

Of the lights with `shadows: true`, those closest to what the camera looks at get
them: `LocalLighting::shadows`, 2 by default, 0 to 32. They fade in and out within
a quarter of a second. Each map (six for a light, one for a cone up to 65 degrees
at each side) is drawn again only when something in it changed, at most
`shadow_updates` in a frame. A lantern in an empty street costs nothing after the
first frame; one with a walking character costs the maps the character is in.

- Things closer than `shadow_start` throw none: it keeps the housing of a lantern
  from darkening the street. Too large, and legs beside a fire lose their shadow.
- Give no shadows to a light that is carried: it redraws all maps every frame.
- `draw_light` and `flash` never have them.
- Grass receives shadows but throws none. Plants throw the shadow of calm air.
  Particles ignore shadows.

The maps of all these lights are kept, six of `shadow_resolution` squared for each:
32 lights at 512 texels are 200 MB, at 256 texels 50 MB. For a place with many
lanterns take more lights with smaller maps, so that none in view is without.

A light with `capped: true`, as `PointLight::lantern` has it, lights nothing above
itself while it has no shadow. That only helps against the roof it hangs under:
to the sides its light still passes through walls.

Without a shadow, light passes through walls. Keep the radius of lights in rooms
small.

## Cost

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
