# Particles

Smoke, dust, fire, sparks and magic: squares with a soft picture that face the
camera. To see them: `cargo run -p engine --example demo -- --glow --emissive 5
--bloom 0.2`, and for what spells use of them `-- --vfx --bloom 0.25`. Circles,
beams, domes and trails are surfaces: `EFFECTS.md`.

## Use

```rust
// Runs until the Emitter is dropped. Keep it.
let chimney = ctx.create_emitter(&ParticleStyle::smoke(), Mat4::from_translation(top));

// Held in a hand: every frame.
ctx.place_emitter(&torch, character * hand);
ctx.set_emitting(&torch, burning);

// Once, when something is hit.
ctx.burst(&ParticleStyle::sparks(), Mat4::from_translation(hit), 40);

ctx.clear_particles();              // another scene
ctx.set_particle_time(Some(12.5));  // scripted runs: always the same picture
```

The matrix says where the emitter is and what is up for it (its Y axis).
Particles do not follow a moving emitter; they are left behind as a trail. After
`drop(emitter)` the last ones live on to their end.

## Styles

Take the closest one and change it:
`ParticleStyle { rate: 80.0, ..ParticleStyle::fire() }`.

| | For | Particles alive |
|---|---|---|
| `smoke()` | a chimney | 60 |
| `fire()` | a torch; a campfire: `rate` 90, `size` [0.7, 0.25], `area` Disc(0.25) | 35 |
| `dust()` | steps, a cart; a landing: burst of 10 to 20 | 35 |
| `sparks()` | a hit: burst of 20 to 60 | - |
| `magic(color)` | a circle on the ground; a portal: `area` Gate(1.0), `swirl` 0 | 60 |

- `color` has three values, for the beginning, the middle and the end. The alpha
  is how much is seen; let it end at 0.
- **Bright** (`ParticleBlend::Additive`, `lit` 0): colours of 4 to 16 glow with
  `Context::set_bloom`. `set_emissive_strength` does not change particles.
- **Smoke and dust** (`Alpha`, `lit` 1): the colour is that of the smoke in white
  light. Sun and sky light it, also a calculated one
  (`SKY.md`), and local lights (`LIGHTS.md`); it does not notice shadows.
- `wind` carries only what has `drag`. The wind of the grass is not used; set it
  here if they should agree.
- `softness`: metres over which a particle fades in front of the ground or a wall.
  0.3 to 0.5 for clouds, 0 for sparks.
- `started`: a new emitter looks as if it had been on for a while. `false` for a
  spell that begins.

Nothing collides: particles go through the ground and are then hidden by it.

## For spells

| Field | |
|---|---|
| `sprite` | `Dot`, `Smoke`, `Flame`, `Spark`, `Star`, and `Ring` (a thin circle: let `size` grow), `Shard` (a sharp splinter, two kinds: with `spin` or `stretch`), `Flare` (a point with long thin rays) |
| `area` | where they begin: `Point`, `Ball(r)`, `Disc(r)`, `Ring(r)`, `Gate(r)`, and `Shell(r)`, the surface of a ball |
| `radial` | metres per second away from the middle of the emitter, along the line from there to where the particle began; negative is towards it. It adds to `direction` and `speed`. From a `Point` the way is a random one: an even burst to all sides |
| `gather` | 0 to 1: the part of the way to the middle of the emitter that a particle has gone by the end of its life, slowly at first and then faster. It is applied last, so with 1 they all end in the middle whatever else moves them |
| `size_middle` | the diameter half way through their life, for what swells and shrinks: `size: [0.3, 0.3], size_middle: Some(2.5)` |

- **Light that is drawn in**: `area: Shell(1.7)`, `gather: 1.0`, `speed: 0.0..0.0`,
  `sprite: Spark` with `stretch: 0.06`; a little `swirl` makes it a spiral. The
  middle is where the emitter was when the particle began.
- **An explosion**: a burst with `area: Shell(0.3)` and `radial: 4.0..9.0`, with
  `drag: 2.0` so that it slows down.
- `stretch` shows the way that a particle really goes, with `gather` too.
- Styles that do not use `radial` fly exactly as they did before it existed.

## How it works

- A particle keeps how it began; its place follows from its age. The picture does
  not depend on the frame rate, and a long frame does no harm.
- The main thread calculates all particles once for each frame, leaves out what is
  not in view, sorts the rest from far to near and uploads them (64 bytes each).
  One draw call for everything; additive and other ones may lie in between each
  other. With surfaces of `EFFECTS.md` in the frame, the particles are drawn in
  as many parts as it takes to put each surface between those behind it and those
  in front of it.
- They are blended into the multisampled scene before bloom and tone mapping. The
  fade reads the scene's own depth, so it includes grass.
- At most `MAX_PARTICLES` (16,384) are alive; further ones are not begun. A few
  thousand is a sensible amount, also for one large explosion. **What is close costs most**: a few clouds that
  fill the screen cost more than thousands of sparks.
- Without particles there is no pass, and nothing is uploaded.

## Cost

RTX 3090, other programs running, short samples, so only roughly. Clouds 0.6 to
1.2 m wide on a disc of 18 m, 9.5 m from the camera; 80 % of them in view.

| | 1280x720 | 2560x1440 |
|---|---|---|
| 1,000 particles, graphics card | 0.05 ms | 0.13 ms |
| 5,000 particles, graphics card | 0.23 ms | 0.65 ms |
| 1,000 particles, main thread | + 0.15 ms | + 0.15 ms |
| 5,000 particles, main thread | + 0.5 to 0.8 ms | + 0.5 ms |
