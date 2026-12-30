# Baked light for weak PCs, and an Ultra level

**Status: a trial of step 1 (direct light) is built, 2026-12-30. Nothing after it is
decided.** Options, Shadows, "Baked"; in a script `effect shadows baked`.

## How it works

The graphics card bakes when a map is entered. There are no files, no
build step, no light maps, and nothing can be out of date. Code:
`crates/engine/src/render/baked.rs` and `baked.wgsl`.

- **Sun and moon:** one 4096 map of everything that stands still, drawn again only when
  the light has turned by 0.25 degrees. Who moves has a small map of their own (1024, 24 m
  around the camera).
- **Fixed lamps** (`PointLight::still`): each gets six depth maps once. A compute shader
  then adds up all lamps in a grid of 0.4 m cells: how much light, and from where. A pixel
  reads the grid once instead of asking every lamp.
- **Two groups of lamps**, lanterns and fires, have a grid each (above each other in one
  texture). At dusk only two numbers change; nothing is baked. The lanterns are therefore
  also created by day, with an intensity of 0.
- **Roofs** are thinner than a cell, so a cell above one has light from below it, which was
  seen on the lower edges of the tiles. A picture of the place from above (2048, 16 MB) says
  what has nothing above it. There, light from below only counts if it is also there one
  metre higher (`from_still_group` in `lights.wgsl`): pennants keep it, roofs do not.
- **In pieces**: first the maps of some lamps in each frame, then some rows of the grid.
  Behind the loading screen 8 lamps or 1/8 of the grid, otherwise 1 lamp or 1/64. Until all is
  finished the lamps shine live, or the old grid of the same map stays.
- **Loading screen**: the client draws the map behind it (`Context::prepare_unseen`) until
  `Context::is_still_light_finished`, for 6 seconds at most, and for one frame with
  every other level: that one takes up to 0.03 s on the RTX 4070 and 0.3 s on the Iris (more
  in scripts, see "The slow first frame" in `docs/notes/engine.md`).

## Only the lamps

Options, Light shadows, "Baked" (`effect light_shadows baked`, `LocalLighting::still`): the
lamps as above, the sun with any other level. The level "Baked" of the shadows always has both.
Portals and spells still shine live, with shadows for up to 4.

Town at night, shadows Medium, median ms: RTX 4070 at 2560x1440 **5.4 -> 3.5**, with the far
sun map of [sun-shadows-next.md](sun-shadows-next.md) 3.2. Iris at 1920x1080 21.8, with that
map 19.4 (40.5 was measured with live lamps earlier the same day). About 100 MB more textures.

## Measured

Median time of the graphics card in ms, town.

| | Medium | Low | Baked |
|---|---|---|---|
| RTX 4070 Laptop, 2560x1440, day | 3.4 | 3.2 | 2.5 |
| the same, night | 5.5 | 5.3 | 2.4 |
| the same, night with a crowd | 6.0 | | 2.9 |
| Intel Iris Xe, 1920x1080, day | 22.2 | 17.7 | 14.2 |
| the same, night | 40.5 | 40.1 | 14.2 |
| the same, night with a crowd | 45.7 | | 15.8 |

- Iris at night, "Lighting" on low: 36.5 with shadows low and those of lamps off (the lowest
  there was), 13.6 to 14.1 with Baked.
- Meadow by day, RTX 4070: Medium 3.3, Baked 2.9.
- Textures: 50 to 63 MB more than Medium in the town; 214 MB more than the lowest setting.
- With two grids: Iris at night, "Lighting" low, 14.6 (13.6 to 14.1 with one). The textures
  of the town became 59 to 69 MB more.
- With the check for roofs: Iris at night, "Lighting" low, 14.7.
- Behind the loading screen: 22 frames in the town, 0.8 to 1.7 s on the RTX 4070 and 1.9 to
  2.2 s on the Iris, of which the first frame alone is 0.4 to 1.3 s. That
  was with a script that waits for everything; as players load, it is 19 to 22 frames and 0.3 to
  0.4 s on the RTX 4070 (Iris: not measured).
- From 17 to 21 o'clock in 40 steps: no lamp is baked. Frames in which the sun's map is
  drawn, 95 % are below 23 ms (others 17) on the RTX 4070 and 30 ms (others 24) on the Iris.
  Not worth drawing it in pieces.
- Chosen in the options while playing: 163 frames, 2.6 s on the RTX 4070 (longest frame
  17 ms) and 5.9 s on the Iris (longest 46 ms, median 36, about what Medium takes there).

## Known gaps

- A lamp on a wall lights the wall in a smaller patch, and its shadows are softer.
- A trace of light still comes through a roof that has something above it: below the turret of
  the market hall.
- Lamps that are stored: no flicker, no shine on wet stone or metal (the
  railing at the harbour is dark), one colour for each
  group, no cones, no light on smoke and rain; people throw no shadow in their light.
- Grass throws no shadow in the sun.
- Not tried: DX12, AMD, other maps than town and meadow.

## Next, if it is kept

1. Shine on metal and wet stone.
2. Editor: preview of level and time of day. "Bake now" is not needed.
3. Fixed times of day are not needed for the lamps any more, only for this: light of the sky and soft corners; bounced light only if it looks too flat.

## Ultra with ray tracing

Read in the sources of wgpu 30.0.2, nothing was run. Possible, but a project of its own.

- wgpu has ray queries for Vulkan and DX12, marked experimental: errors and breaking
  changes are to be expected. DX12 probably needs `dxcompiler.dll`.
- Asked for at the device: `EXPERIMENTAL_RAY_QUERY`, `ExperimentalFeatures::enabled()`
  (unsafe) and limits that are 0 by default. All mesh buffers need `BLAS_INPUT`.
- **People** are moved in the vertex shader. Rays need the moved triangles in a buffer: a
  compute step, and then wgpu builds the tree of each person anew (it cannot update one).
- **Leaves and grass:** rays must read the texture to see holes, and the wind moves them.
  Without that, trees throw solid shadows that stand still.
- The mesh shader has no free bind group and needs a second variant.

A sensible first step: only shadows of the sun and lamps from things that stand still, by
rays, and people as today. It should wait until ray queries in wgpu are no longer
experimental, and it helps nobody whose PC is slow.
