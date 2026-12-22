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
- Light painted into the texture stays weak (about 15 %, from above): the game
  adds the real light. There are no normal maps and no shine; metal is shown
  by light edges and a soft gradient.
- About 400-500 pixels per metre on props. Features smaller than 1 cm are lost.

## Shapes

- Slightly oversized, sturdy parts; nothing thinner than 2 cm.
- Edges get one bevel segment: 2 cm on wood, 3-5 cm on stone, about 1 cm on
  small things (under 0.5 m), with normals weighted by face area, so that flat
  faces stay flat and only the edge catches light.
- Nothing perfectly straight or repeated: beams are off by 1-2 cm, neighbouring
  boards and stones differ by 5-15 % in brightness.
- Corners and undersides are darkened in the vertex colours (up to about 45 %).
