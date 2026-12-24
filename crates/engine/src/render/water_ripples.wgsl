// What is smaller than the waves: ripples, and gusts that roughen them. For the water
// itself and for the light below it (`water_light.wgsl`), which have the same numbers for
// these bindings. Behind `water_model.wgsl`.

struct WaterSettings {
    // Light that a metre of water takes away; slope of the ripples.
    absorption: vec4<f32>,
    // Colour of deep water; how much foam there is.
    deep: vec4<f32>,
    // How much a crest has to be squeezed together to break, 1 / until it is all
    // foam, how much of it is seen.
    crests: vec4<f32>,
    // Where the three layers of ripples have moved to; which way waves go.
    drift: array<vec4<f32>, 2>,
    // Where the large and the smaller gusts have moved to.
    gusts: vec4<f32>,
    // Where the two nets of light below shallow water have moved to; the first one is
    // also a layer of ripples on streams.
    nets: vec4<f32>,
    // How far sunlight goes sideways for each metre that it goes down in the water, along
    // x and z.
    lean: vec4<f32>,
    // Short waves that cross each other: direction times 2 pi / length, height, angle at
    // this moment.
    crossing: array<vec4<f32>, 12>,
}

@group(1) @binding(0) var<uniform> settings: WaterSettings;
// Slope of ripples along x and z (in 1 / 8, 0.5 is level), a web of light, and the
// square of the slope (in 1 / 32).
@group(1) @binding(3) var pattern: texture_2d<f32>;
@group(1) @binding(4) var pattern_sampler: sampler;
// A film of foam: its height, evenly spread from 0 to 1, the slope of that (in
// 1 / 128, 0.5 is level), thick and thin places. See `foam_pattern.rs`.
@group(1) @binding(6) var foam_film: texture_2d<f32>;

fn turned(v: vec2<f32>, c: f32, s: f32) -> vec2<f32> {
    return vec2<f32>(v.x * c - v.y * s, v.x * s + v.y * c);
}

// What the wind does to open water. Calm seas are never the same everywhere: gusts
// roughen some places, others lie there like oil.
struct Gusts {
    // 0: a slick; 1: in a gust.
    rough: f32,
    // Clearer or darker water, 0 to 1.
    tint: f32,
}

// Large and smaller clouds. Read at the corners of the net: they are wide and soft,
// and in every pixel they would cost as much as all the waves.
fn gusts_at(rest: vec2<f32>, spacing: f32) -> Gusts {
    let level = log2(spacing * f32(textureDimensions(foam_film).x));
    let wide = textureSampleLevel(foam_film, pattern_sampler, rest / 430.0 + settings.gusts.xy,
        level - log2(430.0)).a;
    let narrow = textureSampleLevel(foam_film, pattern_sampler,
        turned(rest, 0.8253, 0.5646) / 83.0 + settings.gusts.zw, level - log2(83.0)).a;
    return Gusts(
        smoothstep(0.32, 0.68, wide * 0.45 + narrow * 0.55),
        saturate(0.5 + 0.9 * (narrow - wide)),
    );
}

// How rough the ripples are at a place. `open`: 1 in open water, 0 at the shore, which has
// no gusts.
fn ripples_at(rest: vec2<f32>, depth: f32, rough: f32, open: f32) -> f32 {
    // Quiet water where it is only a film.
    var windy = mix(0.2, 1.8, rough);
    if open < 1.0 {
        windy = mix(0.55 + 0.75 * water_noise(rest / 37.0, 7u), windy, open);
    }
    return settings.absorption.w * windy * (0.25 + 0.75 * smoothstep(-0.05, 0.6, depth));
}

// Metres that a slope of 1 moves light aside on the ground, for the depth of the water. In
// shallow water more than in nature, and in deep water less: the net should be sharp in all
// of it.
fn bends(depth: f32) -> f32 {
    return 1.8 * (1.0 - exp(-3.2 * depth));
}

// How deep the ground is for the rays in `water_light.wgsl`. Where it is too deep to be seen
// there may still be posts and hulls.
fn lit_depth(depth: f32) -> f32 {
    return mix(max(depth, 0.0), 1.5, smoothstep(4.0, 6.0, depth));
}

// 1 in open water.
fn openness(depth: f32) -> f32 {
    return smoothstep(1.7, 3.8, depth);
}
