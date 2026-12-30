# Sun shadows: where the time goes, and what to do next

30 December 2026, against `fdb9090`. **Step 1 is built**; instead of step 2 all lamps can be
stored ("Only the lamps" in [baked-light.md](baked-light.md)). How shadows work today
is in [SHADOWS.md](../../crates/engine/SHADOWS.md), the level "Baked" in
[baked-light.md](baked-light.md).

## Where the time goes

Town square, 2560x1440, RTX 4070 Laptop, shadows Medium, median ms on the graphics card.

| | Day | Night |
|---|---|---|
| All | 3.4 | 5.4 |
| Drawing the sun's or moon's maps | **0.9 (27 %)** | 0.9 (17 %) |
| Drawing the lamps' maps | 0.01 | 0.2 |
| Scene, with reading all shadows and lamps | 1.1 | **3.0 (55 %)** |
| The same with "Baked" (another run) | 1.1 | 0.9 |
| Soft corners (ambient occlusion) | 0.65 | 0.65 |

- By day the sun's maps are the largest thing after the scene. **At night it is the lamps**,
  and most of that is adding up their light, not their shadows: without any lamp shadow the
  scene still takes 2.4.
- On the processor shadows count for more: 680 of about 1,100 draw calls, and 1,170 of
  about 1,680 in each frame in which the fourth map is drawn too.
- Intel Iris Xe, 1920x1080, day: 5.8 of 22.2 are the sun's maps.

**Each map alone**, at night, by not drawing it any more (single runs):

| Map | Reaches | Texel | Costs | Draw calls |
|---|---|---|---|---|
| 1 | 16 m | 1.3 cm | 0.13 | 61 |
| 2 | 34 m | 3 cm | 0.28 | 211 |
| 3 | 74 m | 6 cm | **0.48** | 405 |
| 4 | 160 m | 13 cm | every 4th frame, so not in a median | 490 |

So the two far maps are most of it, and hardly anything in them moves: the sun shadows of
people cost 0.06 (measured earlier, all maps together).

## Step 1, built

For Medium and High. Median ms, town, before -> after:

| | All | Sun's maps |
|---|---|---|
| RTX 4070, 2560x1440, Medium, day | 3.35 -> 3.01 | 0.91 -> 0.54 |
| the same, night | 5.41 -> 5.11 | 0.90 -> 0.55 |
| the same, camera flies, the sun of a 60-minute day | 4.33 -> 3.94 | 0.97 -> 0.63 |
| the same, 20-minute day | 4.37 -> 3.93 | 0.98 -> 0.65 |
| High, day | 3.80 -> 3.32 | 1.33 -> 0.83 |
| Iris Xe, 1920x1080, Medium, day | 20.8 -> 18.4 | 5.7 -> 3.0 |

- With the moving sun one frame in twenty had maps of more than 1.33 ms, now of more than 0.71:
  drawing the map in pieces is not felt.
- Draw calls of the sun 1,116 -> 496 at most. The time of the processor hardly changed
  (about 0 to 0.1 ms less on this PC; up to 0.9 on the Iris, in single runs).
- 90 to 110 MB more textures.
- Pictures from six places look the same but for the edges of shadows. The map reaches 24 m
  beyond the place, or the trees behind the town wall lose their shadows.
- Not for Low: 128 MB more, and on the RTX 4070 nothing to gain. With three live maps on High
  nothing is gained either.

## What others do

- **Keep what stands still, draw who moves on top.** Insomniac did it for the PS3 and moved
  the kept picture along with the camera; about 70 % of what stands still was not drawn
  ([slides](https://advances.realtimerendering.com/s2012/insomniac/CSM-Scrolling.pdf),
  read). Unity's HDRP has it as "mixed cached shadows"
  ([manual](https://docs.unity3d.com/Packages/com.unity.render-pipelines.high-definition@16.0/manual/shadow-update-mode.html),
  search summary), and draws again when the light has turned by a given angle.
- **A moving sun is the known enemy.** Fortnite keeps nothing for the sun, because it moves
  and the trees sway
  ([Epic](https://www.unrealengine.com/en-US/tech-blog/virtual-shadow-maps-in-fortnite-battle-royale-chapter-4),
  search summary; the page refuses to be read by a program).
- **So the sun is moved in steps.** A talk at GDC 2024 fills such a store over about 50
  frames, with a day of 48 minutes
  ([slides](https://media.gdcvault.com/gdc2024/Slides/GDC+slide+presentations/Hall_Rob_OpenWorldRendering.pdf),
  search summary; the file was too large to read).

Our case is easier than theirs: the places are small. One map of the whole town at 4096 has
texels of 6 to 7 cm. That is as sharp as our third map and twice as sharp as the fourth, and
no camera ever has to move it.

## Proposal

### 1. Far sun shadows from the kept map

"Baked" already draws that map (`render/baked.rs`). On Medium and High it takes the place of
the third and fourth map. The first two stay as they are, so near the player nothing changes.

- **Expected**: 0.4 to 0.5 ms less on the RTX 4070, about half of the sun's maps; far fewer
  draw calls, and no dearer frame every fourth time. On the Iris about 3 ms, if the shares
  are the same there. Estimates, not measured.
- **Needed too**: people beyond 34 m in a small map of their own; the change from the second
  map into the kept one.
- **To solve**: a day takes 60 minutes, so every 2.5 s the sun has turned 0.25 degrees and the
  map is due. In one go that is a frame about 6 ms longer. So: draw the next one in pieces
  into a second map, then fade over. 64 MB more, less what maps 3 and 4 no longer take.
- **Lost**: far trees sway, their shadows do not.

### 2. Far lamps from the stored light

The larger gain at night: the scene is 3.0 with live lamps and 0.9 with stored ones. Near
lamps stay live with flicker and moving shadows. Up to 0.7 on the square and 1.7 on the hill
(an earlier estimate). The difficulty is fading a lamp over without counting it twice: the
store holds the sum of all lamps, so it needs near lamps taken out of it.

### Not worth it

- Drawing the first two maps more cleverly: together 0.4, and people are in them.
- Coarser models in the maps: measured before, nothing.
- Ray tracing, virtual shadow maps: large, and no help for slow PCs.
- Giving up the moving sun: step 1 gets nearly the same.
