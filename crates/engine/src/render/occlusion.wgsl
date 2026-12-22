// Ground truth ambient occlusion (Jimenez et al. 2016): in a few planes through
// the line of sight, search the horizon to both sides and integrate the light
// that comes in between.

struct Params {
    tan: vec2<f32>,
    size: vec2<f32>,
    near: f32,
    far: f32,
    radius: f32,
    strength: f32,
    largest_reach: f32,
    step: u32,
    slices: u32,
    samples: u32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var depth: texture_depth_2d;
@group(0) @binding(2) var noisy: texture_2d<f32>;

const PI: f32 = 3.14159265;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

fn depth_at(pixel: vec2<i32>) -> f32 {
    return textureLoad(depth, clamp(pixel, vec2<i32>(0), vec2<i32>(params.size) - 1), 0);
}

// Metres along the line of sight's axis.
fn distance_of(d: f32) -> f32 {
    return params.near * params.far / (params.far - d * (params.far - params.near));
}

// Seen from the camera: x right, y up, z towards the viewer.
fn position_at(pixel: vec2<i32>) -> vec3<f32> {
    let inside = clamp(pixel, vec2<i32>(0), vec2<i32>(params.size) - 1);
    let z = distance_of(textureLoad(depth, inside, 0));
    let ndc = (vec2<f32>(inside) + 0.5) / params.size * 2.0 - 1.0;
    return vec3<f32>(ndc.x * params.tan.x * z, -ndc.y * params.tan.y * z, -z);
}

fn is_inside(pixel: vec2<i32>) -> bool {
    return all(pixel >= vec2<i32>(0)) && all(pixel < vec2<i32>(params.size));
}

// The surface's direction along a screen axis. Of the two neighbours the one
// at a more similar depth is on the same surface.
fn along(pixel: vec2<i32>, p: vec3<f32>, axis: vec2<i32>) -> vec3<f32> {
    let after = position_at(pixel + axis) - p;
    let before = p - position_at(pixel - axis);
    if !is_inside(pixel + axis) {
        return before;
    }
    if !is_inside(pixel - axis) {
        return after;
    }
    return select(before, after, abs(after.z) < abs(before.z));
}

fn normal_at(pixel: vec2<i32>, p: vec3<f32>) -> vec3<f32> {
    let x = along(pixel, p, vec2<i32>(1, 0));
    let y = along(pixel, p, vec2<i32>(0, -1));
    return normalize(cross(x, y));
}

// Every square of 4x4 pixels holds each of 16 values once, so that averaging
// over any such square removes the pattern.
fn pattern(pixel: vec2<u32>) -> f32 {
    let x = pixel.x & 3u;
    let y = pixel.y & 3u;
    let a = x ^ y;
    let bayer = ((a & 1u) << 3u) | ((y & 1u) << 2u) | (a & 2u) | ((y & 2u) >> 1u);
    return (f32(bayer) + 0.5) / 16.0;
}

// How high the surface at a pixel rises above the one at `p`, as the cosine of
// the angle to the line of sight. What is farther away counts less.
fn horizon_at(
    source: vec2<i32>,
    p: vec3<f32>,
    view: vec3<f32>,
    radius: f32,
    lowest: f32,
) -> f32 {
    if !is_inside(source) {
        return lowest;
    }
    let to = position_at(source) - p;
    let length_squared = max(dot(to, to), 1e-8);
    let fading = saturate(1.0 - length_squared / (radius * radius));
    return mix(lowest, dot(to, view) * inverseSqrt(length_squared), fading);
}

@fragment
fn fs_occlusion(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let cell = vec2<u32>(at.xy);
    let pixel = vec2<i32>(cell * params.step + params.step / 2u);
    if depth_at(pixel) >= 1.0 {
        return vec4<f32>(1.0);
    }
    let p = position_at(pixel);
    let pixels_per_metre = params.size.y * 0.5 / params.tan.y / -p.z;
    let reach = min(params.radius * pixels_per_metre, params.largest_reach * params.size.y);
    // Too far away to be seen.
    let visible = smoothstep(2.0, 8.0, reach);
    if visible <= 0.0 {
        return vec4<f32>(1.0);
    }
    let radius = reach / pixels_per_metre;
    let view = normalize(-p);
    let normal = normal_at(pixel, p);
    let turn = pattern(cell);
    let shift = pattern(cell.yx + vec2<u32>(1u, 2u));

    var light = 0.0;
    for (var slice = 0u; slice < params.slices; slice++) {
        let angle = (f32(slice) + turn) * PI / f32(params.slices);
        let direction = vec2<f32>(cos(angle), sin(angle));
        let across = vec3<f32>(direction, 0.0);
        let level = across - dot(across, view) * view;
        let axis = normalize(cross(level, view));
        let flat_normal = normal - axis * dot(normal, axis);
        let share = max(length(flat_normal), 1e-4);
        let cos_n = clamp(dot(flat_normal, view) / share, -1.0, 1.0);
        let n = sign(dot(level, flat_normal)) * acos(cos_n);

        // The surface itself is the lowest horizon there can be.
        let lowest = vec2<f32>(cos(n + PI * 0.5), cos(n - PI * 0.5));
        var horizon = lowest;
        for (var i = 0u; i < params.samples; i++) {
            let part = (f32(i) + shift) / f32(params.samples);
            let offset = vec2<f32>(direction.x, -direction.y) * (1.0 + part * part * reach);
            let source = vec2<i32>(round(offset));
            // Not a loop over the components of `horizon`: the shader compiler
            // of Direct3D 12 refuses to write to a component by its number.
            horizon.x = max(horizon.x, horizon_at(pixel + source, p, view, radius, lowest.x));
            horizon.y = max(horizon.y, horizon_at(pixel - source, p, view, radius, lowest.y));
        }
        let h0 = n + clamp(-acos(clamp(horizon.y, -1.0, 1.0)) - n, -PI * 0.5, PI * 0.5);
        let h1 = n + clamp(acos(clamp(horizon.x, -1.0, 1.0)) - n, -PI * 0.5, PI * 0.5);
        let a0 = cos_n + 2.0 * h0 * sin(n) - cos(2.0 * h0 - n);
        let a1 = cos_n + 2.0 * h1 * sin(n) - cos(2.0 * h1 - n);
        light += share * (a0 + a1) * 0.25;
    }
    light = pow(saturate(light / f32(params.slices)), params.strength);
    return vec4<f32>(mix(1.0, light, visible));
}

// Averages 4x4 results that lie on the same surface as the pixel.
@fragment
fn fs_smooth(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(at.xy);
    let d = depth_at(pixel);
    if d >= 1.0 {
        return vec4<f32>(1.0);
    }
    // On a flat surface the stored depth changes evenly across the screen.
    let slope = vec2<f32>(
        slope_along(pixel, d, vec2<i32>(1, 0)),
        slope_along(pixel, d, vec2<i32>(0, 1)),
    );
    let z = distance_of(d);
    // Metres for a difference in stored depth.
    let metres = z * z * (params.far - params.near) / (params.near * params.far);
    let tolerance = params.radius * 0.12 + z * 0.002;

    let step = i32(params.step);
    let last = vec2<i32>(textureDimensions(noisy)) - 1;
    let first = (pixel - step / 2) / step - vec2<i32>(2 / step);
    var sum = 0.0;
    var weights = 0.0;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let cell = clamp(first + vec2<i32>(x, y), vec2<i32>(0), last);
            let source = cell * step + step / 2;
            let expected = d + dot(slope, vec2<f32>(source - pixel));
            let apart = abs(depth_at(source) - expected) * metres;
            let weight = saturate(1.0 - apart / tolerance) + 1e-4;
            sum += textureLoad(noisy, cell, 0).r * weight;
            weights += weight;
        }
    }
    return vec4<f32>(sum / weights);
}

fn slope_along(pixel: vec2<i32>, here: f32, axis: vec2<i32>) -> f32 {
    let after = depth_at(pixel + axis) - here;
    let before = here - depth_at(pixel - axis);
    if !is_inside(pixel + axis) {
        return before;
    }
    if !is_inside(pixel - axis) {
        return after;
    }
    return select(before, after, abs(after) < abs(before));
}
