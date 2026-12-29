# Review: what the game client spends time and memory on

2026-12-29. Nothing here is built yet. Measured on an RTX 4070 Laptop at
2560x1440 with everything High, hidden window, pretend server, in a copy of the
game with timers and switches. Times are medians in ms. Runs a few minutes apart
differ by up to about 0.3 on the graphics card and up to 1 on the processor.

**Not covered:** the servers, the network under load, other graphics cards,
fullscreen with a monitor, and what 4x antialiasing costs (it cannot be switched).

## Result

| Place | Graphics card | Processor |
|---|---|---|
| Town, noon | 5.9 | 4 to 5 |
| Town, night | 9.6 | 5 |
| **Town, noon, heavy rain** | **10.3** | not taken apart |
| Town, night, 40 players around | 11.4 | 6 |
| Harbour, water and clouds Medium / High | 5.0 / 6.5 | - |
| Meadow, noon | 4.1 | 3 |
| Meadow, 60 monsters around | 4.5 | 3.5 |

The graphics card decides the frame rate everywhere measured. The processor
decides how *even* it is. In order of worth:

1. **Raised cobblestones**: 3.0 at night and in rain, 1.3 at noon; also the worst
   hitches while walking.
2. **Hitches**: several causes, all small jobs (see Stutters).
3. **Shadows of things that stand still**: up to 2.0.
4. **Lamps far away**: up to 1.7.
5. **Water at the coast**: 2.1 on High, 1.2 on Medium.
6. **Processor work repeated each frame**: about 1.5 of 4 to 5.
7. **Memory**: 1.6 GB of RAM and 1.0 GB on the card; about 0.3 GB are shadow maps.

## Built since, and what it gave

29 December 2026, same computer, 2560x1440, preset as the client starts (so not the
"everything High" of the tables below). Medians in ms on the graphics card, old and new
one after the other, mostly a single run each. The harbour's new figure is from after the
last change (water that is seen is asked about less often), the others from before it.

| Place | Before | After | Mostly because of |
|---|---|---|---|
| Square, day | 3.78 | 3.36 | water hidden behind houses is left out |
| Square, night | 6.02 | 5.46 | the same; lamp maps 0.26 to 0.19 |
| Square, night, crowd | 6.71 | 5.98 | the same; lamp maps 0.53 to 0.28 |
| Harbour | 3.62 | 3.56 | |
| Atomic blast, 6 s of it | 10.86 | 7.35 | clouds of smoke at half the size: 6.1 to 2.3 |
| Entering the town, longest stop | 495 | 2.4 | a thread makes models and sounds |
| Through a portal | 56 | 5.6 | the same |

New options at the square at night: 2x smoothing saves 0.2, none 0.5; 75 % resolution
saves 1.4, 50 % saves 2.6. The processor needs as long as before.

### Where the processor's time goes

The main thread at the square at night with a crowd, 12,057 samples in 12 s.
[Flame graph](pictures/town-night-processor.svg) (open it in a browser).

| Part | Share |
|---|---|
| wgpu turns the recorded passes into commands (`CommandEncoder::finish`) | 30 % |
| Recording the scene: lists, culling, lights, buffers | 35 % |
| Game and interface | 21 % |
| of that: boats that bob on the waves, also with no water in view | 6.5 % |
| Handing the commands over (`Queue::submit`) | 5 % |

So: fewer draw calls and passes for shadows first; the boats are a small job.

### Boats, and what keeping shadows would give

30 December 2026. **Boats: built.** A thread works out how they move a little ahead, and
nobody does while they are behind the camera and more than 30 m away
(`crates/scenery/src/adrift.rs`). The game's part of the processor time at the square at
night went from 0.91 to 0.74 ms (single runs).

**Shadows: the ceiling, measured.** With everything that stands still kept, for a camera
that stands still, and without the shadows of who moves. So what can be built gives less.

| Square | Graphics card | Draw calls for shadows | Drawing on the processor |
|---|---|---|---|
| Day | 3.4 to 2.8 | 1118 to 0 | 28 % less |
| Night | 5.4 to 4.4 | 732 to 13 | 40 % less |
| Night, crowd | 6.0 to 4.7 | 1092 to 13 | 29 % less |

- Nearly all of it are the maps of the **sun and moon**: about 0.9 on the card in each
  case. Those of lamps are 0.1 to 0.2 (their static part is kept already).
- Shadows on Low have 303 instead of 677 calls at night, but save only 0.14 on the card.
- The processor's share is from three runs in a row, the middle one with kept shadows. The
  computer was two to three times slower then than in other runs, so only the share counts.

**Baking to files** cannot give more than keeping at run time does: the same maps are not
drawn. But sun and moon move, so it would need many sets, minutes after each change of a
map, and it lacks who moves. What fits: keep a map of what stands still for each cascade,
draw people and swaying plants on top, move the sun in small steps. Difficult: the camera
moves the maps, so new borders have to be filled in.

**Clouds**: 0.57 where the sky is in view, 0.08 on the square.

| Part | ms |
|---|---|
| Walking through the clouds | 0.31 |
| Light from the sun at each step of it: the most that stored light can save | 0.13 |
| Joining with the last pictures | 0.12 to 0.13 |
| Shadows of the clouds on the ground | 0.01 |

Their shapes are made once at the start already. A new quarter in every second frame above
120 frames a second would save about 0.2 on average (an estimate).

## Graphics card

| Part | Town noon | Town night | Rain, noon | Meadow |
|---|---|---|---|---|
| Scene | 1.9 | 5.0 | 5.3 | 2.0 |
| Sun or moon shadow maps | 1.9 | 1.5 | 1.9 | 0.65 |
| Lamp shadow maps | 0 | 1.0 | 1.0 | 0 |
| Ambient occlusion and depth | 0.9 | 0.9 | 0.9 | 0.75 |
| Water | 0.5 | 0.5 | 0.5 | 0 |
| Clouds | 0.1 | 0.1 | 0.1 | 0.1 |
| Bloom and finish | 0.5 | 0.5 | 0.5 | 0.6 |
| Interface | 0.03 | 0.03 | - | 0.03 |

**Heavy rain at noon costs as much as night**, because lamps are lit under dark
clouds. The sun maps are drawn as well, although the sun gives no light then:
skipping them saves 1.9 in heavy rain and thunderstorms (small job). With flat
stones the rain frame is 6.7.

**Presets**, town: High 6.0 / Medium 3.7 / Low 2.2 at noon, 9.6 / 5.5 / 3.6 at
night. So the settings do work for weaker computers.

**Water** at the harbour is a full-size pass with its own copy of the picture. The
town square pays 0.5 for it although houses hide most of the water: skip the copy
when nothing of the water is seen.

**Clouds** High cost 0.9 with much sky, Medium 0.4. They are also calculated
behind houses.

**Grass** costs 0.7 on the meadow, nearly nothing in town. View distance,
texture size, fog and particles make no difference worth a change. One large
atomic explosion adds 0.5 to 0.8 on the processor; its cost on the card was not
measured.

### The stones

The tiles have a point every 5 cm up to 16 m from the camera: 307,000 of the
573,000 triangles in view. Triangles that small are shaded more than once per
pixel, and at night each time with all lamps. They are also drawn into every
lamp map, which the sun maps already avoid beyond the first.

| Stones | Noon | Night |
|---|---|---|
| now | 5.9 | 9.7 |
| 10 cm | 5.4 | 7.8 |
| 5 cm, up to 9 m | 4.7 | 6.9 |
| **10 cm, up to 9 m** | **4.6** | **6.7** |
| flat | 4.4 | 6.2 |

![stones](pictures/cobblestones.jpg)

**Built** (29 December 2026): 10 cm, 6 to 9 m, and a thread makes the tiles, so no
frame waits for one; the corners of a tile are also worked out once instead of up to
four times. At the usual zoom it looks nearly the same. With a low, near camera the
stones between 6 and 12 m are flatter than before. A range of 8 to 12 m costs 0.4
more at noon and 0.8 at night, 10 to 16 m 0.9 and 1.2. Compared in pictures along a
path, not watched in motion. [Before, now, and 8 to 12 m](pictures/cobblestones-built.jpg).

### Draw calls

| | Noon | Night |
|---|---|---|
| Scene | 269 | 271 |
| Depth pass | 138 | 140 |
| Grass | 36 | 36 |
| Sun maps | 859 | 725 to 1,186 |
| Lamp maps | 54 | about 1,050 |

So the scene is fine; shadows make most of the calls. They cost processor time:
3 to 4 at night, about half of it in recording and closing the commands. The
graphics card is slower, so fewer calls give no more frames today, but will once
the card's part shrinks.

### Culling

- **Frustum culling exists** and drops about 2,700 things a frame.
- **Occlusion culling does not exist and is not worth it now.** What hides behind
  houses is mostly rejected before shading: sorting front to back gave 0.04,
  a depth pass ahead of the scene made it 0.4 to 0.5 *slower*. The ceiling for
  the hidden triangles themselves was not measured.

### Static things on the GPU

Meshes and textures already stay on the card. What is sent again each frame is
the list of positions, 0.3 on the processor. Choosing, sorting and recording them again costs more (see
Processor). The largest gain with static things is not redrawing their *shadows*.

### Smaller things

| Change | Gain |
|---|---|
| Ambient occlusion Low | 0.15 |
| Water Low | 0.1 |
| Simple sun filter, or one sun map per pixel | 0.2 at noon |
| No grass | 0.05 |
| Coarser models in the sun maps | nothing |
| Sun shadows Medium | 0.7 at noon |
| Scene drawn at 77 % per side | 1.3 at noon, 2.1 at night; softer picture |

## Processor

Town at noon, about 4.5 in all, everything on one thread:

| Part | ms |
|---|---|
| Closing and handing over the commands (grows with draw calls) | 1.2 to 1.7 |
| Interface: building 0.3 to 0.4, turning into triangles 0.2 | 0.6 |
| Sun shadow lists | 0.3 |
| **Waves at the piers and boats, although nobody is near** | 0.3 |
| Recording the passes | 0.4 |
| Uploading positions and settings | 0.25 |
| Ground, stones, sea | 0.2, 0.6 while walking |
| Particles | 0.15 |
| Placing trees and things | 0.15 |
| Choosing what is visible | 0.1 |
| Characters, nameplates | under 0.1 |
| At night: lists for lamps | 0.9 more |

- **40 players** add 0.45 for name plates: each casts rays at every obstacle of
  the map, in every frame. Every 100 ms would do.
- **Animation is cheap**: 60 monsters 0.35 with everything about their bodies,
  40 players 0.1. All are animated even when unseen; not urgent.
- About 2,400 to 3,000 memory allocations and 2.7 MB per frame, 4,500 with 40
  players. They cost little by themselves here; lists that are kept between
  frames would remove most.
- From reading the code: the static scenery is filtered and handed over again
  each frame, forests three times, plants five times; quest goals for the
  minimap are worked out anew each frame.

Splitting the drawing over threads would save about 1, but gives no frames
while the graphics card is slower. Worth it only after the points above.

## Stutters

Even frames matter more than the average. What broke the rhythm:

| Cause | Lost in one frame | When | Fix |
|---|---|---|---|
| **Looking for changed effect files** | 4 to 6, up to 10 | every 0.4 s, everywhere | not in the released game; for development on a thread |
| **Making a tile of raised stones** | up to 15 | walking in town | coarser tiles, on a thread |
| Entering a map | 285 and 175 | behind the loading screen | on a thread; hardly seen |
| First frames in the town | 88 and 29 | after the loading screen | draw a few before showing it |

The effect files are looked up on disk only when the game runs from the project
folder. The released game has them in one archive, where this should cost almost
nothing; that was not measured. So this one hits *you*, not your friends.

From reading the code, not seen while measuring: the first sight of another
player's weapon, and the first time an effect's sound is heard, load a file in
the middle of a frame.

## Memory and start

| | |
|---|---|
| RAM in town | 1.6 GB |
| On the graphics card | 1.05 GB, of it textures 0.77 to 0.86, meshes 0.19 |
| Shadow maps (calculated) | about 0.3 GB |
| Start until the first script step | 3.8 to 4.5 s |

The start map of the login screen seems to stay in memory while one plays on another
map. Nothing here is urgent for a card with 8 GB.

## Do we need realistic shadows?

People with a blob, houses keeping their real shadow (B, C); a two-tone light
(D); soft bluish shadows (E); no sun shadows at all (F). The crowd as in the
pictures:

| | 16:00 | 22:00 |
|---|---|---|
| A now | 6.1 | 9.8 |
| B round blob | 6.6 | 9.3 |
| C long blob | 6.6 | 9.2 |
| D two tones | 6.1 | 9.7 |
| E painted | 6.1 | 9.7 |
| F no sun shadows | 5.0 | 7.6 |

B, C and F contain a clumsy blob loop of about 0.8 that could be made much
cheaper; without it B and C would still save little by day. People are not what
costs: their sun shadows take 0.06, everything standing still takes the rest.
In B, C and F the sharp lamp maps are off as well.

![16:00](pictures/shadow-styles-16.jpg)
![22:00](pictures/shadow-styles-22.jpg)

**D and E are matters of taste, not speed.** E suits our look and could be
combined with everything below. F loses the shadows of houses, which hold the
picture together. As a setting for weak computers, B is sensible.

## Fixed times of day

![times](pictures/fixed-daytimes.jpg)

With four fixed suns the shadows of houses could be kept instead of redrawn: up
to 1.9 at noon, less the extra lookup for people, who then need a map of their
own. During a blend two sets are needed, so it costs more just then, and shadows
fade over instead of wandering.

Most of that is possible with a moving sun too: a day takes 60 minutes, the sun
turns 0.1 degrees a second. Move it for the *shadows* in small steps, redraw one
map at a time, fade between the steps. This is reasoning, not measured. It also
has to cope with a moving camera, which is the hard part for both.
**So do not give up the moving sun for speed**, only if four composed moods are
wanted for their looks.

## Baking, and what other engines do

- **Unity** splits: static things get stored shadows (Shadowmask), moving ones
  real-time shadow maps. At most four such lamps may overlap at a place; more
  fall back to fully baked. For times of day it blends stored sets of light
  probes (Lighting Scenarios); that changes only the indirect light.
- **Unreal** keeps shadow maps of static things and redraws only what moves; its
  virtual shadow maps are cached in pages.
- **Large games with a time of day** store several times and blend: the talk on
  Assassin's Creed Shadows names 11 of them, and about four days of baking for
  an older 4 km² world. Final Fantasy XV used stored light only for lamps that
  do not depend on the time.

(Read from search summaries of the pages below, not from the full pages.)

For us: 47 lamps in view overlap more than four at a time on the square, so a
Shadowmask does not fit. Our ambient light is already live and costs 0.2. What
fits is what Unreal does with static shadows: **keep, do not bake**. No waiting,
nothing stale after a map edit. Stored light of far lamps, worked out while a
map loads, stays the option for step 4.

Sources: [Unity Shadowmask](https://docs.unity3d.com/2021.3/Documentation/Manual/LightMode-Mixed-Shadowmask.html),
[Unity Lighting Scenarios](https://docs.unity3d.com/Manual/urp/probevolumes-bakedifferentlightingsetups.html),
[Unreal movable lights](https://dev.epicgames.com/documentation/en-us/unreal-engine/movable-light-mobility-in-unreal-engine),
[Unreal virtual shadow maps](https://dev.epicgames.com/documentation/en-us/unreal-engine/virtual-shadow-maps-in-unreal-engine),
[Assassin's Creed Shadows](https://www.realtimerendering.com/advances/s2025/content/Advances%202025%20-%20Raytracing%20the%20world%20of%20Assassin's%20Creed%20Shadows.pdf),
[Final Fantasy XV](https://history.siggraph.org/wp-content/uploads/2022/09/2016-Talks-Elcott_Rendering-Techniques-of-Final-Fantasy-XV.pdf)

## Recommended order

| Step | Gain | Effort | Risk |
|---|---|---|---|
| **1. Stones** 10 cm, up to 9 m, not in lamp maps | 1.3 noon, 3.0 night and rain (measured without the lamp part); hitches of 15 | small | stones rising while walking |
| **2. Small ones together**: effect files on a thread, no sun maps without sun, no waves far from the coast, name plate rays every 100 ms, no water copy when unseen, warm up before the loading screen goes | even frames; 1.9 in heavy rain; about 0.3 processor, 0.4 more with 40 players | small each | low |
| **3. Lamp maps**: keep the static part, draw only people | up to 0.3 after step 1, more in crowds; 0.5 processor | medium | memory |
| **4. Sun maps**: keep static things, step the sun | up to 1.6 noon, 1.3 night | large | shimmering, moving camera |
| **5. Far lamps** as stored light | up to 0.7 square, 1.7 hill | large | far lamps lose moving shadows |
| **6. Static scenery kept in ready lists** | about 1 processor | large | only useful once the card is faster |
| Optional: scene at 77 % as a setting | about a fifth | medium | softer picture |
| Optional: a profiler as a build option (`puffin` or `tracy`) | finds the next one faster | small | none |

**Built of step 2** (29 December 2026): a thread looks for changed effect files; no
sun maps without sunlight (heavy rain at noon 7.6 to 7.9 before, 5.2 to 5.6 after);
foam is only worked out at posts and boats in view; whether a name is hidden is
looked at every 100 ms. With 25 townsfolk around the player the game's part of the
processor time went from 3.1 to 3.7 down to 2.4 (both with other load on the PC).
Not measured: the longest frames. **Left of it**: the water copy when unseen, and
warming up before the loading screen goes.

Steps 1, 3, 4 and 5 at their ceiling, with flat stones, measured together: 2.8 at
noon and 4.2 at night. That is a floor, not a forecast.
