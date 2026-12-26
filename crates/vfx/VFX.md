# Writing a `.vfx` file

A visual effect is one JSON file in `assets/vfx` or a folder in it, `<name>.vfx`.
The game finds it by the `id` in it. This page is everything needed to
write one; the pictures that exist are listed in `assets/vfx/pictures/README.md`.

Check a folder of files without starting the game:

```
cargo run -p vfx --example check -- assets/vfx
```

It prints every mistake with the file, the layer and the field, and ends with 1
if there is any. Fix until it prints none. A file with an error is not used at
all (the game keeps the last version that was sound); a warning means that a
number was out of range and the nearest allowed one is used.

## The rules of the file

- JSON: no comments, no trailing commas. For remarks there is the field
  `"note"` in the effect and in every layer; it is ignored.
- **An unknown field is an error**, also a known field where it would do nothing
  (`"inner"` on a shape that is not a ring). Nothing is ignored silently.
- Lengths are metres, times are seconds, angles are degrees. Y is up.
- Colours are **linear light**, `[red, green, blue]` or `[red, green, blue,
  alpha]`, and not limited to 1: `[1, 1, 1]` is white paper, `[4, 2, 0.5]` is a
  glowing orange. See "How bright".

## The effect

```json
{
  "id": "0c6f1f52-7a0b-4b0e-9d3e-2f8a51c7e6d4",
  "name": "frost_ring",
  "description": "A ring of frost that bursts from the caster",
  "length": 2.5,
  "loop": false,
  "points": ["target"],
  "layers": [
    {"name": "flash", "kind": "light", "length": 0.4, "intensity": [[0, 30], [1, 0, "out"]]}
  ]
}
```

| Field | | Default | Range |
|---|---|---|---|
| `id` | a random uuid (version 4), small letters: `[guid]::NewGuid()` in PowerShell makes one. A new one for every new file, also for a copy; **never change it** in a file that exists | required | no other asset may have it |
| `name` | what people call it: small letters, digits and `_`, usually as the file is called | required | |
| `description` | a few words that say what it shows | required | not empty |
| `length` | seconds from its beginning to its end | required | 0.05 to 600, else error |
| `loop` | `true`: at its end it begins again, until the game stops it | `false` | |
| `fade_out` | seconds over which surfaces, lights, shake, the darkening and a flash go out when the game stops it early | 0.3 | 0 to 10, else clamped |
| `points` | names of the places it expects besides `origin` | `[]` | no name twice |
| `variables` | numbers and colours that can be set from outside; see "Variables" | none | |
| `layers` | what it shows; at least one | required | |
| `version` | the version of this format | 1 | only 1 |
| `note` | anything | | |

When an effect that does not loop reaches its end, it is over. Particles that
were begun before live on to the end of their lives, and a ribbon runs out, so
`length` only has to cover the last moment at which something *begins* or a
surface, light, shake, darkening or flash is still shown.

## Variables

What of an effect should be adjustable without writing the file again, its
colour, its size, how much smoke, is declared as a **variable** and named
where it is used:

```json
"variables": {
  "flame": {"value": [1.0, 0.4, 0.1], "note": "The colour of the fire"},
  "smoke": {"value": 1, "least": 0, "most": 3, "note": "How much smoke rises"}
},
"layers": [
  {"name": "embers", "kind": "surface", "shape": "quad", "color": "$flame * 3"},
  {"name": "smoke", "kind": "particles", "rate": "$smoke * 5", "style": {"preset": "smoke"}}
]
```

| Field | | Default |
|---|---|---|
| `value` | what it is unless somebody sets it: a number, or a colour `[r, g, b]` | required |
| `least`, `most` | the bounds it can be set between (for a colour: each part) | required for a number; 0 and 1 for a colour |
| `note` | what it is for; the editor shows it | |

- The name is made of small letters, digits and `_`.
- `"$name"` stands **anywhere in the layers** where a number or a colour
  would: as a whole value, inside a list, inside a curve
  (`[[0, 0], [1, "$size"]]`).
- `"$name * 2.5"` is so many times it; for a colour, every part.
- `"$name.r"`, `.g`, `.b` is one part of a colour, also with `* number`. Use
  it where a colour has four numbers: `["$flame.r * 6", "$flame.g * 6",
  "$flame.b * 6", 0.5]`.
- Declare a colour as its plain hue (parts up to 1) and multiply where it
  should glow, so that one variable serves flames, embers and light.
- A name that is not declared is an error; a variable that nothing uses is a
  warning.
- What a variable gives is a number with a fraction, so it cannot stand for
  a `burst`, which is a whole number of particles. Use it for the `rate`.
- When a number of a finished effect is put behind a variable, the default
  must give that number again, to the last bit. That is why a factor may read
  `7.0000005` and not `7`: the nearest one that does. Leave such factors as
  they are.
- Everything is checked with the values of the file. Keep the bounds so
  narrow that every setting between them still gives a sound effect.

A **variant** is a set of settings with a name: the same fire in blue. The
editor saves them into `NAME.variants` beside `NAME.vfx`; do not write that
file by hand while the editor is open. `effect` is the id of the effect it
belongs to, `name` that effect's name for people. Where a person types an effect
(scripts, `--effect`), a variant is `NAME:VARIANT` (`campfire:blue`).

```json
{
  "version": 1,
  "effect": "b7bf1eee-5341-44dc-aef7-d1a9b6edd30f",
  "name": "campfire",
  "variants": { "blue": { "flame": [0.15, 0.45, 1.0] } }
}
```

## Points

An effect does not know where it is. The game gives it **points**: places with
an orientation, which it may move in every frame.

- `origin` always exists: where the effect is placed (the feet of the caster,
  the place on a map). Its Y axis is up.
- Any other point must be listed in `"points"`: `"target"`, `"blade_base"`,
  `"blade_tip"`, ... A layer names its point with `"at"` (ribbons and beams also
  with `"from"` and `"to"`). A name that is not listed is an error.
- If the game does not give a point, `origin` is used in its place and the
  game logs that once. So an effect with `"target"` can still be looked at in the
  editor, where everything is at the origin.
- `"offset": [x, y, z]` moves a layer away from its point, **along the axes of
  the point**: if the point is a character, `[0, 1.5, 0]` is 1.5 m above its feet
  and `[0, 0, -1]` is one metre along its -Z, wherever it looks. Shapes are
  turned with the point as well.
- An effect that **a body carries** (a charge in a hand, an aura) names the
  parts of the body as points, and the game fills them in for whoever carries
  it: `hand_right`, `hand_left`, `head`, `chest`, and `blade_base` and
  `blade_tip` for the two ends of a drawn weapon. `origin` is then at the feet
  and faces as the body does. A body without that part gives `origin`.
- `"upright": true` ignores the turn of the point: the offset is along the
  axes of the world and the shape stands upright. Use it for what must stay level
  on the ground while its point (a blade, a hand) tumbles.

## Time

Every layer has a `start` (seconds after the effect begins, default 0) and a
`length` (seconds, default: to the end of the effect). `start + length` must not
be after the end of the effect; that is an error.

A layer is shown from `start` up to, but not at, `start + length`. In an effect
that loops, every layer begins again in every round.

## Curves

Wherever the tables below say **curve**, the value is either one value for the
whole life of the layer, or key frames:

```json
"alpha": 0.8
"alpha": [[0, 0.0], [0.2, 1.0, "out"], [0.7, 1.0], [1, 0.0, "in"]]
"offset": [[0, [0, 8, 0]], [1, [0, 0.5, 0], "in"]]
"color": [[0, [8, 6, 2]], [1, [3, 0.4, 0.1], "smooth"]]
```

- A key frame is `[time, value]` or `[time, value, "easing"]`.
- `time` is the part of **the layer's** life: 0 when the layer starts, 1 when it
  ends. Times must rise from key to key (never the same twice). For a layer of
  3 s, 0.1 is 0.3 s after its start.
- Before the first key the value is that of the first key, after the last key
  that of the last. Keys need not begin at 0 or end at 1.
- The easing says how the value gets **to this key from the one before**. On
  the first key it does nothing.

| Easing | |
|---|---|
| `linear` | evenly; the default |
| `smooth` | slow at both ends |
| `in` | slow at first, then faster: something that falls, a fade that ends suddenly |
| `out` | fast at first, then slower: an explosion that expands, a flash that dies away |
| `in_strong`, `out_strong` | the same, much more so |
| `overshoot` | past the value and back to it: a circle that pops open |
| `step` | stays at the previous value and jumps exactly at this key |

A curve of two or three numbers or of a colour has such a list as each value;
its parts move together. A limit in a table ("0 to 1") holds for every key.

## Layers

Every layer:

| Field | | Default |
|---|---|---|
| `name` | its own name, to tell layers apart in messages and in the editor | required, no name twice |
| `kind` | `particles`, `surface`, `ribbon`, `light`, `shake`, `dim`, `flash`, `plume` or `sound` | required |
| `start`, `length` | seconds; see "Time" | 0, to the end |
| `enabled` | `false`: checked, but not played. To try an effect without one layer | `true` |
| `note` | anything | |

`particles`, `surface`, `light`, `shake`, `dim`, `flash`, `plume` and `sound` are at a place:

| Field | | Default |
|---|---|---|
| `at` | the point | `"origin"` |
| `offset` | **curve** of `[x, y, z]`, metres from the point | `[0, 0, 0]` |
| `upright` | see "Points" | `false` |

### `surface`: a shape of light

A flat or simple shape with a picture on it, which adds light or hides what is
behind it. It is not lit, casts no shadow, lights nothing (add a `light`) and is
seen from both sides. For the few large things of an effect: circles of runes,
beams, pillars, shockwaves, domes, flashes.

| Field | | Default | Range |
|---|---|---|---|
| `shape` | see the table of shapes | required | |
| `size` | **curve**, metres: the radius of the shape | 1 | 0 to 1000, else error. At 0 nothing is drawn |
| `scale` | **curve** of `[x, y, z]`: factors on `size` along the axes of the shape | `[1, 1, 1]` | -1000 to 1000, else error |
| `tilt` | **curve** of `[x, y, z]`, degrees: turned around Y first, then X, then Z. `[90, 0, 0]` stands a flat shape up, facing along Z, like a gate | `[0, 0, 0]` | |
| `turn` | **curve**, degrees around the shape's own Y axis (a billboard: on the screen) | 0 | |
| `spin` | degrees per second that are added to `turn`; negative turns the other way | 0 | |
| `inner` | **curve**, only `ring`: the inner radius as a part of the outer | 0.5 | 0 to 0.99, else clamped |
| `top` | **curve**, only `tube`: the radius at the top as a part of that below; 0 is a cone, 1 a pipe, 2 a funnel | 1 | 0 to 10, else clamped |
| `to` | only `beam`: the point that the beam runs to | | |
| `to_offset` | only with `to`: `[x, y, z]` metres from that point | `[0, 0, 0]` | |
| ... | and every field of "The look" below | | |

**Shapes.** Each has the radius 1 before `size` and `scale`. `u` and `v` say
where the picture's left to right (`u`, 0 to 1) and its first row to its last
(`v`, 0 to 1) end up.

| `shape` | Where it is | `u` | `v` |
|---|---|---|---|
| `quad` | a square lying flat, facing up; `size` is half its side | along X | along Z |
| `billboard` | a square that always faces the camera, around its place; `size` is half its side | to the right on the screen | down on the screen |
| `beam` | a strip from its place along +Y that turns around that line to face the camera | across | along it, 0 at its place |
| `ring` | a flat ring around Y from the radius `inner` to 1 | once around | 0 at the inner edge, 1 at the outer |
| `sphere` | a ball | once around | 0 at the lowest point, 1 at the highest |
| `dome` | the upper half of a ball, its rim on the ground | once around | 0 at the rim, 1 at the top |
| `tube` | a wall around Y from its place up to 1, open at both ends, radius 1 below and `top` above | once around | 0 below, 1 above |
| `decal` | no surface of its own: the picture is **laid on whatever is there**, the ground with its slopes, stones, walls. A box of -1 to 1 along X, Y and Z; what of the world is inside shows the picture as seen from above, fading out towards the top and the bottom of the box | along X | along Z |

- A picture of a circle (`rune_circle_a` ...) goes on a `quad`: the circle is
  0.9 of the half side, so `"size": 3` is a circle of 2.7 m radius.
- The magic circles in layers (`rune_a_core`, `rune_a_inner`, `rune_a_middle`,
  `rune_a_outer`, and the same for `b` to `f`) are four pictures for four
  `quad`s of the same `size` at the same place, each turning on its own. The
  core is a filled disc of 0.20 of the half side, the outer ring reaches 0.97
  and hangs free of the rest; the bands of all layers are in the README of the
  pictures.
- `sphere`, `dome`, `tube`: `v` runs upwards, so the **first row of a picture is
  below**. `"uv_scale": [1, -1]` turns it over. For noise it makes no difference.
- `scale` stretches: a pillar is a `tube` with `"size": 1.2, "scale": [1, 8, 1]`
  (1.2 m radius, 9.6 m high); a flattened dome is `"scale": [1, 0.5, 1]`.
- **`billboard`**: `scale` x and y are its width and height on the screen; z and
  `tilt` do nothing (`tilt` is an error).
- **`beam`** without `to`: half its width is `size` × `scale` x, its length is
  `size` × `scale` y, and it points along the Y axis of its point (straight up at
  the origin) unless it is tilted. So a beam 0.3 m wide and 7 m long is
  `"size": 1, "scale": [0.15, 7, 1]`.
- **`beam`** with `to`: it runs from its own place (`at` + `offset`) to the
  other point (`to` + `to_offset`). Half its width is `size` × `scale` x; `scale`
  y is the part of the way that it covers. `"scale": [[0, [1, 0, 1]], [1, [1, 1,
  1], "in"]]` lets it shoot from its place to the other end. `tilt`, `turn` and
  `spin` are errors here. Seen from its end a beam is a line; put a `billboard`
  there.

**The look**, for `surface` and `ribbon`:

| Field | | Default | Range |
|---|---|---|---|
| `picture` | the name of a file in `assets/vfx/pictures/` without `.png`. Without it the surface is plain white: shape, fades and `rim` alone make rings, glows and beams | none | must exist, else error |
| `uv_scale` | `[u, v]`: how often the picture repeats along each; negative turns it over | `[1, 1]` | -1000 to 1000 |
| `uv_offset` | `[u, v]`: by how many of itself the picture is moved | `[0, 0]` | |
| `uv_scroll` | `[u, v]`: pictures per second that it moves by, counted from the start of the layer. Only pictures that tile in that direction scroll without a seam | `[0, 0]` | |
| `mask` | a second picture that the first is multiplied with: noise that drifts through a pillar | none | must exist |
| `mask_scale`, `mask_offset`, `mask_scroll` | the same three for the mask | 1, 0, 0 | |
| `color` | **curve** of a colour. Its alpha is how much is seen | `[1, 1, 1, 1]` | each of red, green, blue 0 to 1000, alpha 0 to 1, else clamped |
| `brightness` | **curve**: a factor on red, green and blue, to animate how bright it is without writing the colour again in every key | 1 | 0 to 1000, else clamped |
| `alpha` | **curve**: a factor on how much is seen, to fade the whole in and out | 1 | 0 to 1, else clamped |
| `blend` | `"additive"` adds its light to what is behind: fire, magic, anything that glows. `"alpha"` hides what is behind: smoke, dark things | `"additive"` | |
| `dissolve` | **curve**: eats the surface away, 0 all there, 1 all gone; first where the mask is dark (or the picture, without a mask) | 0 | 0 to 1, else clamped |
| `dissolve_edge` | **curve**: how soft the eaten edge is; 0 is hard | 0.1 | 0 to 1 |
| `dissolve_glow` | **curve**: how much brighter a thin line along the eaten edge is; 3 to 6 burns | 0 | 0 to 50 |
| `rim` | **curve**. 0: the same from every side. Positive: only seen where the surface is at a flat angle to the eye, the shell of a bubble or dome (2 to 4, larger is thinner). Negative: only seen face on, fading to the outline, a soft core (-1 to -4) | 0 | -16 to 16 |
| `fade_u`, `fade_v` | **curve** of `[in, out]`: the parts of `u` (of `v`) over which it fades in from its beginning and out to its end. `"fade_v": [0.6, 0.15]` on a ring is a soft inner and a sharper outer edge | `[0, 0]` | 0 to 1 |
| `softness` | metres in front of something solid over which it fades, so that a dome does not cut a hard line into the ground: 0.2 to 0.5 | 0 | 0 to 100 |
| `distort` | **curve**, metres: bends the picture of the world behind it. 0.2 to 0.6 is plenty; negative pulls in | 0 | -2 to 2 |

- `uv_scale`, `uv_offset`, `uv_scroll` without a `picture`, and the three of the
  mask without a `mask`, are errors.
- `dissolve` needs something uneven to eat along: give a noise (`noise_cloud`,
  `noise_cells`, `noise_fire`) as `mask`. To let something *appear* out of
  nothing, run it from 1 to 0.
- For `rim`, a `billboard` counts as a ball and a `beam` as a pipe: `"rim": -2`
  on a plain billboard is a soft ball of light, on a beam a round ray with soft
  sides. Bright colours need -4 before the sides look soft.
- With `"blend": "alpha"`, the colour is that of the thing (keep it at 1 or
  below) and its alpha how dense it is.
- **`distort`** pushes what is behind away from the middle of a `quad`, `ring`
  and `billboard`, away from the surface of a `sphere`, `dome` and `tube`, and
  away from the line of a `beam`. It is strongest where the look is (picture,
  mask, fades and `rim` count; `alpha` and `color` do not): `"alpha": 0` with
  `distort` is only the bending, a shockwave in the air. It bends the world, not
  other surfaces or particles.

A **mark on the ground** (scorched earth, a crack, a glowing rune that follows
the slope, a puddle) is a `decal`:

- `size` is its radius. Keep the box low with `"scale": [1, 0.3, 1]`: high
  enough for the bumps of the land under it (a quarter to a half of the
  radius on hills), or whoever stands in it is painted too.
- For something dark use `"blend": "alpha"` with a dark `color`; `additive`
  makes the ground glow. `"picture": "glow"` gives a round mark that is
  strongest in the middle; a noise as `mask` with a little `dissolve` tears
  its edge.
- It is there for as long as its layer lasts. For a mark that stays after the
  rest, let the layer run to the end of the effect, make the effect that much
  longer, and let `alpha` go to 0 at the end.
- `rim`, `softness` and `distort` do nothing on it (an error).

### `ribbon`: a trail between two points

A strip that remembers where two points were: the trail of a blade. The player
takes the two points in every frame and forgets what is older than `trail`.

| Field | | Default | Range |
|---|---|---|---|
| `from` | the point at one side of the strip: the base of the blade | required | |
| `to` | the point at the other side: its tip | required | |
| `from_offset`, `to_offset` | `[x, y, z]` metres from each, along its axes | `[0, 0, 0]` | |
| `part` | `[first, last]`: the part of the line from `from` to `to` that the strip covers. `[0.9, 1]` is the last tenth at the tip | `[0, 1]` | 0 to 1, first smaller than last |
| `trail` | seconds of the way that it keeps | 0.25 | 0.02 to 5, else error |
| ... | and every field of "The look" | | |

- `u` runs along the trail, 0 at the blade now and 1 at the oldest end; `v`
  from `from` (0) to `to` (1). The picture `slash` is made for exactly this.
- While the layer lasts the trail follows the points; after it, the trail stops
  following and runs out within `trail` seconds. Curves stay at their last value
  then.
- Give it `"fade_u": [0, 0.9]` (it fades towards the old end) unless its picture
  does that already. A thin bright line where the tip went is a second ribbon
  with `"part": [0.9, 1]`.
- It has no `at`, `offset`, `size` or shape. With `distort` it pushes the way
  that it went.
- If both points stand still there is nothing to see: a ribbon needs the game
  to move them.

### `particles`: many small things

Squares with a soft picture that face the camera: sparks, embers, smoke, dust,
motes of light. Once begun, a particle flies by itself and does not follow its
emitter.

| Field | | Default | Range |
|---|---|---|---|
| `burst` | so many at once, at the start of the layer | | whole number from 1; above 5000 clamped |
| `every` | only with `burst`: again every so many seconds while the layer lasts | once | at least 0.02, else error |
| `rate` | **curve**: so many per second while the layer lasts | | 0 to 2000, else clamped |
| `tilt` | `[x, y, z]` degrees by which the emitter is turned, as for a surface: what is "up" for `direction`, `area` and `swirl` | `[0, 0, 0]` | |
| `area_scale` | **curve**: a factor on the size of `area`, so that the place where particles begin can grow with a wave | 1 | 0 to 1000 |
| `style` | what the particles are like; see below | the preset `default` | |

`burst` or `rate` is required; both together are fine. The emitter is at `at` +
`offset` (a **curve**, so it can move) and turned with its point unless
`upright`.

**`style`** is an object. `"preset"` chooses a starting point and every other
field replaces one value of it:

```json
"style": {"preset": "sparks", "life": [0.4, 1.2], "gravity": 4, "size": [0.08, 0.03]}
```

| Preset | What it is |
|---|---|
| `default` | small white dots that rise slowly; `alpha` blend |
| `smoke` | grey clouds that rise, grow and drift with a little wind; lit by the sun; live 5 to 8 s |
| `fire` | orange licks of flame that rise and shrink; additive; live 0.45 to 0.85 s |
| `dust` | brown puffs kicked up from the ground; lit by the sun; live 0.9 to 1.8 s |
| `sparks` | small, very bright, stretched along their way, falling; additive; live 0.25 to 0.8 s |
| `magic` | stars in the colour `"tint": [r, g, b]` (default white, made 9 times as bright) that circle upwards from a ring of 0.7 m; additive |

A range, written "number or `[least, most]`", is chosen from at random for each
particle; one number is the same for all.

| Field | | `default` preset | Range |
|---|---|---|---|
| `sprite` | `dot` (round, soft), `smoke` (a cloud), `flame`, `spark` (small and sharp; use with `stretch`), `star` (a point with four rays), `ring` (a thin circle; let `size` grow), `shard` (a sharp splinter; use with `spin` or `stretch`), `flare` (a point with long thin rays), and two that **move**: `blaze` (a ball of fire that rolls upwards and breaks apart) and `puff` (smoke that billows out and thins). Each particle of these plays eight pictures once in its life, one fading into the next | `dot` | |
| `blend` | `additive` for what glows, `alpha` for smoke and dust | `alpha` | |
| `life` | seconds; number or `[least, most]` | `[1, 2]` | 0.01 to 600, else error |
| `area` | where they begin, around the emitter: `"point"`, or one of `{"ball": r}` (anywhere inside), `{"disc": r}` (lying flat), `{"ring": r}` (the edge of a disc), `{"gate": r}` (a ring that stands, across Z), `{"shell": r}` (the surface of a ball); `r` in metres | `"point"` | 0 to 1000 |
| `direction` | `[x, y, z]`: where they fly at first, as the emitter sees it | `[0, 1, 0]` | not `[0, 0, 0]` |
| `spread` | degrees by which they may miss `direction`; 180 is to all sides | 15 | 0 to 180, else clamped |
| `speed` | metres per second along that, at first; number or range | `[0.5, 1]` | 0 to 1000 |
| `radial` | metres per second away from the middle of the emitter, along the line from there to where the particle began; negative is towards it. Added to `direction` and `speed`. From `"point"` the way is a random one: an even burst to all sides | 0 | -1000 to 1000 |
| `gravity` | metres per second squared downwards; negative for what rises | 0 | -1000 to 1000 |
| `drag` | how fast the air slows them down, per second: 0 not at all, 3 a lot | 0 | 0 to 100, else clamped |
| `wind` | `[x, y, z]` metres per second; it carries only what has `drag` | `[0, 0, 0]` | |
| `turbulence` | metres by which they stray from their path in their life | 0 | 0 to 100 |
| `swirl` | degrees per second by which their path is turned around the emitter's Y axis | 0 | -5000 to 5000 |
| `gather` | 0 to 1: the part of the way to the middle of the emitter that a particle has gone by the end of its life, slowly at first and then faster. With 1 they all end in the middle, whatever else moves them | 0 | 0 to 1, else clamped |
| `size` | metres across, `[at the beginning, at the end]`, or one number for both | `[0.1, 0.1]` | 0 to 1000 |
| `size_middle` | metres across half way, for what swells and shrinks; `null` for none | none | 0 to 1000 |
| `color` | three colours `[[r, g, b, a], [r, g, b, a], [r, g, b, a]]` for the beginning, the middle and the end of a particle's life. Let the last alpha be 0, or they vanish with a pop (a warning) | white, fading | rgb 0 or more, alpha 0 to 1 |
| `fade_in` | the part of its life in which a particle appears | 0.1 | 0 to 1 |
| `lit` | how much sun and sky light it: 0 for what shines by itself, 1 for smoke and dust | 0 | 0 to 1 |
| `spin` | degrees per second that each turns on the screen, to either side | 0 | 0 to 50000 |
| `stretch` | makes it as long as the way it flies in this many seconds: 0.03 to 0.06 for sparks | 0 | 0 to 10 |
| `softness` | metres in front of something solid over which it fades: 0.3 to 0.5 for clouds, 0 for sparks | 0.1 | 0 to 100 |
| `floor` | the ground for them: metres above the middle of the emitter (negative: below it) at which they come down. It is level, whatever the land is like; `null` for none | none | -1000 to 1000 |
| `bounce` | the part of its speed that a particle keeps when it comes down on the `floor`: 0 it lies where it fell, 0.3 to 0.5 it jumps a few times and lies. Needs `floor` | 0 | 0 to 0.95, else clamped |
| `then` | a style like this one: what **each particle leaves behind**. Dust where a stone lands, sparks where a rocket ends. It cannot have a `then` itself | none | |
| `then_count` | how many for each particle | 1 | 1 to 50 |
| `then_at` | `"end"`: when the particle's life is over, where it is then. `"landing"`: when it first comes down on its `floor` | `"end"` | |

Recipes:

- **Light that is drawn inwards**: `"rate": 120`, `"area": {"shell": 2.5}`,
  `"gather": 1`, `"speed": 0`, `"sprite": "spark"`, `"stretch": 0.06`; a little
  `swirl` (90) makes it a spiral. The middle is where the emitter was when the
  particle began.
- **An explosion**: `"burst": 300`, `"area": {"shell": 0.3}`, `"radial": [4,
  9]`, `"drag": 2` so that it slows down; `"gravity": 6` for debris.
- **A ring that spreads on the ground**: `"area": {"ring": 1}` with
  `"area_scale"` rising, or `"sprite": "ring"` with a `size` that grows.
- **Stones that are thrown out, jump and lie**: `"sprite": "shard"`,
  `"gravity": 16`, `"floor": -0.5` (the emitter is half a metre over the
  ground), `"bounce": 0.35`, a `life` long enough to see them lie, and
  `"then_at": "landing"` with a `then` of two `puff`s of dust.
- **Fire that moves**: `"sprite": "blaze"`, additive, `"gravity": -1.5`, a
  life of 0.6 to 1 s and a `size_middle` larger than both ends.
- **Rising motes over an area**: `"area": {"disc": 6}`, `"direction": [0, 1,
  0]`, `"speed": [0.3, 0.8]`, `"gravity": -0.3`.

Nothing collides but with the `floor`: without one, particles go through the
ground and are hidden by it, and they go through walls and bodies always.

### `light`: light on the surroundings

A point light without shadows. Surfaces and particles light nothing; this does.

| Field | | Default | Range |
|---|---|---|---|
| `color` | **curve** of a colour (alpha is not used). Keep it at 1 or below and use `intensity` for how bright | `[1, 1, 1]` | 0 to 1000 |
| `intensity` | **curve**: how bright a white wall is that faces the light at one metre. It falls with the square of the distance | 5 | 0 to 1000, else clamped |
| `radius` | **curve**, metres at which it has faded to nothing | 8 | 0 to 200, else clamped |
| `size` | metres: how large the thing is that shines; closer than this the light gets no brighter | 0.3 | 0.01 to 100 |
| `flicker` | 0 to 1: how much darker it gets at most, like a fire | 0 | 0 to 1, else clamped |
| `flicker_speed` | changes per second, roughly | 7 | 0 to 60 |

For comparison: a torch is intensity 4 with radius 9, a campfire 11 with 14, a
spell in flight 5 with 7. A large explosion is 40 to 150 with a radius of 30 to
50 for a quarter of a second, falling quickly (`"out"`). Put the light a metre or
two above the ground (`"offset": [0, 2, 0]`), not in it.

### `shake`: the camera shakes

| Field | | Default | Range |
|---|---|---|---|
| `strength` | **curve**, metres by which a camera at the point is moved at most: 0.03 is a tremble, 0.1 a heavy hit, 0.4 an explosion next to you | required (or `turn`) | 0 to 2, else clamped |
| `turn` | **curve**, degrees by which it is turned at most: 0.3 to 2 | 0 | 0 to 15, else clamped |
| `frequency` | movements per second, roughly: 8 is a slow rumble, 25 a hard rattle | 20 | 0.5 to 60, else clamped |
| `reach` | metres from the point beyond which nothing is felt | 30 | 0.1 to 10000, else error |

A camera at the point feels all of it; at half the reach a quarter; at the
reach nothing. Always let `strength` end at 0 with a curve, or the shake stops
with a jerk.

### `dim`: the world goes dark

For a spell that draws the light to itself: the whole scene gets darker while
the effect stays as bright as it is, so that it stands out.

```json
{"name": "the world darkens", "kind": "dim", "start": 0.2, "length": 3.2, "at": "target",
 "amount": [[0, 0.0], [0.3, 0.6, "out"], [0.95, 0.7], [1, 0.0]], "reach": 80}
```

| Field | | Default | Range |
|---|---|---|---|
| `amount` | **curve**: how much darker the world looks for a camera at the point. 0 changes nothing, 1 leaves it black, 0.5 looks about half as bright; 0.3 is a cloud in front of the sun, 0.6 dusk, 0.8 night, and from 0.9 on little is left but what the effect lights | required | 0 to 1, else clamped |
| `reach` | metres from the point beyond which nothing gets darker | 60 | 0.1 to 10000, else error |

- **What gets darker**: the sun or the moon, the light of the sky, the sky
  itself with its clouds and stars, the fog, and with them everything that
  they light: ground, grass, water, buildings, characters, rain, and smoke and
  dust that are `lit`.
- **What does not**: surfaces, ribbons and particles that shine by themselves,
  every `light` layer and what it lights on the ground, the lamps and fires of
  the world, glowing materials, and the interface. A `light` at the caster is
  what makes a darkened scene look charged rather than merely dim; by day the
  lamps even gain a little, as they do at dusk.
- It is the whole picture that gets darker, not a place: `at` and `reach` only
  say how much of it a viewer sees. As with a shake, a camera at the point sees
  all of `amount`, at half the reach a quarter, at the reach nothing. Somebody
  who stands 15 m from a point with `"reach": 80` sees two thirds of it, so
  give a little more than you want to see.
- **Several at once do not add up: the strongest counts**, among the `dim`
  layers of one effect and among all effects that play. Ten casters make the
  world no darker than one.
- Always let `amount` begin and end at 0 with a curve, or the light jumps. A
  quarter of a second is enough to go dark, half a second or more looks better
  for the light to come back.
- A world that is dark already is black sooner: an `amount` that leaves a dusk
  by day leaves next to nothing at night. Look at both (the editor's `--day`).
- `offset` and `upright` move the point as for any layer; here that hardly
  ever matters.

### `flash`: the picture goes white

For the moment at which something huge goes off: light fills the **whole
picture**, whatever is in it. A glowing `billboard` cannot do that: it stands
in the world, so a hill in front of it stays green with a hard line against
the white sky. A flash is not in the world. It lies over the finished picture
of it: ground, buildings, characters, water, sky, particles and every other
effect are covered alike, in front of the point and behind it.

```json
{"name": "white-out", "kind": "flash", "start": 3.48, "length": 0.5, "at": "target",
 "color": [1.0, 0.95, 0.85], "amount": [[0, 1.0], [0.4, 1.0], [1, 0.0, "in"]], "reach": 2000}
```

| Field | | Default | Range |
|---|---|---|---|
| `amount` | **curve**: how much of the picture is the flash for a camera at the point. 0 changes nothing, 1 leaves nothing but `color` | required | 0 to 1, else clamped |
| `color` | **curve** of a colour: what the screen shows at an `amount` of 1 (alpha is not used). Unlike other colours it is not a brightness: 1 is the most | `[1, 1, 1]` | 0 to 1, else clamped |
| `reach` | metres from the point beyond which nothing of it is seen | 60 | 0.1 to 10000, else error |

- **What `amount` looks like.** It is an over-exposure, not a veil: the picture
  gets brighter the way a photograph does that had too much light, so what is
  bright burns out first (the sky, lamps, glowing effects) and what is dark
  comes last, and only then the colour closes over what is left.
  - 0.3: a glare. The sky is clearly brighter, the ground a little; everything
    is still there.
  - 0.5: the sky is nearly white by day, the ground pale; shapes are easy to
    make out.
  - 0.7: nearly everything is white; the squares of the ground and a figure
    can just be told.
  - 0.85: white with a breath of the picture left in it.
  - 1: `color` and nothing else, in every pixel.
- **The interface is not covered**: bars, names, chat and windows stay as they
  are.
- **`at` and `reach`** say how much of it a viewer sees, as with `dim` and
  `shake`: a camera at the point sees all of `amount`, at half the reach a
  quarter, at the reach nothing. So that the picture is really white for
  whoever stands near, **give a reach of many times the distance from which it
  is watched**: with `"reach": 300` a camera 25 m away is left with 0.84, with
  `"reach": 2000` with 0.975.
- **Several at once do not add up: the strongest counts, with its own
  colour**, among the `flash` layers of one effect and among all effects that
  play. Colours are never mixed: a weaker red flash under a stronger white one
  is not seen at all.
- **The curve.** A flash may begin at 1 without a rise: that is what a flash
  does. Let it end at 0, slowly at last (`"in"` on the last key), or the
  picture jumps back. Keep the time at 1 short, a few tenths of a second:
  for as long as it lasts nobody sees anything of the game.
- Under a full flash everything can be changed unseen: end the layers of the
  build-up and begin those of the aftermath while `amount` is 1.
- `color` wants to be nearly white (`[1, 0.95, 0.85]` is warm, `[0.85, 0.93,
  1]` cold). On the way to 1 the picture burns out to white first and takes the
  colour only as it closes, so a strong colour shows late; a dark colour makes
  a curtain rather than a flash.
- It goes well with a `light` at the same point for the moments before and
  after, which lights the ground while the picture can be seen, and with a
  `shake` that begins under the white.
- It looks the same by day and at night at 1; below that a dark world stays
  darker under it than a bright one. Look at both (the editor's `--day`).
- `offset` and `upright` move the point as for any layer; here that hardly
  ever matters.

### `sound`: something is heard

| Field | | Default | Range |
|---|---|---|---|
| `sound` | the name of a file in `assets/sounds`, without `.wav` | required | a file that is not there is an error |
| `volume` | **curve**: 0 to 1 at its place | 1 | 0 to 1, else clamped |
| `reach` | metres from its place beyond which nothing is heard; nearer it gets louder as a `shake` gets stronger | 45 | 0.1 to 10000, else error |
| `loop` | `true`: it goes on, again and again, for as long as the layer lasts, and `volume` is followed. Its end has to fit its beginning | `false` | |

- Without `loop` the sound begins at the `start` of the layer and plays to its
  own end, however long the layer is; it takes the `volume` of the beginning.
  Give the layer any short `length`.
- A bang that is far away is not later than its flash: there is no speed of
  sound. Start the layer later if it should be.
- Only one of each sound goes on at a time: of two fires near each other, the
  louder is heard.
- The effect is silent where nobody plays sounds (the checker, the tests).

### `plume`: smoke with a body

A cloud that the camera looks into: the mushroom of a huge explosion, a puff
that rolls. Smoke `particles` are flat pictures that face the camera; a plume
is one body. It has a lit side and a dark side, its edge is made of round
lumps, and what burns inside shows through the gaps between them.

```json
{"name": "mushroom cloud", "kind": "plume", "start": 6.5, "length": 7.6, "at": "target",
 "form": "mushroom", "lumps": 6, "roll_speed": 0.16, "rise_speed": 5,
 "cap_height": [[0, 6], [0.42, 33, "out"], [1, 41]], "cap_radius": [[0, 7], [1, 21]],
 "cap_thickness": 7, "stem": 4.5, "foot": [[0, 8], [1, 28]], "rough": 4.5,
 "color": [0.33, 0.3, 0.28], "fire": [14, 4.2, 0.7],
 "heat": [[0, 1.0], [0.55, 0.45], [0.8, 0.0]],
 "alpha": [[0, 0.0], [0.04, 1.0], [0.72, 1.0], [1, 0.0]]}
```

| Field | | Default | Range |
|---|---|---|---|
| `form` | `ball` or `mushroom` | required | |
| `radius` | **curve**, `ball` only: metres | 1 | 0 to 1000, else error |
| `cap_height` | **curve**, `mushroom` only: metres from the point up to the middle of the cap | required | 0 to 1000, else error |
| `cap_radius` | **curve**, `mushroom` only: metres from the axis to the outer edge of the cap | required | 0 to 1000, else error |
| `cap_thickness` | **curve**, `mushroom` only: half of how thick the cap is, in metres | 2 | 0 to 1000, else error |
| `stem` | **curve**, `mushroom` only: radius of the stem in metres; 0 leaves it out | 1.5 | 0 to 1000, else error |
| `foot` | **curve**, `mushroom` only: radius of the ring of dust on the ground; 0 leaves it out | 0 | 0 to 1000, else error |
| `foot_thickness` | **curve**, `mushroom` only: half of how thick that ring is, in metres; 0 takes a sixth of `foot` | 0 | 0 to 1000, else error |
| `collar_height` | **curve**, `mushroom` only: metres up to a ring of pale mist that hangs around the stem | 0 | 0 to 1000, else error |
| `collar_radius` | **curve**, `mushroom` only: radius of that ring; 0 leaves it out | 0 | 0 to 1000, else error |
| `size` | **curve**: a factor on every length above and on `lumps` and `rough` | 1 | 0 to 1000, else error |
| `tilt` | degrees around X, Y and Z | `[0, 0, 0]` | |
| `color` | **curve** of a colour: what the smoke looks like in white light (alpha is not used). Not a brightness: the sun and the sky light it | `[0.35, 0.35, 0.36]` | 0 to 1, else clamped |
| `density` | **curve**: how thick the smoke is. 0.3 is haze, 1 hides what is behind after a metre or two | 1 | 0 to 20, else clamped |
| `alpha` | **curve**: a factor on the density, to fade the whole in and out | 1 | 0 to 1, else clamped |
| `rough` | **curve**: metres that the lumps eat into the outline. 0 is a smooth body; about a third to a half of `cap_thickness` looks like a cloud | 0.35 | 0 to 100, else clamped |
| `lumps` | **curve**, metres: the size of the largest lumps. Let it grow with the cloud (about a third of `cap_radius`), or the lumps swim through a cloud that grows | 1 | 0.05 to 200, else clamped |
| `fizzle` | **curve**: how much of it has fizzled out. Holes open between the lumps and grow until only wisps are left, and at 1 nothing. What is still there stays thick, unlike with `alpha` | 0 | 0 to 1, else clamped |
| `fire` | **curve** of a colour: the light of what burns inside, brighter than 1 (alpha is not used) | `[8, 2.5, 0.5]` | 0 to 1000, else clamped |
| `heat` | **curve**: how much of the inside burns. At 1 the whole body glows, around 0.5 fire shows only in the gaps between the lumps, at 0 it is cold smoke | 0 | 0 to 1, else clamped |
| `roll` | **curve**: turns that the cap has rolled around itself (up in the middle, down on the outside) | 0 | |
| `roll_speed` | more turns with every second. 0.1 to 0.2 is slow and heavy | 0 | |
| `rise` | **curve**: metres that the smoke of the stem has risen | 0 | |
| `rise_speed` | more metres with every second | 0 | |

- **Let it grow with curves.** A mushroom that stands up is `cap_height`,
  `cap_radius` and `foot` going from small to large, fast at first (`"out"`).
- **A wall of dust that runs out** is a second plume with next to no cap and
  no stem: only a `foot` that grows fast, with its own `foot_thickness`, a
  quick `roll_speed`, and `fizzle` going to 1 as it runs out of force.
- **Let it end.** A cloud that only fades with `alpha` looks like a picture
  going out. Let `fizzle` go to 1 instead while the cap keeps rising and the
  stem gets thin: it breaks up into wisps.
- **Let it cool.** Start `heat` at 1 and end it at 0 before the layer ends;
  the cloud goes from a ball of fire to a dark cloud with glowing cracks to
  plain smoke.
- A plume counts as one place, its point with its `offset`: particles and surfaces
  that are farther from the camera than that are drawn behind it, nearer ones
  in front. Smoke particles around a mushroom are right that way; something
  small deep inside the cloud is not hidden by the smoke in front of it. Of
  two plumes at the same place the one earlier in the file is drawn first: put
  a wall of dust around a cloud before the cloud.
- It does not react to `light` layers, only to sun, sky and `dim`.
- It costs far more than any other layer: the graphics card walks through it
  for every pixel it covers. One or two in an effect, not ten; at most 8 are
  drawn at once, over all effects.

## A complete example

A teleport arrival: a circle draws itself on the ground, light gathers above
it, a pillar of light strikes, and sparks and a soft shockwave go out. It
expects no points besides the origin.

```json
{
  "id": "5d0e7a94-3c1b-4f7e-8a26-b94c1d60f3a8",
  "name": "teleport_arrival",
  "description": "Somebody arrives by teleport: a circle, gathering light, a pillar, a burst",
  "length": 3.2,
  "layers": [
    {
      "name": "circle",
      "note": "appears out of nothing along a noise, turns slowly, fades at the end",
      "kind": "surface",
      "shape": "quad",
      "start": 0,
      "length": 3.0,
      "offset": [0, 0.05, 0],
      "size": [[0, 1.2], [0.3, 2.0, "overshoot"]],
      "spin": 25,
      "picture": "rune_circle_b",
      "mask": "noise_cloud",
      "mask_scale": [2, 2],
      "dissolve": [[0, 1.0], [0.3, 0.0, "out"]],
      "dissolve_edge": 0.08,
      "dissolve_glow": 4,
      "color": [1.2, 3.0, 6.0],
      "alpha": [[0.8, 1.0], [1, 0.0, "in"]]
    },
    {
      "name": "gathering",
      "note": "motes are drawn in to a point 1.5 m up, more and more of them",
      "kind": "particles",
      "start": 0.2,
      "length": 1.5,
      "offset": [0, 1.5, 0],
      "rate": [[0, 20], [1, 140, "in"]],
      "style": {
        "sprite": "spark",
        "blend": "additive",
        "life": [0.5, 0.8],
        "area": {"shell": 2.2},
        "speed": 0,
        "gather": 1,
        "swirl": 90,
        "stretch": 0.06,
        "size": [0.09, 0.04],
        "fade_in": 0.2,
        "softness": 0,
        "color": [[1, 3, 6, 0], [3, 6, 12, 1], [6, 10, 16, 0]]
      }
    },
    {
      "name": "core",
      "note": "a ball of light that grows where the motes arrive",
      "kind": "surface",
      "shape": "billboard",
      "start": 0.4,
      "length": 1.5,
      "offset": [0, 1.5, 0],
      "size": [[0, 0.0], [0.85, 0.7, "in"], [1, 1.6, "out"]],
      "color": [3, 6, 12],
      "rim": -3,
      "alpha": [[0.85, 1.0], [1, 0.0]]
    },
    {
      "name": "pillar",
      "note": "strikes at 1.8 s: a tube with streaks running up it, fading towards the top",
      "kind": "surface",
      "shape": "tube",
      "top": 0.7,
      "start": 1.8,
      "length": 0.9,
      "size": [[0, 0.4], [0.15, 1.1, "out"], [1, 0.5, "in"]],
      "scale": [1, 9, 1],
      "picture": "noise_streaks",
      "uv_scale": [2, 1],
      "uv_scroll": [0.1, -2.5],
      "color": [2, 5, 10],
      "brightness": [[0, 2.5], [0.3, 1.0, "out"]],
      "alpha": [[0, 0.0], [0.08, 1.0], [0.5, 1.0], [1, 0.0, "in"]],
      "fade_v": [0.02, 0.7],
      "softness": 0.3
    },
    {
      "name": "flash",
      "kind": "surface",
      "shape": "billboard",
      "start": 1.8,
      "length": 0.25,
      "offset": [0, 1.2, 0],
      "size": [[0, 1.0], [1, 4.0, "out"]],
      "picture": "flare",
      "color": [8, 10, 14],
      "alpha": [[0, 1.0], [1, 0.0, "out"]]
    },
    {
      "name": "shockwave",
      "note": "a ring on the ground that grows, fades and bends the ground under it",
      "kind": "surface",
      "shape": "ring",
      "inner": 0.6,
      "start": 1.8,
      "length": 0.7,
      "offset": [0, 0.1, 0],
      "size": [[0, 0.5], [1, 6.0, "out"]],
      "color": [1.5, 3.5, 7],
      "alpha": [[0, 1.0], [1, 0.0, "in"]],
      "fade_v": [0.6, 0.15],
      "softness": 0.2,
      "distort": [[0, 0.4], [1, 0.0]]
    },
    {
      "name": "sparks",
      "kind": "particles",
      "start": 1.8,
      "length": 0.5,
      "offset": [0, 0.6, 0],
      "burst": 90,
      "style": {
        "preset": "sparks",
        "area": {"shell": 0.3},
        "radial": [3, 7],
        "speed": [0, 2],
        "gravity": 5,
        "drag": 1.5,
        "life": [0.5, 1.2],
        "color": [[6, 10, 16, 1], [2, 5, 12, 1], [0.5, 1, 4, 0]]
      }
    },
    {
      "name": "glow",
      "note": "builds while the light gathers, jumps when the pillar strikes, dies away",
      "kind": "light",
      "start": 0.3,
      "length": 2.7,
      "offset": [0, 1.5, 0],
      "color": [0.4, 0.7, 1.0],
      "intensity": [[0, 0], [0.55, 6, "in"], [0.56, 45, "step"], [1, 0, "out"]],
      "radius": 18,
      "size": 0.8
    },
    {
      "name": "thump",
      "kind": "shake",
      "start": 1.8,
      "length": 0.5,
      "strength": [[0, 0.08], [1, 0, "out"]],
      "turn": [[0, 0.4], [1, 0, "out"]],
      "frequency": 24,
      "reach": 18
    }
  ]
}
```

What to take from it:

- The moment of impact (1.8 s) is the `start` of five layers. Decide the few
  moments of an effect first and let layers start on them.
- Things appear and go with a curve on `alpha`, `dissolve` or `size`, never by
  simply starting and ending: `[[0, 0.0], [0.08, 1.0], ..., [1, 0.0, "in"]]`.
- The last layers end at 3.0 and 3.2 s and the effect is 3.2 s long; the sparks
  begun at 1.8 s live on by themselves.

## Advice

**How bright.** Colours are linear and feed the bloom of the game: what is
brighter than 1 glows, and the more, the wider the glow.

- 1 to 2: visible, hardly glowing. For `"blend": "alpha"` stay at or below 1.
- 3 to 10: the usual range for magic on surfaces. A rune circle at `[3, 1, 6]`
  is clearly violet and glows.
- 10 to 16: the hottest moment of a flash or of sparks. Above 20 everything
  turns white and loses its colour; for a white flash that is what you want.
- Keep the *ratio* of red, green and blue for the hue and scale all three (or
  animate `brightness`). Fire: `[9, 3.2, 0.7]`. Holy light: `[7, 5.5, 2.5]`. Ice:
  `[1, 3.5, 9]`. Arcane: `[3, 1, 6]`.
- Additive light adds up: three surfaces over each other are three times as
  bright. Large shapes that overlap want lower colours (1 to 3) than thin lines.
- A surface lights nothing around it. Whenever something bright appears, add a
  `light` in its colour.

**How many particles.** The engine shows at most 16,384 at once in the whole
game. Alive at once from one layer are about `rate` × the longest `life`, plus
its bursts.

- A hit: a burst of 20 to 60 sparks. A cast: 50 to 150 a second. A large
  explosion: a few bursts of 100 to 400. A few thousand alive is the most that
  one effect should ever have; a layer above 6000 gets a warning.
- Prefer few large surfaces to many particles for anything big (a fireball is a
  `dome` or `sphere` with noise, not 2000 flames), and particles for what must be
  many small things.
- Long lives are what makes numbers large: smoke that lives 6 s at 30 a second
  is 180 alive.

**What is expensive.**

- Pixels, not counts: a `dome` or a cloud that fills the screen costs as much as
  thousands of sparks. Large `alpha` smoke particles close to the camera are the
  most expensive thing there is; keep them few (under 40 alive) and short.
- `distort` on any surface copies the picture of the scene once per frame
  while it is shown. Use it for moments (a shockwave of half a second), not for
  the whole length of a long effect.
- A light costs by the part of the screen inside its `radius`. One or two large
  lights per effect; let `intensity` fall to 0 rather than keeping a dim one.
- A shape itself is cheap: 30 surfaces are nothing. So are `dim` and `flash`:
  they cost nothing.

**What is drawn in front of what.**

- Everything here is drawn after the solid world, and solid things in front
  hide it.
- Surfaces, ribbons and particles are sorted from far to near, each surface as
  a whole by the place of its middle. The order of the layers in the file only
  decides between surfaces that are equally far.
- For `additive` the order makes no difference, so most effects need not care.
- For `"blend": "alpha"` it does: two alpha surfaces that reach into each other,
  or smoke particles inside a large dark dome, are only right from one side. Make
  the larger thing additive, or keep them apart.
- What bends (`distort`) bends the world behind it, with water and rain, but
  not other surfaces and particles; those are drawn on top, unbent.
- A flat surface exactly on the ground flickers against it. Lift it by 0.03 to
  0.1 m (`"offset": [0, 0.05, 0]`) or give it `softness`.

**What cannot be done** (do not try to fake it): a mesh as a surface, a beam
that bends, a picture sheet played as a film, shadows from these lights,
particles that collide or follow a moving point after they began, sound, marks
left on the ground.

## How it is played

- The game starts an effect by its id with its points, moves the points while
  it plays, and may stop it (it goes out softly within `fade_out`, particles
  live on) or cut it.
- Surfaces, lights, shake, the darkening and a flash follow from the time
  alone: the same time always gives the same picture, and the editor can show
  any moment.
- Particles begin at fixed moments, 120 in a second, whatever the frame rate,
  so a `rate` or a `burst` gives the same particles in every run. Which way each
  flies is random.
- While the game runs, a saved file is read again within half a second, and
  effects that are playing take it over.
