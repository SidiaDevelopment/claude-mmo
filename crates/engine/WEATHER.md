# Weather

Rain, wet ground, puddles, lightning, and a darkness by day. Code:
`src/weather.rs`, `src/render/rain.rs`, `src/render/rain.wgsl` (drops,
splashes, bolts) and `src/render/wet.wgsl` (what is wet). Which weather it is,
when it changes and what it sounds like is the business of the game: here it
is `client/src/weather/`.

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
    lightning: Some(Lightning { place, light: 0.7, color: Lightning::WHITE, bolt: Some(seed) }),
    sea_state: Some(0.6),           // wins over that of `set_water`
    time: None,                     // stands still for pictures
});
```

`Weather::default()` is none, costs nothing and draws nothing. Sun, sky, clouds
and fog are not changed by it, except for `gloom`: for an overcast sky the game
sets `Sky::brightness`, the clouds and `Context::set_light_levels` as well; see
"For the weather" in `LIGHTS.md`.

## Parts

- **Rain** is a set of layers of drops around the camera, without any state on
  the processor: a drop is a function of its number and the time. It takes its
  brightness from the ambient light and the flash, so it is dark at night. It
  does not take light from lanterns.
- **RainCover** is a grid of heights seen from above (0.4 m in the game). No drop
  and no splash is drawn below it. Nothing in it means flat ground.
- **Wet surfaces** are darker and shinier; level ones get puddles with rings
  while it rains. This does not know the cover: ground under a roof gets wet too.
- **Lightning** replaces the sun or moon as the light with shadows for as long as
  it is brighter, adds light from the whole sky, which does not get to where the
  sky is hidden, and lights clouds and haze around its place. `bolt` draws the bolt itself, the same one
  for the same number.
- **Sea state**: `Context::set_water` takes it from here, so that waves and what
  floats on them agree. Set the weather first.

## Cost

2560x1440 on an RTX 3090, town, fastest tenth of the frames, in milliseconds. Other
programs used the card during these runs, so take 0.05 ms either way:

| | whole picture | drops and splashes |
|---|---|---|
| before there was weather | 2.64 to 2.67 | - |
| fair | 2.58 to 2.60 | - |
| heavy rain, detail Off (only wet) | 3.00 | - |
| heavy rain, Low / Medium / High | 3.05 / 2.98 / 3.06 | 0.03 / 0.07 / 0.12 |
| thunderstorm, Medium | 3.46 | 0.08 |

What heavy rain adds is about 0.35 to 0.45 ms: closed clouds, wet surfaces, and the lanterns
that are lit, more than the drops. In a storm another 0.25 ms is the
water, which is then drawn from the town square and otherwise is not.
