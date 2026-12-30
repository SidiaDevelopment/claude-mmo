# Sun shadows and plants in the wind

To see both: `cargo run -p engine --example demo -- --street --shadows medium`
(`--help` lists the options; `--show-cascades` colours the shadow maps).

## Shadow quality

```rust
ctx.set_shadow_quality(ShadowQuality::MEDIUM); // when the options change
```

With nothing set it is `SINGLE`: exactly the picture and the cost from before
there were cascades. `ctx.set_shadows(false)` still switches all shadows off. No maps are drawn
while the light has no colour: below thick clouds, or between sun and moon.

| Level | Maps | Texel near the player | Shadows end | Memory |
|---|---|---|---|---|
| `SINGLE` | 1 x 4096 | 2.0 cm | about 40 m around a point ahead of the player | 64 MB |
| `LOW` | 3 x 1536 | 1.5 cm | 100 m from the camera | 27 MB |
| `MEDIUM` | 4 x 2048 | 1.3 cm | 160 m | 64 MB |
| `HIGH` | 4 x 3072 | 0.9 cm | 180 m | 144 MB |
| `BAKED` | one 4096 for the whole place, one 1024 for what moves | the place / 4096 | with the place; 24 m for what moves | 68 MB, and the light of the lamps |

(The texel is for a view of 60 degrees at 16:9. A wider view has larger ones.)

`BAKED` (`still: true`) is a trial for weak graphics cards: see
[baked-light.md](../../docs/plans/baked-light.md).

`MEDIUM` and `HIGH` draw only their first two maps all the time where there are
`Surroundings` (`ShadowQuality::live`). Farther away, things that stand still are read from a
map of the whole place (4096, `render/baked.rs`); a third map is for who moves there. When the
light has turned by 0.1 degrees, the next map of the place is drawn in 24 pieces and fades in
during 30 frames. That map is there twice for this: 128 MB, less the fourth cascade. After a
flash of lightning the one of the moon is still there. Far away leaves do not sway in their
shadows. Numbers: [sun-shadows-next.md](../../docs/plans/sun-shadows-next.md).

Own values: `cascades` (1 to 4), `resolution`, `first` (metres from the camera
to which the sharpest map reaches: it should include the player, so a little
more than the usual distance of the camera), `distance`, `reuse`.
`set_shadow_radius` only counts with one map.

Changing `cascades` or `resolution` allocates new maps: not every frame.

## How it works

- Each cascade covers a sphere around everything in view up to its distance from
  the camera. The size of the sphere does not change when the camera moves or
  turns, and it moves in whole texels, so edges stay where they are in the world.
- Which cascade a place uses depends only on its distance from the camera, not on
  where the camera looks. The last 35 % of the first, 60 % of the
  others blend into the next one, and the last 30 % of the last into light. Where that
  took only some metres, a line went over the roofs with the camera, at which the
  small shadows of the tiles came and went.
- Bias grows with the texel: a surface is looked up 0.5 to 3.5 texels above
  itself. The filter is 5 x 5 texels everywhere, so edges are softer far away.
  Where two cascades change into each other, one that counts for less than about a third
  has two samples instead (`MINOR` in `shadow.wgsl`).
- A cascade only draws what it covers *and* what can throw a shadow into the
  view. Beyond the first one, things smaller than 1.5 texels (radius) are left
  out: flowers far away.
- Meshes that are nothing but displaced ground are only in the first one: the
  shadows of single stones are seen from close by.
- `reuse`: the last map is drawn every fourth frame, of three maps every second. The
  others are drawn in every frame: closer by one sees a shadow lag behind who throws it.
  A map is always drawn when the camera
  has moved or turned by more than its spare border (2 % of its radius) or the
  light by 0.1 degrees. Things moving there lag by up to three frames.
- What stands between a map and the sun counts as long as it is up to 60 m higher
  than what the map covers: at 60 degrees that is 70 m away, at 10 degrees 350 m, and
  never more than 600 m. (It was 60 m away at any height of the sun once. In the
  morning whole roofs then lay in the sun or in the shade depending on where the camera
  was, and differently in each cascade.)
- If the **sun moves** all the time, the edges of all shadows crawl. Move it in
  steps, or slowly enough.
- Grass receives shadows from all cascades. If it casts them
  (`GrassView::shadows`), then only into the first two.

## Maps of lamps

What they are for and how a light gets them is in [LIGHTS.md](LIGHTS.md#shadows). How the
sharp ones are kept up to date (`render/local_shadow.rs`):

- Each map has two numbers, one that follows from **all** that is in it and one only from
  what **stands still**. As long as the first is the same, nothing is done.
- If only somebody has moved, what stands still is **copied** from a second set of maps and
  only who moves is drawn on top. If it has changed too, everything is drawn in one go;
  what stands still is only kept once it is the same for two frames.
- The second set has half as many places as there are sharp maps, and at most 48 MB: 24 MB
  for 32 lamps at 256 texels, 48 MB (85 places) at 384. A map only takes a place when
  something moves in it, and loses it after 30 frames without need. Without a place it is
  drawn whole, as all of them were before.
- **Who moves:** everything with joints; and a thing without them that is new near a lamp
  that was there before, until it has been the same for 10 frames. That is how the sword in
  a hand and a boat count. A wrong guess costs time, never a wrong shadow.
- A map is **not drawn while nothing it throws shadows on can be in view**, if only somebody
  has moved in it. In the first frame in which it can be, it is, whatever else waits.
  Maps with the player's own character are drawn all the same.
- Things are drawn in the **level of detail** that is at most half a texel of the map from
  their real shape. It follows from the distance to the lamp, not to the camera, so a map
  stays right wherever the camera goes. Plain maps have full detail.

## Plants that sway

```rust
let crown = ctx.load_model("tree_oak_crown.glb")?.swaying(Sway {
    strength: 0.12,
    ..Sway::default()
});
```

`Mesh::swaying` returns a mesh that shares all memory with the first one. Draw it
as before. The wind is that of `ctx.set_wind`, the same as for grass, also with
its fixed `time`.

| Model | `strength` | `flutter` |
|---|---|---|
| `flowers_red`, `flowers_blue`, `grass_tall`, `grass_tuft` | 0.5 | 0.01 |
| `bush` | 0.25 | 0.015 |
| `tree_oak_crown` | 0.12 | 0.02 |
| `tree_conifer` | 0.08 | 0.015 |

- `parts`: `Leaves` (default) moves only triangles whose material has holes, so
  the trunk in the same model stands still. `All` moves everything.
- How far a vertex moves comes from its **height above the root**: nothing at the
  root, `strength` at the top, in between by `stiffness` (1 leans, 2 bends). `root`
  is the lowest point of the model if nothing is given. The vertex colours of the
  models are shading and cannot be used for this.
- A crown and a trunk that are separate models: only make the crown sway. It
  begins at its own lowest point, so it stays on the trunk.
- `translucency`: light of the sun through the leaves when they are seen against
  it, as in the grass. 0 switches it off.
- Shadow and ambient occlusion move with the mesh. Normals do not.
- `Mesh::bounds` stays that of calm air. Ground with layers never sways.
- Ambient light takes swaying things as if the air were calm.
- Meshes without sway use the same shaders as before and pay nothing.

## For the client

1. Options: `Single / Low / Medium / High` -> `set_shadow_quality`. `MEDIUM` is
   the recommended default.
2. `view/props.rs`: `.swaying(..)` after `load_model` for the plants in the table.
3. `set_wind` also in scenes without grass; 0 strength is calm.
4. The far cascades draw what the game gives to `draw`. If the game leaves out
   things that are out of view, their shadows are missing.

## Cost

RTX 3090, other programs running, short samples (best of three), so only roughly.
`--street` with 11 houses on each side, 170 trees, 210 bushes and flowers, and
grass. Milliseconds on the graphics card; the shadow pass costs the same at both
sizes of the window.

| | Shadow maps | Scene 1280x720 | Scene 2560x1440 | Main thread |
|---|---|---|---|---|
| `SINGLE` | 0.36 | 0.48 | 1.02 | 0.63 |
| `LOW` | 0.12 | 0.5 to 0.7 | 0.78 to 1.17 | 0.70 |
| `MEDIUM` | 0.29 (0.40 in every frame) | 0.50 | 1.17 | 0.73 |
| `HIGH` | 0.53 (0.65 in every frame) | 0.51 | 1.21 | 0.74 |
| Sway, compared with none | + 0.01 at most | + 0.01 | + 0.02 to 0.07 | + 0.01 to 0.04 |

The number of timestamps that the timer reserves changes the measured time of the
grass by up to 10 %: only compare builds with the same number.

Everything together, in the same scene and measured in the same way (graphics card
in total at 1280x720 and 2560x1440, and rendering on the main thread):

| | 1280x720 | 2560x1440 | Main thread |
|---|---|---|---|
| Nothing set | 1.50 | 2.34 | 0.70 |
| `MEDIUM` and sway | 1.14 | 2.26 | 0.81 |
| The same with a calculated sky | 1.13 | 2.42 | 0.81 |
| The same with bloom, lanterns and smoke | 1.28 | 2.65 | 1.08 |
| The same while the sun moves | 1.28 | 3.04 | 1.76 |

To see it: `--street --lamps --sky --clouds 0.35,100 --bloom 0.3 --emissive 5
--shadows medium`.
