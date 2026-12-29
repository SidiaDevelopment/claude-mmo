# Bright light, bloom and tone mapping

The scene is drawn as linear light in 16-bit floating point numbers, with 4
samples for each pixel (or fewer, see [below](#fewer-pixels-and-samples)), and can be brighter than white. A last pass turns it into
the picture: bloom, then exposure and tone mapping for each sample, then the
average of the samples. The UI is drawn on top of that, so nothing of this
touches it.

With nothing set, the picture is the one from before there was bloom.

## Use

```rust
ctx.set_bloom(Some(Bloom::default()));  // None: off, as at the start
ctx.set_emissive_strength(5.0);         // 1: as at the start
```

Both stay until changed and can change every frame, so an evening can turn the
lamps up. They need each other: without bloom, strong emission only looks whiter;
without emission, only highlights and additive particles glow.

| `Bloom` | | Default | Advice |
|---|---|---|---|
| `intensity` | part of the bright light that is spread | 0.2 | 0.2 subtle, 0.5 strong |
| `threshold` | this bright and more is spread, nothing below half of it | 4 | not below 3 by day, or the sky glows (a bright one is about 2) |
| `radius` | 0 to 1, a part of the picture | 0.7 | 0.5 to 0.8 |

With `threshold: 0.0` all light is spread, like in a misty lens: intensity 0.03 to
0.06.

**Emission**: 4 to 6 for lamps and portals. From about 5 on, colours turn
visibly paler in the middle; that is the film curve. By day 5 looks like a lamp
that is switched on; use 1 to 2 for "off". For one mesh alone, a
`Vertex::glow` above 1 multiplies the strength (`glow: 2.0` is twice as bright).
A glowing surface does not light anything around it; put a light there
(`LIGHTS.md`).

`Effects::tone_mapping` off: bloom still works, and what is brighter than white
is cut off. `Atmosphere::exposure` has no effect then, as before.

## Colours at night

While there is a `Night` (`SKY.md`), dark tones get paler and bluer, as eyes see
them in the dark: `ctx.set_night_look(NightLook::default())` is what is set at the
start, `NightLook::NONE` switches it off. It comes in with dusk. What a lamp lights
is brighter than `below` and keeps its colours. Without a `Night` it does nothing.

## Fewer pixels and samples

```rust
ctx.set_samples(4);         // 1, 2 or 4 for each pixel; 4 as at the start
ctx.set_render_scale(100);  // 50 to 100 percent of each side of the frame
```

- **Samples** smooth the edges of triangles, and of holes in leaves and fences. With 1
  both have steps: nothing else in the engine smooths edges. Not every graphics card can
  do 2; it gets 4 then, and `ctx.samples()` says so. A change makes pipelines, water, rain
  and clouds anew, once, in the next frame that needs them.
- **Scale**: the scene and everything that is calculated for its pixels (ambient
  occlusion, clouds, the copies for water, bloom) get smaller; levels of detail and grass
  are chosen for that size as well. After the tone mapping the picture is made as large as
  the frame (`upscale.wgsl`): sharper than a bilinear filter, but never brighter or darker
  than the four pixels around. The UI, screenshots, films and everything the game gives or
  gets in pixels (`viewport`, `world_to_screen`) keep the size of the frame. At 100 there
  is no such pass.

## Cost

`Context::post_times()` has the time of particles, bloom and the final pass. All
three are also part of `GpuTimes::scene`, so that old totals stay right.

RTX 3090, other programs running, short samples, so only roughly:

| | 1280x720 | 2560x1440 |
|---|---|---|
| Final pass | 0.03 ms | 0.08 to 0.11 ms |
| Whole scene compared with before, no bloom | about the same | + 0.06 to 0.11 ms |
| Bloom | 0.12 ms | 0.28 ms |
| More memory for the scene | 15 MB | 59 MB |
| Memory for bloom | 2.5 MB | 10 MB |

## For whoever writes shaders for the scene

- Return **light**: neither tone mapping nor exposure. `with_fog(light, distance)`
  takes light and returns light.
- `shown_as(color)` gives the light that the final pass will show as exactly this
  colour; `tone_map` is its opposite. Sky and fog colours go through `shown_as`
  because the game chooses them as they should appear. A bright sky is about 2, a
  white one 13, which glows. The calculated sky (`SKY.md`) is light and does not
  go through it.
- With a calculated sky, fog is `with_sky_fog(light, world)` instead: `if
  has_sky()`. Ambient light is `ambient_from(normal)` in both cases.
- The film curve is in `tone.wgsl`, which is compiled in front of `common.wgsl`;
  `sky.wgsl` comes after that and needs its bind group as group 3; then
  `shadow.wgsl` and `wind.wgsl` where they are needed (`SHADOWS.md`). A pipeline
  that does not use a group before it needs an empty group there, not a gap; see
  `SkyPass::nothing`.
- The picture of the scene is only averaged in the final pass (`post.wgsl`). A
  pass in between can read `Targets::color_msaa`, or blend into it.
- `Targets::size` is the size of the scene, not of the frame, and `Targets::samples` can be
  1. The textures are then of another type: write the shader for several samples, give it to
  `reading_scene` (`targets.rs`), and say `multisampled: samples > 1` in the layout. A
  shader that reads more than the first sample has `const SCENE_SAMPLES: i32 = 4;`, whose
  number is replaced.
- Whatever keeps a bind group that reads the scene compares `Targets::id` and not the size:
  a size comes back, with other textures.
- What is drawn into the scene is made for a number of samples: add it to
  `MeshPass::set_samples`.
