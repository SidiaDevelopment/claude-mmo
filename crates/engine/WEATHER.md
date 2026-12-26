# Weather

Rain, wet ground, puddles, lightning, and a darkness by day. Code:
`src/weather.rs`, `src/render/rain.rs`, `src/render/rain.wgsl` (drops,
splashes, bolts) and `src/render/wet.wgsl` (what is wet). Which weather it is,
when it changes and what it sounds like is the business of the game: here it
is `crates/scenery/src/weather/`.

## Use

```rust
// Every frame, before the water is drawn, whose waves follow.
ctx.set_weather(Weather {
    rain: 0.8,                      // 0 to 1
    quality: RainQuality::Medium,
    wind: Vec2::new(4.0, 1.0),      // metres per second; drops slant with it
    wetness: 1.0,                   // 0 dry to 1 with puddles
    gloom: 0.6,                     // sky and fog lose their colour
    cover: Some(cover.clone()),     // roofs, see below
    lightning: Some(Lightning { place, light: 0.7, color: Lightning::WHITE,
        bolt: Some(seed), channel: 1.0, branches: 0.5 }),
    distant: None,                  // rain that is seen from afar: where, how far, how much
    sea_state: Some(0.6),           // wins over that of `set_water`
    time: None,                     // stands still for pictures
});
```

`Weather::default()` is none, costs nothing and draws nothing. Sun, sky, clouds
and fog are not changed by it, except for `gloom`: for an overcast sky the game
sets `Sky::brightness`, the clouds and `Context::set_light_levels` as well; see
"For the weather" in `LIGHTS.md`.

## Parts

- **Near rain** is three boxes of drops around the camera (5, 11 and 23 m) that stand
  still in the world, without any state on the processor: a drop is a function of its
  number and the time. A drop is a smear as long as it falls in 1/60 s (13 cm), and
  leans when the camera moves. Those near the eye are wide, soft and nearly
  transparent; one that is thinner than a pixel gets paler instead of thinner. It is
  as bright as the ambient light, the sun behind it, lamps near by and a flash make
  it, so it is dark at night.
- **Far rain** is too small to be seen as single drops. Up to three cylinders ("veils",
  at 44, 25 and, with High, 14 m) show a texture of blurred drops in uneven sheets, which fall
  and drift with the wind; things in front of them hide them. The distance itself
  goes grey by the fog, which the game sets. `distant` draws grey shafts below clouds
  that are kilometres away.
- **RainCover** is a grid of heights seen from above (0.4 m in the game). No drop
  and no splash is drawn below it. Nothing in it means flat ground: give it the
  height of the terrain with `with_ground`, and say with `with_hard_ground` where stone
  or water is, for only there are rings around splashes.
- **Splashes** are a ring on the ground and a few droplets that jump up, at most 12 m
  away.
- **Wet surfaces** are darker and shinier; hard, level ground (stones and earth of the
  layered ground, not grass, sand or wood) gets puddles in its hollows, first in the joints
  between stones, with rings while it rains. They show sky and lamps, not the things
  around them; near the horizon they are darkened as if trees stood there. This does not know the cover: ground under a roof gets wet too.
- **Lightning** replaces the sun or moon as the light with shadows for as long as
  it is brighter, adds light from the whole sky, which does not get to where the
  sky is hidden, and lights clouds and haze around its place. `bolt` draws the bolt itself,
  the same one for the same number: one channel from the clouds to the ground with four thin
  branches from its lower part. `channel` is how bright it is now and `branches` how
  bright those are compared with it, so that it can flicker while `light`, which
  changes the whole picture, comes and goes only once. Never let `light` flicker:
  more than three flashes a second can cause seizures.
- **A front**, a line at which one sky becomes another, is a part of the clouds: see
  `Clouds::front` in `SKY.md`.
- **Sea state**: `Context::set_water` takes it from here, so that waves and what
  floats on them agree. Set the weather first.

## Cost

2560x1440 on an RTX 3090, town, fastest tenth of the frames, in milliseconds; from one
run to the next they differ by up to 0.05:

| | whole picture | drops, veils and splashes |
|---|---|---|
| fair | 2.56 | - |
| heavy rain, detail Off (only wet) | 2.89 | - |
| heavy rain, Low / Medium / High | 2.95 / 3.02 / 3.13 | 0.05 / 0.11 / 0.20 |
| rain, Medium | 3.05 | 0.09 |
| thunderstorm, Medium | 3.38 | 0.12 |

What heavy rain adds is mostly closed clouds, wet surfaces and the lanterns that are
lit, more than the drops. In a storm another 0.25 ms is the water, which is then drawn
from the town square and otherwise is not. The veils cost most of what the rain does:
Low has one, Medium two, High three.
