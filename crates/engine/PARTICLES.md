# Particles

Smoke, dust, fire, sparks and magic: squares with a soft picture that face the
camera. To see them: `cargo run -p engine --example demo -- --glow --emissive 5
--bloom 0.2`.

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

## How it works

- A particle keeps how it began; its place follows from its age. The picture does
  not depend on the frame rate, and a long frame does no harm.
- The main thread calculates all particles once for each frame, leaves out what is
  not in view, sorts the rest from far to near and uploads them (64 bytes each).
  One draw call for everything; additive and other ones may lie in between each
  other.
- They are blended into the multisampled scene before bloom and tone mapping. The
  fade reads the scene's own depth, so it includes grass.
- At most `MAX_PARTICLES` (16,384) are alive; further ones are not begun. A few
  thousand is a sensible amount. **What is close costs most**: a few clouds that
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
