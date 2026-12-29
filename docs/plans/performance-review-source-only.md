# Performance review from the source code alone

29 December 2026, commit `e410a1b` on `patcher`.

## Summary

The basics are sound: instancing, levels of detail, frustum culling, texture compression, threaded loading and a non-blocking server simulation are all in place. The problems are mostly work that is **repeated, oversized or uncapped**.

1. **Name plates create new letters nearly every frame** while anyone more than 20 m away moves. The text atlas can grow to about 1 GB. This is the most likely cause of hitches in ordinary play.
2. **The sky never stops recalculating.** The sun always moves a little, so "only when it changes" means always, on the main thread.
3. **The cloud shadow map covers 2 km, but fog ends at about 155 m.** It is redrawn in full every frame at every cloud quality.
4. **Shadow filtering is paid twice** for sunlit surfaces from about 10 to 86 m, and once more for every strong lamp nearby at night.
5. **The server's cost grows with the square of the crowd.** 200 players in one place should fit. 1000 will not, in CPU or bandwidth, and one overfull queue disconnects everyone on that gateway.
6. **Large culling systems are not worth building.** Frustum culling already passes nearly the ideal set. Occlusion culling would help only with a low camera in town.

## Where measurements say otherwise

This review saw only the code. [frame-time-review.md](frame-time-review.md) has figures from an RTX 4070 Laptop at 1440p, and they win:

- **Sorting near to far gains 0.04 ms.** Not worth doing, whatever is said about it below.
- **The clouds cost about 0.1 ms in all,** so finding 5 is a small gain on such a card.
- **A depth pass ahead of the scene makes it slower** by 0.4 to 0.5 ms.

## How to read this

- **Method.** Eleven reviewers each read one area. None of them used the project's documentation or git history. I then checked the main claims in the code. Code comments were treated as claims.
- **Nothing was run or profiled.** Every millisecond, percentage and "x times" figure is an estimate. Confirm with the measurement given before investing in a large fix.
- **Beyond source code,** some reviewers read map files and model headers with small scripts to get real object and triangle counts, and checked library sources for egui, quinn and hyper.
- **Checked** means I read the code behind the finding myself. **Reported** means it rests on a reviewer's reading.
- `render/` stands for `crates/engine/src/render/`.
- Defaults assumed: 4x MSAA, shadows Medium (4 cascades of 2048²), lighting Medium (32 shadowed lamps), ambient occlusion High, clouds, water and rain Medium.

## Priorities

| # | Finding | Affects | Severity | Fix size |
|---|---|---|---|---|
| 1 | Name plate font sizes | CPU, memory, hitches | Critical | Small |
| 2 | Movement sent to everyone at full rate | Server, bandwidth | Critical in crowds | Large |
| 3 | One full queue drops a whole gateway | Server stability | High in crowds | Medium |
| 4 | Sky recalculated without end | CPU, GPU spikes | High | Small to medium |
| 5 | Oversized cloud shadow map | GPU | High | Small |
| 6 | Shadow filters stacked | GPU | High | Small |
| 7 | Lamp shadows redraw whole faces | GPU at night | High | Medium |
| 8 | Explosion clouds at full resolution | GPU | High during the blast | Medium |
| 9 | Models load on the main thread at map entry | Freeze | High | Medium |
| 10 | Water passes run for hidden water | GPU in town | High | Medium |
| 11 | No render scale or MSAA choice | GPU at 1440p and 4K | High | Medium |
| 12 | Damage numbers uncapped | CPU in crowd fights | High in crowds | Small |
| 13 | Overload discards player input | Server | High under load | Small |

## Client: CPU and hitches

### 1. Name plates use a different font size for every distance (critical, checked)

`client/src/view/nameplates.rs:149`

The size shrinks smoothly from 20 m to 50 m at the default view distance. egui caches letters by the exact bits of the font size, so each new distance lays out the text again, draws every letter again and takes new atlas space. The atlas is up to 16384 pixels wide, doubles in height, and is cleared only at 80% full. At its largest it is 16384², about 1 GB, on both CPU and GPU. Plates hidden behind walls pay for layout as well, because the plate is measured before the hidden ones are removed.

- **Estimate:** 20 moving plates at 144 fps reach the first large doublings after 15 to 30 seconds of walking. Each doubling uploads the whole atlas again.
- **Fix:** lay text out at one or two fixed sizes and scale the finished shape, or round to 3 or 4 sizes. Skip hidden plates before measuring.
- **Trade-off:** slightly softer text or small visible size steps.
- **Confirm:** log egui's `font_atlas_fill_ratio()` while walking through town. With view distance "Near" the size is constant and the growth should stop.

### 9. Entering a map loads characters on the main thread (high, checked)

`client/src/client.rs:984-1000`, `client/src/view/actors.rs:151`

Scenery loads on another thread, but the collision world, the player, monsters, NPCs, townsfolk and first-use sounds do not. The sounds alone are 62 MB of WAV and stay in memory as roughly 186 MB (reported).

- **Estimate:** 0.2 to 0.8 s of frozen loading screen in town, more with a cold import cache.
- **Fix:** move this into the existing scenery loading job, and stream the long sound loops.
- **Quick part:** `crates/engine/src/audio.rs:68` copies every sound before checking whether anything needs changing. Move the early return above the copy.
- **Confirm:** the existing "entered the map" log line.

### 12. Damage numbers have no cap (high in crowds, checked)

`client/src/view/nameplates.rs:416`

Every hit in view creates a number, including other people's fights. A number without a free place tests 450 positions against every plate and every earlier number, and repeats that each frame.

- **Estimate:** 5 to 10 ms per frame with about 100 crowded numbers.
- **Fix:** cap other players' numbers at the nearest 20 to 30, choose a place once at creation, and stop at the first free one.

### Smaller client findings

| Finding | Where | Fix | Status |
|---|---|---|---|
| Chat lays out up to 200 lines each frame for about 8 visible | `client/src/ui/chat.rs:131` | Cache heights, lay out only the visible range | Checked |
| Each name is drawn five times to outline it | `nameplates.rs:655` | Cache one laid-out text per entity, use one shadow | Checked |
| Every character is fully posed before any visibility test | `crates/engine/src/animation.rs:308` | Always advance time; pose far or unseen characters less often | Checked |
| Static scenery is copied and tested again every frame, for each cascade and lamp | `crates/scenery/src/things/mod.rs:374`, `render/batch.rs:211, 257` | Compute world spheres once; later keep static instances on the GPU | Checked |
| Interface files are checked on disk every 0.4 s | `crates/interface/src/file.rs` | Only with `--watch` | Reported |
| A weapon seen for the first time loads during play | `actors.rs` `need` | Load on a worker | Reported |
| Particles are evaluated before culling, then sorted on one thread | `crates/engine/src/particles.rs:753` | Cull whole groups first, reuse buffers | Checked |
| Boats are simulated at 120 Hz wherever the player is | `crates/engine/src/water/floating.rs` | Stop when far; share one solve for height and normal | Reported |

Posing is cheap today (an estimated 0.1 to 0.2 ms) and matters only for crowds. Unreal's [Animation Budget Allocator](https://dev.epicgames.com/documentation/en-us/unreal-engine/animation-budget-allocator-in-unreal-engine) shows the usual solution. Weapon trails and shadow casters need exemptions.

## Client: GPU

### 4. The sky is recalculated without end (high, checked)

`render/sky.rs:525`

`advance` stops only when the inputs are exactly equal. The world clock moves the sun every frame, so a new calculation starts as soon as one finishes. This costs CPU every frame. Every 12th frame it also refilters the whole reflection cube with 512 samples per pixel. The rate follows the frame rate, so faster machines do more of it. No GPU timer covers the cube.

- **Estimate:** 0.4 to 0.6 ms of CPU per frame, plus a GPU spike of 2 to 3 ms on weak cards, 5 to 12 times a second.
- **Fix:** start again only after the sun has moved about 0.05 to 0.1 degrees, and calculate on a worker thread. Then spread the cube over several frames, or use [filtered importance sampling](https://developer.nvidia.com/gpugems/GPUGems3/gpugems3_ch20.html) with about 40 samples.
- **Trade-off:** larger light steps at dusk; use a finer threshold there.
- **Confirm:** compare a fixed noon with world time.

### 5. The cloud shadow map is far too large (high, checked)

`render/clouds.rs:31-32`, `render/clouds.wgsl:341`

It is 512² pixels over 2000 m with 10 steps each: 2.6 million cloud evaluations per frame at every quality. Fog hides everything beyond about 155 m by default and 218 m at the farthest setting.

- **Fix:** 160² pixels over 640 m keep the same 4 m detail for about a tenth of the work. Refreshing a quarter per frame would save more.
- **Trade-off:** keep the large map when fog is off or the camera is very far out.
- **Also:** clouds are marched before scene depth exists, so they are calculated behind houses and trees too (`render/mesh_pass.rs`, `record_sky`). Moving them after the depth pass allows a mask. The clouds already use the temporal reuse described for [Nubis](https://advances.realtimerendering.com/s2017/Nubis%20-%20Authoring%20Realtime%20Volumetric%20Cloudscapes%20with%20the%20Decima%20Engine%20-%20Final%20.pdf), whose authors also gained from skipping hidden pixels.

### 6. Shadow filters stack up (high, checked)

`render/shadow.rs:33-35`, `render/shadow.wgsl:67`, `render/lights.wgsl:257`

- **Sun:** cascades start blending at 40% of their range, so the blend zones join up from about 10 m to 86 m. Pixels there take 18 samples instead of 9, and 27 where two zones overlap.
- **Lamps:** within 20 m, every lamp above a low threshold gets the 9-sample filter. On the town square that could reach about 100 samples per pixel.
- **Fix:** use the existing 2-sample filter for the farther cascade. Give the good filter only to the 2 to 4 strongest lamps.
- **Trade-off:** the wide blend hides a line on roofs. This keeps the blend and makes only its second half cheaper.
- **Confirm:** scene pass time with `OWN` at 0.8, and at night with `NEAR_BY` at 0.

### 7. One walker redraws a lamp's whole shadow face (high at night, checked)

`render/local_shadow.rs:440`

A face counts as changed when any animated character in it moves. The whole face is then cleared and redrawn with full-detail models, houses included. Up to 24 faces near the player are outside the update limit of 12.

- **Estimate:** 25 to 36 passes and 0.2 to 0.5 million triangles per frame on the town square.
- **Fix, in order:** do not refresh faces out of view that only have animated changes; cache static depth per face and draw only characters on top; choose detail by distance to the lamp. Splitting static and moving casters is established practice, for example in [Insomniac's shadow scrolling](https://advances.realtimerendering.com/s2012/insomniac/Acton-CSM_Scrolling(Siggraph2012).pdf).
- **Also:** animated bounds are 2.2 times the resting size (`render/batch.rs:15`), which touches an estimated 40% more faces than needed.
- **Also:** faint window lights are full 12 m shadowed lanterns. Smaller radii without shadows would help here and in finding 6 (reported).

### 8. Explosion clouds are marched at full resolution (high during the blast, checked)

`render/plumes.wgsl:48`, `render/plume_pass.rs`

Each cloud draws a triangle over the whole screen into the 4x MSAA target, with up to 72 steps and 4 light steps at each occupied one. Clouds behind the camera are not skipped and still use one of the 8 slots. The first cloud also builds its noise textures within that frame, so it can stall.

- **Estimate:** 5 to 15 ms for one atomic blast, plus 3 to 6 ms for its large dust sprites.
- **Fix, in order:** cull against the view before the slot limit; build or share the noise at load; draw only the projected box; render clouds and large smoke at half resolution with a [depth-aware upsample](https://developer.nvidia.com/gpugems/GPUGems3/gpugems3_ch23.html).
- **Trade-off:** softer edges against geometry. Keep small sparks at full resolution.

### 10. Hidden water still costs full-screen passes (high in town, checked)

`render/water.rs:261, 333`

Water is tested against the view only. If any piece is in view, even behind a house, the scene is copied at full size and the MSAA targets are loaded again.

- **Estimate:** 0.4 to 1.0 ms at 1440p with no visible water.
- **Fix:** an occlusion query on the water with last frame's result, held visible for a few frames. For streams, limit the copy to their screen area.

### 11. Resolution and MSAA cannot be lowered (high at 1440p and 4K, checked)

`render/targets.rs:12`

Colour and depth take 48 bytes per pixel: about 177 MB at 1440p and 398 MB at 4K. No setting reduces that.

- **Fix:** add a render scale with the interface at native size, and an MSAA choice of 1x, 2x or 4x.
- **Trade-off:** 1x needs another anti-aliasing method.

### Other GPU findings

| Finding | Where | Fix | Status |
|---|---|---|---|
| Opaque objects are not sorted, so hidden pixels run the full shader | `render/batch.rs:211` | Sort instances and calls near to far | Checked |
| The depth pass serves only ambient occlusion; the scene clears its own depth and draws everything again | `render/mesh_pass.rs:867, 897` | Sort first; reuse depth only if overdraw stays high | Checked |
| Ambient occlusion blur reads 37 texels per full-resolution pixel | `render/occlusion.wgsl:157` | Blur at half resolution, then upsample by depth | Checked |
| Vertices are 84 bytes; shadow and depth passes need 12 to 20 | `crates/engine/src/mesh_data.rs:12` | Separate position stream; pack the rest to about 32 to 36 bytes | Checked |
| The seabed runs the whole beach wetness loop, then multiplies by zero | `render/water_model.wgsl:283` | Return early at depth 0.8 or more; identical picture | Checked |
| Grass lights every vertex, including plants of size zero and those off screen | `render/grass.wgsl:103` | Skip lighting for them | Reported |
| Rain draws 2 to 3 full-screen layers at 4x MSAA | `render/rain.wgsl:289` | Combine layers in one half-resolution pass | Reported |
| The last cascade causes a spike every 4th frame | `render/shadow.rs:42` | Allow more rotation before redrawing | Checked |
| Off-screen effects are built, and a distorting one copies the whole screen | `render/effect_pass.rs:462` | Test against the view first | Checked |
| A minimized game still renders whole frames | `crates/engine/src/app.rs:415` | Skip rendering unless a capture waits | Checked |
| First frame on a map stacks sky and light volume calculations | `render/surroundings.rs` | Spread over loading frames | Reported |

Notes on the table:
- **Last cascade:** its cached map survives about 1.4 degrees of rotation. Slow turning shortens the interval, and it is redrawn every frame only above roughly 85 degrees per second at 60 fps. A reviewer had put that at 20, which I corrected.
- **Split positions:** Android's [vertex guidance](https://developer.android.com/games/optimize/vertex-data-management) covers splitting and packing. It is written for mobile GPUs, so measure the desktop gain.

## Culling

### Frustum culling: good, leave the core alone

A replay of the engine's tests over 200 random cameras in town found 547 objects passing the sphere test and 542 passing an exact box test. A hierarchy, SIMD or GPU culling would gain almost nothing at about 2,200 objects. Worth fixing:

- **Effects and explosion clouds are not culled at all** (finding 8 and the table above).
- **World spheres are recomputed** for the camera, each cascade and each lamp. Compute them once per frame.
- **Correctness:** the sphere is too small for sheared objects (`render/batch.rs:348`). By the reviewer's count, 345 of 2,165 town objects reach outside it by up to 12%, so sloped walls could pop at the screen edge.

### Occlusion culling: only a small version, only for town

There is none today. The reviewer estimated what the houses hide:

| Camera | Hidden objects | Hidden object triangles | Hidden grass |
|---|---|---|---|
| Default (10 m, looking down) | 28% | 9% | 8% |
| Low (8 m) | 60% | 40% | 22% |
| Level (4 m) | 61% | 42% | 23% |

- **Do first:** sort near to far.
- **Then, if low town views are limited by the GPU:** test objects on the CPU against about 16 nearby hand-made house boxes. No delay and no popping.
- **Do not build** depth-pyramid culling with indirect draws, visibility sets or portals for these maps. The meadow has almost nothing to hide behind.
- **Never apply it to shadow casters.** A hidden house can cast a visible shadow.

## Server and network

### 2. Everyone receives everyone, 20 times a second (critical in crowds, checked)

`services/core/src/sim/view.rs:58`

Each tick, each player gets a separately built and encoded update with every moving entity within 80 m, at full precision. One thread runs all maps of a core process.

| Players moving in one place | Per client | Core to gateway | Simulation per tick (budget 50 ms) |
|---|---|---|---|
| 200 | about 75 KB/s | about 14 MB/s | 3 to 5 ms |
| 1000 | about 370 KB/s | about 360 MB/s | 80 to 120 ms |

- **Fix, in order:** send positions as small integers relative to an origin (about half the bytes); send distant entities less often; give each client a byte budget with a priority; encode each entity once per tick; then build views in parallel.
- **Background:** Glenn Fiedler on [snapshot compression](https://www.gafferongames.com/post/snapshot_compression/) and [priority accumulators](https://new.gafferongames.com/post/state_synchronization/).
- **Trade-off:** a protocol change. The client's fixed 100 ms delay and the five closing repeats must be adapted for lower rates.

### 3. One full queue disconnects a whole gateway (high in crowds, checked)

`services/core/src/sim/outbox.rs:20`, `services/social/edge-link/src/lib.rs:34`

- **Game link:** all players of a gateway share a queue of 262,144 messages. One failed send marks the link broken. 512 players appearing in one place in the same tick are enough to fill it, for example after a restart.
- **Chat link:** the queue holds 16,384 messages, and a global message becomes one per listener. With 1000 online, 17 unsent global messages close it.
- **Fix:** send one combined message per player per tick, limit new appearances per tick, and drop or resync one player instead of the link. For chat, send one message with a list of recipients.

### 13. Overload throws away input (high under load, checked)

`services/core/src/sim/input.rs:91`

The movement allowance grows by one per tick, not per 50 ms. When ticks take 60 ms, clients send more than is allowed, and after a few seconds about 17% of movement is lost.

- **Fix:** refill by elapsed time, still capped at 8, and lower the send rate when ticks run long.

### Other server findings

| Finding | Where | Fix | Status |
|---|---|---|---|
| Quest hints recalculated for the whole crowd in the same tick | `sim/hints.rs:152` | Look only at people who can talk; spread over ticks | Checked |
| A slow client gets old positions: 128 KB of waiting movement, sent before reliable data | `services/gateway/src/quic.rs:41` | Skip an update while the last one waits; buffer of 16 to 32 KB | Checked |
| A backed-up link keeps old movement and drops new | `sim/outbox.rs:24` | Keep only the newest per player | Checked |
| Events are copied and encoded once per viewer | `sim/view.rs`, `sim/outbox.rs` | Encode once and share | Checked |
| The gateway encodes each entity only to learn its size | `services/gateway/src/split.rs:35` | Calculate the size | Checked |
| A map change reloads full social state for every online friend and guild member | `services/social/src/announcer.rs` | Send a small presence change | Reported |
| Every character is saved every 15 s, changed or not | `services/core/src/store.rs` | Skip unchanged ones; batch the rest | Reported |

## Memory

| Finding | Where | Estimated saving | Status |
|---|---|---|---|
| The start map's scenery stays loaded all session | `client/src/client.rs:904` | 150 to 250 MB outside town | Checked |
| Sound loops fully decoded | `client/src/sound.rs` | Most of 186 MB | Reported |
| Roof shapes keep full vertices, though the rain map needs only positions | `crates/scenery/src/rain_cover.rs:20` | About 50 MB | Checked |
| Vertex size | `crates/engine/src/mesh_data.rs:12` | About 40 MB in town | Checked |

## Suggested order

1. **Measure first.** Add GPU timers for the sky cube, cloud shadows, rain and the two ambient occlusion passes, which are hidden or share a label today. Add CPU timers for scenery submission, culling and name plates, and per-phase timers on the server.
2. **Small, safe changes:** name plate sizes (1), sky threshold (4), cloud shadow size (5), cheaper second shadow filter (6), seabed early return, sound copy, minimized rendering, and the size calculation in the gateway.
3. **Local fixes:** effect culling and noise at load (8), damage number cap (12), near-to-far sorting, visible chat lines only, input refill (13), quest hints, roof shapes.
4. **Medium work:** loading off the main thread (9), lamp shadow caching (7), half-resolution smoke (8), render scale and MSAA choice (11), water visibility (10).
5. **Only with a goal behind it:** the movement protocol (2) and link batching (3), if more than about 300 players should meet in one place. Persistent static instances and packed vertices, if maps grow.

## Already done well

- **Rendering:** automatic instancing, levels of detail with about one pixel of error, near-to-far grass, ground and sky drawn last, cascades fitted to the pixel grid, clustered lights, cached lamp shadows.
- **Assets:** BC texture compression with mips, deduplicated and reordered meshes, scenery built on threads. All imported textures are about 166 MB, so texture streaming is not needed.
- **Client:** networking on its own thread, capped fixed updates and prediction replay, throttled name plate visibility rays.
- **Server:** the simulation never waits for the database or network, collision uses a tree, password hashing runs off the async threads, movement uses datagrams and events a reliable stream.

## Limits of this review

- Estimates assume a mid-range desktop GPU, mostly at 1440p. The real order may differ, and one profile could move an item up or down the list.
- Crowd figures assume everyone is moving and in view, which is the worst case.
- `docs/plans/frame-time-review.md` already exists. In keeping with the brief it was not opened, so the two may overlap or disagree.
- Compiler settings (thin LTO, one codegen unit) may give a few percent of CPU time. That was not tested.
