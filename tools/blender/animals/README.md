# Animals: boar, wolf and the cat of the town

Made entirely by scripts; there is no `.blend` file. Rebuild boar and wolf (about a
minute and a half each):

```
"C:\Program Files\Blender Foundation\Blender 5.2\blender.exe" -b --factory-startup --python tools/blender/animals/build.py
```

One of them: add `-- wolf`, `-- boar` or `-- mouser` (the cat, which is only
built when asked for). Writes `assets/models/<name>.gltf`,
`.bin` and `assets/models/textures/animal_<name>.png` with its maps (`_n`, `_orm`),
then checks the files.
`tools/assetgen` must not write `wolf` and `boar` any more.

The game reads `.glb`: turn what was built into one as the last step, see
[../README.md](../README.md#from-gltf-to-glb).

Pictures and contact sheets of the clips (`idle`, `walk`, `attack`, `death`):

```
blender -b --factory-startup --python tools/blender/animals/preview.py -- screenshots/blender/animals wolf wolf:face wolf:walk wolf:alpha
```

| File | What |
|---|---|
| `wolf.py`, `boar.py` | one animal: joints, body, fur, colours, the attack, the numbers of its other clips |
| `mouser.py` | the cat, with clips of its own; modelled at the wolf's size and shrunk at the end (`SCALE`) |
| `motion.py` | idle, walk and death for boar and wolf |
| `rig.py` | poses, leg placement (inverse kinematics), Blender objects, export |
| `form.py` | body from blended primitives, tufts, small parts, skin weights, texture coordinates |
| `fur.py` | paints the texture in space, stroke by stroke, so seams do not show; each stroke is also a lock with a height, for the normal map (`HIGH`) |
| `check.py` | checks the exported files |

Things the game relies on:

- Clips in the order `idle`, `walk`, `attack`, `death`; feet on the ground at
  the origin; facing +Z (`crates/engine/tests/gltf.rs`).
- `walk` is made for 4.2 m/s (`stride` in `client/src/view/actors.rs`). At that
  speed animals of this size gallop, so that is what it shows. If `stride`
  changes, change `GROUND_SPEED` in `motion.py`.
- `attack` is 0.70 s, the bite or tusk blow lands at about 0.32 s; the game
  plays it 1.3 times as fast.

The cat (`assets/models/mouser.gltf`; `cat.gltf` is another thing, a prop that
only sits): 0.32 m to the ears, 2100 triangles, a 512 px texture. Its clips all
loop: `idle` (4 s, sits), `walk` (0.45 s, 0.36 m of ground: 0.8 m/s), `sleep`
(4 s, curled up, eyes shut). It cannot fight or die. Pictures: `mouser`,
`mouser:walk`, `mouser:idle`, `mouser:sleep`, shown three times as large.
