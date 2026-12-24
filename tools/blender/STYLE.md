# Common style of all models

Stylised, slightly painterly, warm medieval village. Seen from behind and
above at 6-20 m: silhouette first, then large areas of colour, then texture.
Reference: `screenshots/blender/style-reference.png` (made by `preview.py`).

## Palette (sRGB, the colour that is seen in full, neutral light)

| | Main | Dark | Light |
|---|---|---|---|
| Timber, dark wood | `5E3E26` | `3E2817` | `75563A` |
| Boards, light wood | `8A5D36` | `6E4A2B` | `A57748` |
| Stone | `A09685` | `7F7768` | `C0B6A3` |
| Plaster, linen | `E2D3B4` | `C9B187` | `F0E0BE` |
| Roof tiles, terracotta | `A45A44` | `7E4233` | `C47A5E` |
| Slate, cool accent | `6C7C90` | `4E5B6C` | `8C9BAD` |
| Straw, hay, rope | `B99A5B` | `8A6E3A` | `E0C27A` |
| Leaves, grass | `669345` | `4F7A38` | `A0C06A` |
| Fir | `47784B` | `33603D` | `86AE69` |
| Cloth red | `B5402F` | `8A2F24` | `CC6450` |
| Cloth green | `4F7F62` | `3A6049` | `6E9E80` |
| Cloth blue | `4C7391` | `35546C` | `7296B2` |
| Leather | `7A4F30` | `553520` | `9C6F48` |
| Dark iron | `34353A` | `24252A` | `505258` |
| Steel | `9AA0A8` | `6C727B` | `C8CCD2` |
| Brass, gold | `B08A3E` | `7F6229` | `D9B45C` |
| Skin | `D9A47C` | `B27C58` | `EDC29C` |

- Saturation: 25-50 % for large areas (HSV), up to 75 % only for small accents
  (flowers, cloth trim, produce). Nothing pure black or white: brightness (V)
  between about 14 % and 94 %.
- Shadows and joints lean to warm brown, not grey. Cool colours are accents.

## Textures

- Painted look: dabs of flat colour with soft edges, no fine noise and no
  photo detail. `paint.py` has `painterly` (a Kuwahara filter, radius 2-5 at
  512-1024 pixels) for this; importing it is welcome.
- Contrast inside one material is low to medium: brightness varies by about
  +-12 %; only joints, seams and cracks go down to -40 %.
- World textures have no light painted in: no light upper edges, no shadows
  under tiles. The normal map does that. What stays in the colour is material:
  a different tone per stone or board, dirt and moss in joints, and at most
  5-25 % darker in hollows. (Characters and animals have weak painted light,
  about 15 %, from above, beside their maps: it keeps them readable from afar.)
- About 400-500 pixels per metre on props. Features smaller than 1 cm are lost.

## One source for every pattern

Stones, tiles, planks and blocks come EITHER from the geometry OR from the
texture, never from both: two patterns that do not line up look broken.

- Modelled one by one (well, corner stones, door surrounds, steps, chimney
  caps, ridge tiles, the foot of the lamp post): material `block`
  (`prop_stone_plain`), only grain, pits and lichen. Neighbours differ by the
  tint (`vary` 0.10-0.20); joints are the bevels, dark in the vertex colours
  (`buildings.stone`).
- Flat walls, plinths, chimney shafts: `stone` (`prop_stone_wall`), which has
  the joints. Do not model stones on them.
- Roof slopes: one modelled step per row, exactly one row of `roof` on each;
  the picture supplies the single tiles.
- Wood, thatch, bark and rock have grain or cracks but no units, so they go on
  modelled boards, staves and bales. Grain runs along each board.

## Relief and shine (world textures)

`textures.py` makes all maps of a texture from one height pattern in metres:
`_n` (normals, green up), `_orm` (green roughness, blue metal), `_h` (height).

| | Depth | Strength in `_n` | Roughness |
|---|---|---|---|
| Stone wall | 30 mm | 1.15 | 0.82-0.95 |
| Plain stone | 12 mm, soft | 1.3 | 0.84-0.93 |
| Roof tiles | 36 mm | 1.0 | 0.66-0.72, gaps 0.92 |
| Thatch | 22 mm | 0.75 | 0.90 |
| Bark | 24 mm | 1.0 | 0.86-0.92 |
| Rock | 57 mm | 1.0 | 0.78-0.88 |
| Wood | 4 mm | 2.0 | 0.62-0.80 |
| Plaster | 9 mm, very soft | 1.3 | 0.87-0.92 |
| Cloth | 12 mm folds | 0.5 | 0.90 |
| Paint | 3 mm | 1.0 | 0.54-0.66 |
| Metal | 3 mm, soft | 1.0 | 0.42-0.62, metallic 1 |
| Cobble | 42 mm | 1.25 | 0.74-0.94 |
| Dirt | 25 mm | 2.2 | 0.80-0.94 |
| Grass | 18 mm | 1.4 | 0.86-0.92 |
| Sand | 23 mm | 1.2 | 0.90-0.95 |

- Height maps: black is the lowest point, white the highest, the depth above
  lies between them.
- Wet wood and rock: the same pictures, roughness 0.38 and 0.34, about 0.6 x the
  colour, green with algae 10 cm around the water line.
- Leaves, needles, plants, nets and seaweed have no maps and no shine.
- Metal is its own material (`iron`, picture `prop_metal`). Its colour is what
  it reflects, not how dark it looks: 0.5 to 0.9 in linear light, much lighter
  than the palette. Iron `C8CBD0` (reflects about 0.6), brass `F0C96A`. Old or
  dark iron gets more roughness, never a dark colour. `check.py` tests it.
- The one exception is `dark_iron` (`9C9EA2`, reflects about 0.34, roughness
  0.65): frames, roofs and hangers of lanterns, which must stand out against
  the light glass. The props also use it for wrought iron: railings, lamp posts,
  hooks, bollards, chains.
- Rough surfaces also reflect some sky and get paler. The colours are a little
  darker for that; slate is tinted `5E6F87` to look like the palette.

## Relief and shine (people, animals, what they hold)

Every model has one picture and its two maps, `_n` and `_orm`, made by the same
scripts that paint the picture (`relief.py`). The relief only supports the
painting: from a few metres away nobody should notice it.

| | Relief | Roughness |
|---|---|---|
| Cloth | folds 5 mm, weave 0.3 mm with threads at least 4.6 pixels wide, hems and side seams | 0.96 |
| Leather | grain and wrinkles 1 mm, stitches, grooves 1-2 mm | 0.76-0.95 |
| Skin | none; only lids, brows and the line of the mouth | 0.88, eyes 0.74 |
| Hair | strands | 0.84-0.92 |
| Fur | every brush stroke is a lock, 0.16 of its width high | 0.86-0.95 |
| Metal | dents of the hammer, very soft | 0.32-0.54, blades' edges 0.24; metallic 0.55 |
| Wood, bone, wicker | grain, cracks, strands | 0.5-0.8 |

- Dark, strong colours (hair, leather, skin) turn pale and grey where they
  mirror the sky. Below a roughness of about 0.75 that is plain to see.
- Metal here is only half a mirror (0.55), unlike the world's: its colours have
  light and shade painted in and would be too dark otherwise.

## Shapes

- Slightly oversized, sturdy parts; nothing thinner than 2 cm.
- Edges get one bevel segment: 2 cm on wood, 3-5 cm on stone, about 1 cm on
  small things (under 0.5 m), with normals weighted by face area, so that flat
  faces stay flat and only the edge catches light.
- Nothing perfectly straight or repeated: beams are off by 1-2 cm, neighbouring
  boards and stones differ by 5-15 % in brightness.
- Corners and undersides are darkened in the vertex colours only a little (up to
  about 10 %): baked light and ambient occlusion do the rest.
