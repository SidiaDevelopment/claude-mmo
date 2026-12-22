# People and weapons

Scripts that make `player`, `merchant`, `bandit`, `sword`, `saber` and
`fang_blade` in `assets/models/` (`.gltf`, `.bin`, and `textures/char_*.png`,
`textures/weapon_*.png`). There are no `.blend` files; the scripts are the source.

Made with Blender 5.2, always in the background (`-b`), from the repository root:

```
blender -b --factory-startup --python tools/blender/humanoids/build.py
blender -b --factory-startup --python tools/blender/humanoids/build.py -- player sword
blender -b --factory-startup --python tools/blender/humanoids/check.py
blender -b --factory-startup --python tools/blender/humanoids/preview.py -- screenshots/blender/humanoids views:player clip:player:walk armed:player:sword weapon:saber group
cargo test -p engine --test gltf
```

`tools/assetgen` still writes the six `.gltf` files under the same names:
running it replaces these models. Run `build.py` afterwards.

| File | What |
|---|---|
| `player.py`, `merchant.py`, `bandit.py`, `weapons.py` | the models |
| `human.py` | parts all people share: head, face, hands, boots, arms |
| `rig.py` | the shared skeleton, poses, inverse kinematics, skin weights |
| `motions.py` | `idle`, `walk`, `attack`, `death` |
| `shapes.py`, `painting.py` | tubes, sheets and blocks; painted materials |
| `stage.py` | everything that talks to Blender: shade baking, export |
| `check.py` | the engine test's rules, and whether feet slide |
| `preview.py` | pictures (jobs are listed at its top) |

Things to keep: metres, Y up, facing +Z; the joint `hand_r` is where the game
puts the weapon; clip names and their order; `walk` of the player and the
bandit goes at 4.8 m/s (`PACE`), which the client counts on. The merchant's
`walk` goes at 1.25 m/s, because she never walks in the game today.
