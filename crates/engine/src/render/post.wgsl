// The end of a frame: glow around what is very bright, then exposure and tone
// mapping. Compiled after `tone.wgsl`.

struct Settings {
    exposure: f32,
    // 1 if there is tone mapping.
    tone: f32,
    // Part of the bright light that is spread; 0 without bloom.
    intensity: f32,
    // Light as bright as this is spread entirely; 0: all light is.
    threshold: f32,
    // For dark tones at night: how much colour they lose, how much bluer they
    // get, and the brightness at which half of that is left.
    dark: vec4<f32>,
    // Light that fills the whole picture (`Context::flash_scene`): the colour
    // that the screen shows when it is all there, and how much of it, 0 to 1.
    flash: vec4<f32>,
}

// The number is replaced, and with 1 the type of the texture as well; see
// `reading_scene` in `targets.rs`.
const SCENE_SAMPLES: i32 = 4;

@group(0) @binding(0) var<uniform> settings: Settings;
// The scene as it was drawn, with all samples of each pixel.
@group(0) @binding(1) var scene: texture_multisampled_2d<f32>;
// A smaller picture of the bright light: the previous or the next one.
@group(0) @binding(2) var source: texture_2d<f32>;
@group(0) @binding(3) var smooth_sampler: sampler;

// A single glaring point must not fill the screen.
const BRIGHTEST_GLOW: f32 = 128.0;

struct Pixel {
    @builtin(position) at: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> Pixel {
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    return Pixel(vec4<f32>(x, y, 0.0, 1.0), vec2<f32>(x, -y) * 0.5 + 0.5);
}

fn largest(color: vec3<f32>) -> f32 {
    return max(color.r, max(color.g, color.b));
}

// The part of a colour that is spread. It begins softly at half the threshold.
fn bright_part(color: vec3<f32>) -> vec3<f32> {
    // Strong colours can have a negative part; see `film_light`.
    let light = clamp(color, vec3<f32>(0.0), vec3<f32>(BRIGHTEST_GLOW / settings.exposure));
    if settings.threshold <= 0.0 {
        return light;
    }
    let brightness = largest(light) * settings.exposure;
    return light * smoothstep(0.5, 1.0, brightness / settings.threshold);
}

// Half the size of the scene. Glaring points count less than their neighbours,
// or they would flicker while they move from pixel to pixel.
@fragment
fn fs_bright(in: Pixel) -> @location(0) vec4<f32> {
    let last = vec2<i32>(textureDimensions(scene)) - 1;
    let corner = vec2<i32>(in.at.xy) * 2;
    var sum = vec3<f32>(0.0);
    var weights = 0.0;
    for (var i = 0; i < 4; i++) {
        let pixel = min(corner + vec2<i32>(i & 1, i >> 1u), last);
        // One sample of each pixel, another one in each of the four: all of it gets
        // blurred, and reading 16 takes longer than the rest of the bloom.
        let light = bright_part(textureLoad(scene, pixel, i % SCENE_SAMPLES).rgb);
        let weight = 1.0 / (1.0 + largest(light) * settings.exposure);
        sum += light * weight;
        weights += weight;
    }
    return vec4<f32>(sum / weights, 1.0);
}

fn source_at(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(source, smooth_sampler, uv, 0.0).rgb;
}

// Half the size of the source. 13 reads that overlap (Jimenez 2014), so that
// nothing pulsates while it moves.
@fragment
fn fs_smaller(in: Pixel) -> @location(0) vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(source));
    let uv = in.uv;
    let middle = source_at(uv);
    let near = source_at(uv + t * vec2<f32>(-1.0, -1.0))
        + source_at(uv + t * vec2<f32>(1.0, -1.0))
        + source_at(uv + t * vec2<f32>(-1.0, 1.0))
        + source_at(uv + t * vec2<f32>(1.0, 1.0));
    let sides = source_at(uv + t * vec2<f32>(-2.0, 0.0))
        + source_at(uv + t * vec2<f32>(2.0, 0.0))
        + source_at(uv + t * vec2<f32>(0.0, -2.0))
        + source_at(uv + t * vec2<f32>(0.0, 2.0));
    let corners = source_at(uv + t * vec2<f32>(-2.0, -2.0))
        + source_at(uv + t * vec2<f32>(2.0, -2.0))
        + source_at(uv + t * vec2<f32>(-2.0, 2.0))
        + source_at(uv + t * vec2<f32>(2.0, 2.0));
    return vec4<f32>(middle * 0.125 + near * 0.125 + sides * 0.0625 + corners * 0.03125, 1.0);
}

// The source at twice its size, without showing its pixels.
fn larger(uv: vec2<f32>) -> vec3<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(source));
    let sides = source_at(uv + vec2<f32>(-t.x, 0.0))
        + source_at(uv + vec2<f32>(t.x, 0.0))
        + source_at(uv + vec2<f32>(0.0, -t.y))
        + source_at(uv + vec2<f32>(0.0, t.y));
    let corners = source_at(uv - t)
        + source_at(uv + t)
        + source_at(uv + vec2<f32>(-t.x, t.y))
        + source_at(uv + vec2<f32>(t.x, -t.y));
    return source_at(uv) * 0.25 + sides * 0.125 + corners * 0.0625;
}

// Blended with what is there already.
@fragment
fn fs_larger(in: Pixel) -> @location(0) vec4<f32> {
    return vec4<f32>(larger(in.uv), 1.0);
}

// A flash that fills the picture (`Context::flash_scene`) does two things. As
// light, before the film: the picture is exposed for so many times longer, so
// that what was bright burns out first and what was dark comes last, and a
// little light of the flash itself lies over it, for what is black and would
// stay black however long. Both grow without end towards an amount of 1.
const FLASH_GAIN: f32 = 8.0;
const FLASH_LIGHT: f32 = 0.03;

fn over_exposed(color: vec3<f32>, amount: f32) -> vec3<f32> {
    let more = amount * amount / (1.02 - amount);
    // Measured as the film sees it, so that it is the same at every exposure.
    let light = settings.flash.rgb * FLASH_LIGHT * more / settings.exposure;
    // Not cut off at 0: see `film`.
    return color * (1.0 + FLASH_GAIN * more) + light;
}

// And as a colour, after the film, which burns out to white and not to the
// colour of the flash: the part of the finished picture that is that colour.
// Next to nothing of it at first, where the light does the work, half of it at
// 0.63 and all of it at 1. Mixed as the eye sees it, not as light: a twentieth
// of white light over a dark picture would already be a grey veil.
fn covered(seen: vec3<f32>, amount: f32) -> vec3<f32> {
    let part = pow(smoothstep(0.1, 1.0, amount), 1.5);
    let shown = pow(seen, vec3<f32>(1.0 / 2.2));
    let flash = pow(settings.flash.rgb, vec3<f32>(1.0 / 2.2));
    return pow(mix(shown, flash, part), vec3<f32>(2.2));
}

// Eyes hardly see colours in the dark, red least of all, and what they see looks
// blue. What a lamp lights keeps its colours.
fn as_at_night(color: vec3<f32>) -> vec3<f32> {
    let light = max(color, vec3<f32>(0.0));
    let part = dot(light, vec3<f32>(0.2126, 0.7152, 0.0722)) * settings.exposure / settings.dark.z;
    let amount = 1.0 / (1.0 + part * part);
    let grey = dot(light, vec3<f32>(0.12, 0.70, 0.18));
    let pale = mix(color, vec3<f32>(grey), settings.dark.x * amount);
    return pale * mix(vec3<f32>(1.0), vec3<f32>(0.70, 0.98, 1.60), settings.dark.y * amount);
}

fn shown(light: vec3<f32>, glow: vec3<f32>) -> vec3<f32> {
    var color = light;
    if settings.intensity > 0.0 {
        // What is spread is missing where it came from.
        color += (glow - bright_part(light) * min(settings.intensity, 1.0));
    }
    let flash = settings.flash.a;
    if flash > 0.0 {
        color = over_exposed(color, flash);
    }
    if settings.dark.x + settings.dark.y > 0.0 {
        color = as_at_night(color);
    }
    var seen = saturate(color);
    if settings.tone != 0.0 {
        seen = film(color, settings.exposure);
    }
    if flash > 0.0 {
        seen = covered(seen, flash);
    }
    return seen;
}

// The samples of a pixel are averaged as they are seen, not as light: next to a
// lamp or the sky, the average of the light would be nearly as bright as the
// lamp, and the edge would have steps.
@fragment
fn fs_finish(in: Pixel) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(in.at.xy);
    var glow = vec3<f32>(0.0);
    if settings.intensity > 0.0 {
        glow = larger(in.uv) * settings.intensity;
    }
    // With fewer samples they are read more than once, which gives the same average.
    let first = textureLoad(scene, pixel, 0).rgb;
    let second = textureLoad(scene, pixel, 1 % SCENE_SAMPLES).rgb;
    let third = textureLoad(scene, pixel, 2 % SCENE_SAMPLES).rgb;
    let fourth = textureLoad(scene, pixel, 3 % SCENE_SAMPLES).rgb;
    let color = shown(first, glow);
    // Everywhere but at edges they are the same.
    if all(first == second) && all(first == third) && all(first == fourth) {
        return vec4<f32>(color, 1.0);
    }
    let sum = color + shown(second, glow) + shown(third, glow) + shown(fourth, glow);
    return vec4<f32>(sum * 0.25, 1.0);
}
