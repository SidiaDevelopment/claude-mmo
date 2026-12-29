# The calculated sky

A sky with a sun, haze and clouds for any height of the sun, and the ambient
light, the reflections and the fog that belong to it. Code: `src/sky.rs`,
`src/night.rs`, `src/scattering.rs`, `src/render/sky.rs`, `src/render/sky*.wgsl`. To see it:

```
MMO_SILENT=1 cargo run -p engine --example demo -- --outdoors \
    --clouds 0.4,100 --sun 5,200 --screenshot sky.png --frames 20
```

`--sky`, `--clouds`, `--haze` and `--night <hour>,<age of the moon>` work with every
scene of the demo.

## Use

```rust
// Once for each map, after `set_atmosphere`.
let sky = Sky {
    haze: 1.0,
    ground: Color::linear(0.16, 0.17, 0.10), // mean colour of the ground
    clouds: Clouds { cover: 0.4, ..Clouds::default() },
    fog: SkyFog { base: 0.0, falloff: 60.0, sun: 1.0 },
    ..Sky::default()
};
ctx.set_sky(Some(sky));

// The sun: its direction as always, and a colour that fits.
ctx.set_light(Light {
    direction,
    color: sky.sunlight(direction),
    ..light
});
```

`ctx.set_sky(None)`, as at the start, is exactly the picture without all this.

## What to set for each map

| | |
|---|---|
| `Light::direction` | also the sun in the sky. May point upwards: then the sun has set |
| `Light::color` | the game's choice; `Sky::sunlight` gives one that fits, black after sunset. The sky does not change it by itself |
| `Sky::ground` | average of the ground texture in linear light, as for grass. Lights undersides and is what the lower half of metal reflects |
| `Sky::haze` | 0.5 to 2 for fine weather, 5 for milky air |
| `Clouds::cover` | 0.3 to 0.5 for a fine day. From 0.5 on the air gets grey too |
| `Clouds::time` | `None` in the game; a fixed number for repeatable pictures |
| `SkyFog::base` | height of the lowest ground that is walked on |
| `Atmosphere::fog_start`, `fog_end`, `exposure` | as before |

Not used any more while there is a sky: `Atmosphere::fog_color`,
`set_sky_color`, and `sky_light` and `ground_light` of the `Atmosphere`.

Maps inside of something (caves, cellars): better no sky, or reflections and fog
have the colours of one.

## Light

- **Diffuse**: spherical harmonics with nine colours of the same sky, clouds and
  ground, instead of a blurred cube; they are as good for this and need no
  texture, so that grass can use them for each vertex. They keep half of the
  colour of the sky: eyes take blue shade for grey.
- How much of it arrives at a place, and what the ground and walls around it throw
  back, is in `LIGHTS.md`. The weather's factors (`set_light_levels`) are there
  as well.
- **Reflections**: a cube of 64 x 64 pixels with five versions for roughness 0 to
  1 (GGX, 512 samples each), multiplied with Karis' analytic fit of the split sum.
  Everywhere, for materials that shine; see `TEXTURES.md`.
- What hides the sky from a place hides it in reflections: the ambient light
  there (with the surroundings and the screen-space occlusion), compared with what an open
  place would get, says how much. The rest of the reflection gets the colour of
  the ambient light.
- `Effects::sky_light` off: ambient light is `Light::ambient`, as before; sky,
  reflections and fog stay.
- The cube has the average of the clouds, not each single one, and no sun: the
  highlight of the `Light` is the sun.

## Fog

- Its colour is that of the clear sky in the same direction, brighter towards the
  sun, so far hills end in the sky without an edge.
- `fog_start` and `fog_end` hold for a view along the ground at `SkyFog::base`.
  Higher up there is less of it, below more (at most twice as much).
- The last quarter before `fog_end` always becomes completely fog, at any height:
  what is not drawn beyond is never missed.
- It is mixed as light, unlike the fog without a sky, whose colour appears as it
  was chosen. The sky is light as well: neither of them goes through `shown_as`
  (see `POST.md`).

## Bloom

The sun's disc is up to 80 times as bright as a white surface, so with
`set_bloom` it glows; the default `Bloom` fits. A low sun glows less visibly,
because the sky around it is bright. Without tone mapping the sky around a low
sun is cut off to plain yellow.

## Night and time of day

```rust
// In every frame, or in steps.
let night = Night {
    brightness: 1.0,
    ..Night::at(hour, 45.0, moon_age) // hour 0 to 24, latitude, 0.5 is a full moon
};
let (direction, color) = night.main_light(&sky);
ctx.set_sky(Some(sky));
ctx.set_night(Some(night));
ctx.set_light(Light { direction, color, ..light });
```

- With a `Night` the sun of the sky is at `Night::sun`, not where the `Light`
  comes from. Without one everything is as before: no stars, no moon, and
  `Sky::night` is all that is left after sunset.
- `Night::at`: north is -Z, east +X. The sun rises at 6 and sets at 18, always.
  For anything else set `sun`, `moon` and `turn` (of the stars) yourself.
- `Night::main_light` is the sun, or the moon when the sun is 0.8 degrees below
  the horizon. Both are black at that moment, so shadows change unseen. It is
  made from `Sky::sunlight` and `Sky::moonlight`.
- **`brightness` is the setting for how dark the night is**: moonlight, moonlit
  air and clouds, and the light without a moon. Stars and disc keep theirs; stars
  have `stars`. At 1, open ground gets about a quarter of the light of noon under a
  full moon and an eighth without one. That is far more than in reality: one can
  walk without a lamp, but a lamp is much brighter.
- Eyes get used to the dark inside of `Sky` (the light falls by a factor of about
  fifteen at sunset, not a thousand), so `Atmosphere::exposure` can stay.
- **Stars**: about 25,000 over the whole sphere, half of them only just visible, from a rule and not from a
  catalogue, so there are no known constellations. A star is a round spot that is
  never smaller than 0.6 pixels (sigma), with less light for each pixel where
  pixels are large, so it does not come and go while the camera turns. They pale
  against a bright sky (dusk, near the moon), in haze and behind clouds.
- **Moon**: lit from where the sun is. Its phase changes the moonlight as well,
  less than in reality. By day it is pale. It lights the clouds around it.
- The night is in the ambient light, the reflections and the fog, through the
  same way as the day.
- Dark tones get paler and bluer in the final pass; see `POST.md`.
- For the shadows, a moving moon is the same as a moving sun; see `SHADOWS.md`.

## Clouds with a thickness

```rust
ctx.set_cloudscape(Some(Cloudscape::default()));   // None: the flat layer
```

It needs a `set_sky`, and stays in effect until changed. What the game sets:

| | |
|---|---|
| `quality` | `Low`, `Medium`, `High`: an option for the player. `Off` is the flat layer |
| `Sky::clouds.cover` | as for the flat layer; 0.3 to 0.5 has single clouds, from 0.8 it is closed |
| `Sky::clouds.front` | a line of other clouds that comes or goes: where to (`toward`), how many metres it is past the middle of the world (`edge`, below 0 before it comes), how wide it is, and cover and brightness on both sides, the latter compared with that above the camera. `None` changes and costs nothing. The flat layer does not show it |
| `Sky::clouds.velocity` | only the speed. The direction is that of `set_wind`, or say both in `velocity` |
| `base`, `top` | heights in the world. The camera must stay below `base`: from inside or above there are no clouds |
| `scale` | how large the clouds are; 1: masses of one to three kilometres, in groups |
| `density`, `evolution` | thinner or thicker; how fast they change |
| `shadows` | how much of the sun or moon a thick cloud takes from the ground; the default is 0.95, 0 is none |

`ctx.cloud_time()` is their time on the graphics card; `GpuTimes::scene` has it too.
In the demo: `--volume medium --clouds 0.45,100 --cloud-scale 1 --cloud-shadows 0.95`.

- **Drawing**: `clouds.wgsl` walks through the layer, with the map of the flat clouds
  for where they are and two small pictures with three dimensions for their shape.
  In each frame a quarter of the pixels is new. `clouds_join.wgsl` takes the others
  from the last frame, from where that place in the sky was then. The sky pass lays
  the result behind everything, sample by sample; it knows nothing of the scene, so
  trees and roofs have no bright edges.
- **Standing still**: with a fixed `Clouds::time`, still light and a still camera the
  picture is finished after 128 frames and does not change any more. Frame 20 differs
  from it at the edges of clouds. The same frame number is always the same picture.
- **Turning quickly**: what was not in the last frame is not taken from it; for a few
  frames it is a little coarser there. A jump of the time, the light or the settings
  starts anew.
- **Moving**: the old pixels are read with a sharp filter (`cloud_sharp.wgsl`). A
  plain one blurs them again in each frame, which only shows when clouds move: judge
  sharpness without a fixed time.
- **Undersides**: light from the sky gets weaker the more cloud there is above, and
  what hangs down gets more from the ground and the sides. A low sun shines from a
  little below.
- **Shadows** are one picture around the camera for all scene shaders
  (`below_clouds` in `sky.wgsl`), as large as one sees in the fog and 100 m more on each
  side, at most 2 x 2 km (without fog). A pixel is always 4 m. They fade out for a sun lower than 9 degrees, and
  towards a cover of 1, for which `Sky::light` is weak already. They have the
  shape of the clouds between there and the sun, with an edge some metres wide. In fog
  that ends after 100 m an edge crosses the view in some seconds, then it is dark or
  bright for a minute or more; faster clouds make that more frequent.
- Ambient light, reflections and fog still have the average of the clouds.
- The first frame with them makes the noise and the shaders (see below): set them
  while the game loads.

## Cost

- Nothing changes: one small upload in each frame. The clouds only move.
- The sun moves: the light is calculated in parts, 4 of 48 rows in a frame, and
  shown when it is complete, every 12 frames. About half a millisecond of the
  main thread per frame.
- Another sky, or a sun that jumps by more than two degrees: at once, 5 ms; with
  another haze 13 ms, and the first time 22 ms. Set the sky while loading.
- Whenever new light is shown, the graphics card fills the cube for reflections
  again: 0.28 ms in that one frame (RTX 3090).
- Graphics card otherwise: below 0.05 ms at 2560 x 1440 (GPU of the development computer).
  Memory: 0.5 MB, also without a sky.
- With a `Night`: 0.05 ms more at 1280 x 720 and 0.2 ms at 2560 x 1440 if stars
  fill the whole picture, less where something stands in front of them; without
  stars 0.01 ms. On the main thread not measurable.

Clouds with a thickness, in ms on an RTX 3090 with a sky that fills most of the
picture, cover 0.5. The best tenth of short samples, while other programs used the
card:

| | 1280x720 | 2560x1440 |
|---|---|---|
| `Low` | 0.13 | 0.22 |
| `Medium` | 0.21 | 0.39 |
| `High` | 0.38 | 0.94 |

The noise takes about 15 to 20 ms once (50 to 100 ms the first time after the start of the
program, with its shaders), all pipelines of the sky together about 0.4 s when the
driver has not seen them. `cargo test -p engine --release how_long_the_noise_takes --
--ignored --nocapture` measures it.
