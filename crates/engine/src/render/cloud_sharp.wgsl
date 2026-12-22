// Reading between the pixels of the picture of the clouds.

// Of the four pixels around a place, along each axis (Catmull and Rom): it stays as
// sharp as they are. The two in the middle are read at once.
struct Sharp {
    before: vec2<f32>,
    middle: vec2<f32>,
    after: vec2<f32>,
    weight_before: vec2<f32>,
    weight_middle: vec2<f32>,
    weight_after: vec2<f32>,
}

fn sharp_at(uv: vec2<f32>, size: vec2<f32>) -> Sharp {
    let at = uv * size;
    let base = floor(at - 0.5) + 0.5;
    let f = at - base;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (1.5 * f - 2.5);
    let w3 = f * f * (0.5 * f - 0.5);
    let w2 = 1.0 - w0 - w1 - w3;
    let both = w1 + w2;
    return Sharp((base - 1.0) / size, (base + w2 / both) / size, (base + 2.0) / size, w0, both, w3);
}

// Without the corners, which weigh next to nothing.
fn sharp_read(picture: texture_2d<f32>, how: sampler, uv: vec2<f32>) -> vec4<f32> {
    let s = sharp_at(uv, vec2<f32>(textureDimensions(picture)));
    let a = s.weight_middle.x * s.weight_before.y;
    let b = s.weight_before.x * s.weight_middle.y;
    let c = s.weight_middle.x * s.weight_middle.y;
    let d = s.weight_after.x * s.weight_middle.y;
    let e = s.weight_middle.x * s.weight_after.y;
    let sum = textureSampleLevel(picture, how, vec2<f32>(s.middle.x, s.before.y), 0.0) * a
        + textureSampleLevel(picture, how, vec2<f32>(s.before.x, s.middle.y), 0.0) * b
        + textureSampleLevel(picture, how, s.middle, 0.0) * c
        + textureSampleLevel(picture, how, vec2<f32>(s.after.x, s.middle.y), 0.0) * d
        + textureSampleLevel(picture, how, vec2<f32>(s.middle.x, s.after.y), 0.0) * e;
    let read = max(sum / (a + b + c + d + e), vec4<f32>(0.0));
    return vec4<f32>(read.rgb, min(read.a, 1.0));
}
