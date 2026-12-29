// Makes the finished scene as large as the frame, when it was drawn smaller. Compiled
// after `cloud_sharp.wgsl`. What it reads and writes are the numbers of the frame, as
// the eye sees them, and not light: next to a lamp, light would leave dark seams.

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var smoothly: sampler;

struct Place {
    @builtin(position) at: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_upscale(@builtin(vertex_index) index: u32) -> Place {
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    return Place(vec4<f32>(x, y, 0.0, 1.0), vec2<f32>(x, -y) * 0.5 + 0.5);
}

@fragment
fn fs_upscale(in: Place) -> @location(0) vec4<f32> {
    let sharp = sharp_read(picture, smoothly, in.uv).rgb;
    // The sharp read goes beyond both sides of an edge, which would be a bright and a
    // dark line along every roof. Nothing leaves the range of the four pixels around.
    let size = vec2<i32>(textureDimensions(picture));
    let corner = vec2<i32>(floor(in.uv * vec2<f32>(size) - 0.5));
    let low = clamp(corner, vec2<i32>(0), size - 1);
    let high = clamp(corner + 1, vec2<i32>(0), size - 1);
    let a = textureLoad(picture, low, 0).rgb;
    let b = textureLoad(picture, vec2<i32>(high.x, low.y), 0).rgb;
    let c = textureLoad(picture, vec2<i32>(low.x, high.y), 0).rgb;
    let d = textureLoad(picture, high, 0).rgb;
    let darkest = min(min(a, b), min(c, d));
    let brightest = max(max(a, b), max(c, d));
    return vec4<f32>(clamp(sharp, darkest, brightest), 1.0);
}
