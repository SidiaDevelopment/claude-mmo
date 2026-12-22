# Models of the static world

Python scripts for Blender that build every world prop and its textures from
nothing. No `.blend` files, no downloads. Made with Blender 5.2; it runs in the
background, no window opens.

```powershell
$blender = "C:\Program Files\Blender Foundation\Blender 5.2\blender.exe"
& $blender -b --factory-startup --python tools\blender\build.py
```

rebuilds everything in `assets\models` (a few minutes): the textures, the world
models, then `humanoids\build.py` and `animals\build.py` if they exist.

| After `--` | |
|---|---|
| `--only house,rock` | only these models, with the textures as they are |
| `--textures` | only the textures |
| `--world` | textures and world models, without humanoids and animals |

```powershell
& $blender -b --factory-startup --python tools\blender\check.py
& $blender -b --factory-startup --python tools\blender\preview.py -- screenshots\blender house back:house village
```

`check.py` loads every exported file again and checks sizes, triangles, UV sets,
tangents, textures and their maps, and prints a table. With a folder of older
models after `--` it also makes sure that positions, normals and `TEXCOORD_1` are the
same, which baked light maps rely on. `preview.py` renders pictures in light like
the game's.

| File | Contents |
|---|---|
| `paint.py` | image tools: periodic noise, cells, strokes, painterly filter, PNG |
| `textures.py` | every texture |
| `kit.py` | building pieces, shading, light map UVs, glTF export |
| `nature.py`, `buildings.py`, `town.py` | the models |
| `surface.py` | tangents, normal maps and roughness in the exported files; run by itself with a folder of older models it changes only colours, materials and texture coordinates |
| `surface_preview.py` | old and new surfaces side by side |
| `STYLE.md` | colours and rules shared with the characters and animals |

## Conventions

- Built with Z up and the front to -Y; exported as Y up, front +Z, metres,
  origin on the ground in the middle.
- `TEXCOORD_0` is for the texture (tiles, or an atlas for plants),
  `TEXCOORD_1` is a separate place for every face, for light maps.
- `COLOR_0` holds the tint of neutral textures and slightly darkened corners.
  `CORNER_SHADE` in `kit.py` says how much (0.12; it was 0.55 before there
  were light maps).
- `house*` stand on exactly 10 x 8 m and are 6.32 m high, because the client
  scales them by these numbers. The largest x of `well` must stay 1.53 m for
  the same reason.
