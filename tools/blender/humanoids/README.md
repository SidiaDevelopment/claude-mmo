# People and weapons

Scripts that make `player`, `merchant`, `bandit`, `sword`, `saber` and
`fang_blade` in `assets/models/` (`.gltf`, `.bin`, and `textures/char_*.png`,
`textures/weapon_*.png`, each with its maps `_n.png` and `_orm.png`). There are no `.blend` files; the scripts are the source.

Made with Blender 5.2, always in the background (`-b`), from the repository root:

```
blender -b --factory-startup --python tools/blender/humanoids/build.py
blender -b --factory-startup --python tools/blender/humanoids/build.py -- player sword
blender -b --factory-startup --python tools/blender/humanoids/check.py
blender -b --factory-startup --python tools/blender/humanoids/preview.py -- screenshots/blender/humanoids views:player clip:player:walk armed:player:sword weapon:saber group
cargo test -p engine --test gltf
```

The game reads `.glb`: turn what was built into one as the last step, see
[../README.md](../README.md#from-gltf-to-glb). `check.py` and `preview.py`
read either.

`tools/assetgen --legacy-figures` writes block figures of the same six names
into `models/legacy/`, where they replace nothing.

| File | What |
|---|---|
| `player.py`, `merchant.py`, `bandit.py`, `weapons.py` | the models |
| `folk.py`, `chores.py`, `tools.py`, `loads.py` | the townsfolk, their clips, what they hold and carry (below) |
| `human.py` | parts all people share: head, face, hands, boots, arms |
| `rig.py` | the shared skeleton, poses, inverse kinematics, skin weights |
| `motions.py` | `idle`, `walk`, `attack`, `death` |
| `shapes.py`, `painting.py` | tubes, sheets and blocks; painted materials |
| `stage.py` | everything that talks to Blender: shade baking, export |
| `check.py` | the engine test's rules, and whether feet slide |
| `preview.py` | pictures (jobs are listed at its top) |

**Relief.** A paint returns colours and writes down on its `Spot` how the place
feels: `h` (height in metres), `rough`, `metal`. Materials set them for the whole
part (`feel`), what is sewn or cut into them adds to `h` or changes a share of the
place (`turn`); `cover` lays another material over a part of it. `stage.py` makes
the two maps of that, `../relief.py` puts them and the tangents into the `.gltf`.
Patterns must be at least 4 texels (`s.texel`) wide. A new paint that writes down
nothing is flat and matte. Numbers: "Relief and shine" in `../STYLE.md`.

Things to keep: metres, Y up, facing +Z; the joint `hand_r` is where the game
puts the weapon; clip names and their order; `walk` of the player and the
bandit goes at 4.8 m/s (`PACE`), which the client counts on. The merchant's
`walk` goes at 1.25 m/s, because she never walks in the game today.

## Townsfolk

25 people for `people.cast` of `tools/blender/town_layout.json`, one model each:
`folk_<id>.gltf`, `.bin` and `textures/folk_<id>.png` (768 px). They are one body
builder and a table: a line of `LOOKS` in `folk.py` says face, hair, beard,
clothes, colours, hat and extras of a person. To add somebody, add a line, build,
and add them to `assets/models/townsfolk.toml`, which says who looks how, how
fast each kind walks and which clip and tool shows which activity.

```
blender -b --factory-startup --python tools/blender/humanoids/build.py -- folk_baker      # one, 20 s
blender -b --factory-startup --python tools/blender/humanoids/build.py -- folk --clips    # all, 9 min
blender -b --factory-startup --python tools/blender/humanoids/build.py -- tools
blender -b --factory-startup --python tools/blender/humanoids/check.py -- folk
blender -b --factory-startup --python tools/blender/humanoids/preview.py -- C:/pictures crowd faces:baker,smith acts:smith:hammer,saw
```

- **Clips are shared.** People of one kind (`moves`: man, woman, old, child)
  have the same skeleton and keep their clips in one file, `folk_man.bin` and so
  on; each `.gltf` names two buffers. After a change of `chores.py` or of the
  skeleton build everybody with `--clips`; without it a build stops if its
  clips are not those in the shared file. In the `.glb` each person has the
  clips in the file (half a megabyte each), and the shared file is gone with
  the `.gltf`: one person built alone then writes it anew and is compared
  with nobody, so build everybody of that kind before turning them into `.glb`.
- Every person has the same 16 clips (`ORDER` in `chores.py`), all loops, with
  20 keys a second. `walk` and `carry` go at 1.30 m/s. In `sit` and `sit_drink`
  the place of the model is under the middle of a seat 0.45 m high; the feet of
  children dangle. In `carry` the middle of the load is halfway between the
  joints `hand_l` and `hand_r`, 0.45 m wide.
- `hammer` strikes at 0.45 s of its 1.2 s, 0.75 m in front of the person and
  0.9 m above the ground. In `sweep` the end of the broom is 1.27 m from the
  right fist.
- Tools (`tool_hammer`, `axe`, `saw`, `broom`, `fork`, `cup`, `rod`) are held at
  `hand_r` like weapons; children hold them at 0.72 of their size.
- Loads (`load_sack`, `bread`, `crate`, `bucket`, `firewood`, `fish`, `vegetables`,
  `coal`, `laundry`, `net`) are carried in both arms in `carry`: their origin is
  halfway between `hand_l` and `hand_r`. `townsfolk.toml` says who carries what
  (`load`, `own_loads`) and where each kind of body holds it (`hold`). Build them
  with `-- loads`, look at them with `loads` and `carrying:baker=bread,nils=bucket`;
  `check.py -- load_sack` measures how near they come to everybody's belly.
- Nobody walks on the spot with a load: standing, the client shows `carry` at 0.35
  and 0.85 of its cycle, half of each. There both feet are flat on the ground
  (client/src/view/townsfolk/carrying.rs); keep that when the clip changes.
- A child is built as an adult and then shrunk (`Small` in `folk.py`): legs to
  0.62, trunk and arms to 0.70, head to 0.93.
