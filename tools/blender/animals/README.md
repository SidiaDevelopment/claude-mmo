# Animals: boar and wolf

Made entirely by scripts; there is no `.blend` file. Rebuild both (about a
minute and a half each):

```
"C:\Program Files\Blender Foundation\Blender 5.2\blender.exe" -b --factory-startup --python tools/blender/animals/build.py
```

One of them: add `-- wolf` or `-- boar`. Writes `assets/models/<name>.gltf`,
`.bin` and `assets/models/textures/animal_<name>.png`, then checks the files.
`tools/assetgen` must not write `wolf.gltf` and `boar.gltf` any more.

Pictures and contact sheets of the clips (`idle`, `walk`, `attack`, `death`):

```
blender -b --factory-startup --python tools/blender/animals/preview.py -- screenshots/blender/animals wolf wolf:face wolf:walk wolf:alpha
```

| File | What |
|---|---|
| `wolf.py`, `boar.py` | one animal: joints, body, fur, colours, the attack, the numbers of its other clips |
| `motion.py` | idle, walk and death for both |
| `rig.py` | poses, leg placement (inverse kinematics), Blender objects, export |
| `form.py` | body from blended primitives, tufts, small parts, skin weights, texture coordinates |
| `fur.py` | paints the texture in space, stroke by stroke, so seams do not show |
| `check.py` | checks the exported files |

Things the game relies on:

- Clips in the order `idle`, `walk`, `attack`, `death`; feet on the ground at
  the origin; facing +Z (`crates/engine/tests/gltf.rs`).
- `walk` is made for 4.2 m/s (`stride` in `client/src/view/actors.rs`). At that
  speed animals of this size gallop, so that is what it shows. If `stride`
  changes, change `GROUND_SPEED` in `motion.py`.
- `attack` is 0.70 s, the bite or tusk blow lands at about 0.32 s; the game
  plays it 1.3 times as fast.
