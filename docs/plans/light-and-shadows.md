# Concept: light and shadows

**Status: steps 0 to 3 are built (section 7), the rest is not.** Written 2026-12-29
against `65d9c93`; sections 2 and 3 say how it was then.
How things work today is in [LIGHTS.md](../../crates/engine/LIGHTS.md) and
[SHADOWS.md](../../crates/engine/SHADOWS.md); the step that changes something
changes those files too.

## 1. In short

1. **Light stays live** (since then there is a trial for weak PCs that stores it on the
   graphics card, still not in files: [baked-light.md](baked-light.md)). Nothing is baked to files: the time of day, the weather and a house
   that was moved in the editor count at once.
2. **Shadows of what moves keep up**, first of all that of the player's own character.
3. **Nights get cheaper.** The town at night costs 2.5 times what it costs at noon. Not
   because shadows are drawn too often, but because every pixel asks too many lamps.
4. What stands still and what moves are kept apart in the lamp shadows, **if it is
   still needed after 2 and 3.**

## 2. Today

| Light | How | Weak spot |
|---|---|---|
| Sun and moon | four shadow maps from near to far; the third is drawn every 2nd frame, the fourth every 4th | things further away than about 14 m lag |
| Sky, and one bounce of the sun | worked out live in cells of 0.5 to 1 m | coarse; no bounce of lamps |
| Lamps, all (112 in the town) | a *plain* shadow each: small, only large things that stand still | nobody who walks is in it |
| Lamps, the nearest 32 | a *sharp* shadow each: six maps with everything | at most 8 maps are drawn in a frame, whoever is in them |

**Why shadows at lamps lag.** A map is drawn again when something in it changed, and an
animated character changes in every frame. Those that wait longest come first; neither
the distance nor whose shadow it is counts. With 40 maps waiting, each gets its turn in
every fifth frame: 8 times a second at 40 fps.

## 3. What it costs

Town square, 2560x1440, RTX 4070 Laptop, release 0.3, pretend server, median of 4 to 5
seconds, other programs running. Milliseconds on the graphics card.

| | Total | Scene | Drawing sun maps | Drawing lamp maps |
|---|---|---|---|---|
| Noon | 5.2 | 1.9 | 1.3 | 0.04 |
| Night, 32 sharp lamp shadows | 13.1 | 6.1 | 1.0 | 0.27 |
| Night, 8 | 12.7 | 5.7 | 1.0 | 0.29 |
| Night, none at all (also no plain ones) | 10.4 | 4.1 | 1.0 | 0 |

- **Drawing** the lamp maps is cheap: 0.3 ms. There is room for more of them.
- **Reading** them is not: about 2 ms of the scene. Each lamp in reach of a pixel costs
  nine lookups in a sharp map, four in a plain one, or both while they change places.
- The lamps without any shadow cost another 2 ms.
- The processor needs 4.4 ms to draw at night, and 3.0 without lamp shadows.
- The total is more than its parts add up to. What the rest is has to be found (step 0).

Not measured: how old the shadow of the own character really is, and a real crowd: the
pretend server has few people.

## 4. The parts

### A. The right lamp maps first

- **The own character always.** Maps with it in them are drawn in every frame and do not
  count towards the limit. It is in the maps of the few lamps around it, one or two each.
- **Then by how much one sees of it:** near the camera and in view before far away; who
  has waited long still moves up, so that none is forgotten.
- **A limit that follows the options** in place of 8 for everybody (section 5).

The game has to tell the engine which character is its own: a mark on the draw call,
which the `Caster` in `batch.rs` passes on. The order is in `outdated` in
`local_shadow.rs`.

### B. Fewer lamps for each pixel

- **Weak lamps without a shadow.** Where a lamp adds less than one can see, its shadow is
  not looked up. The limit follows the exposure, and it fades, so that no edge shows.
- **The good filter only near by.** Nine lookups up to some 15 m from the camera, then four,
  then one.
- **The strongest lamps of a cell first.** Of the lamps that overlap at a place the
  strongest few get their sharp shadow, the others the plain one.
- Shorter reach for lanterns where many stand close together: a matter of the map and
  the free part. `LIGHTS.md` already calls it the cheapest improvement.

Light must not begin to shine through walls again: that is what the plain maps are for,
and pictures of the same places before and after have to show it.

### C. Sun and moon

- The **third map in every frame** on High and Medium. On an RTX 3090 all four in every
  frame cost 0.12 ms more than today on High.
- The fourth stays at every 4th frame, but is drawn at once when the own character or
  somebody near is in it.
- Low stays as it is.

### D. What stands still, kept apart

A second set of the sharp maps holds only what stands still. When something moves, that
map is copied and only who moves is drawn on top.

- Drawn when the lamp gets its place, **not saved to disk**. 32 lamps are 192 maps:
  about 0.6 s at 8 maps a frame and 40 fps, behind the loading screen or lamp by lamp.
- Something fixed changed: only the lamps near it are drawn again.
- Costs memory: 50 MB more with maps of 256 texels, 113 MB with 384. Only maps with
  somebody in them need the copy, so a small pool may do.
- Plants in the wind already throw the shadow of calm air at lamps: nothing changes.
- Lamps that move gain nothing.

**This comes last because it saves little on the graphics card**: a part of 0.3 ms. Its
worth is the processor's time, which grows with the number of people: what stands still
need not be gone through for every lamp in every frame. Step 0 shows how much that is.

### E. Later, if wanted

- Lamps that throw a soft light back from walls and ground, as the sun does.
- Shadows of small far away lamps by their size in the picture, not only by distance.

### F. If B is not enough: the light of fixed lamps, stored

Nearly all lamps stand still, and so do the houses around them. What the lamps further
away add up to is worked out once when the map is loaded and kept in a grid of cells,
as the light of the sky is (`Surroundings`). A pixel then looks once instead of asking
every lamp. It can hold a bounce of the lamps too, and characters are lit by it.

- The lamps near by stay live and are not in what is read there: somebody who walks can
  only take away the light of a lamp whose share is known.
- Lanterns and fires apart: lanterns come on together in the evening, fires always burn.
- Lost for the stored ones: their own flicker, sharp edges, shadows of who walks.
- Not saved to disk either.

### Not planned

- **Baked light in files**, also not for several times of day: it takes minutes, has to be done
  again after every change of a map and does not follow the weather.
- **Ray tracing** as the only way: too many PCs are too slow for it. What a level "Ultra"
  would need is in [baked-light.md](baked-light.md).

The old baked files (`assets/lightmaps`, 22 MB) are read by nothing any more, but are in
every release. They go, with `tools/blender/bake` and `LIGHTMAPS.md`.

## 5. Options

| | Low | Medium | High |
|---|---|---|---|
| Lamps with a sharp shadow | 4 | 32 | 32 |
| Lamp maps in a frame, besides the own character | 8 | 16 | 32 |
| Own character at lamps | every frame | every frame | every frame |
| Good filter at lamps | off | near by | further |
| Third sun map | every 2nd frame | every frame | every frame |

First numbers, to be set after measuring. No new switches for the player: they follow
"Shadows" and "Lighting".

## 6. Steps

| Step | Content | Done when | Size |
|---|---|---|---|
| 0 | Measure: age of the oldest map and of those with the own character, maps waiting, time of the processor; a crowd at night in the pretend server | the numbers are in the performance window and in section 3 | S |
| 1 | A: own character first, then by sight, a limit for each level | the own shadow is never older than one frame | S |
| 2 | C: third sun map in every frame | no lag to be seen at 14 to 40 m at 40 fps | S |
| 3 | B: fewer lamps for each pixel | the scene at night costs at most 4 ms (6.1 today) and pictures show no light through walls | M |
| 4 | Remove the old baked light | the release is 22 MB smaller | S |
| 5 | F: the light of fixed lamps, stored | only if the scene at night still costs more than 4 ms after step 3 | L |
| 6 | D: what stands still kept apart | only if step 0 or 1 shows that it is worth it | M |

Each step is measured before and after in the same places: square and hill, noon and
night, with and without a crowd. Steps 1 and 2 fix what is seen today. Step 3 is the one
that gives frames back.

## 7. What came out of steps 0 to 3

Same place and card as in section 3, but with nothing else running, so only these two
columns can be compared. Medians in milliseconds.

| | Before | After |
|---|---|---|
| Night on the square: age of the shadows of the own character | up to 10 frames | 0 |
| Oldest shadow map in view, square / street | 10 / 15 frames | 5 / 10 |
| Scene, square at night | 6.0 | 5.0 |
| Drawing lamp maps, square / with a crowd | 0.27 / 0.36 | 0.96 / 1.36 |
| Total, square / crowd / hill | 9.8 / 10.3 / 7.1 | 9.7 / 10.5 / 7.1 |

- **The goal of 4 ms for the scene is missed.** Without any lookup of lamp shadows it is
  3.3 ms; the rest can only go if fewer lamps are asked, which is what F is for.
- Cutting at 0.008 or 0.012 in place of 0.004 gives 4.7 and 4.6 ms, but the middle of the
  square gets darker to the eye.
- A lamp map costs about 0.03 ms, so many of them are not free as section 3 says. Some
  80 of the 192 change in every frame, because somebody in them moves. That makes D worth
  more than it seemed.
