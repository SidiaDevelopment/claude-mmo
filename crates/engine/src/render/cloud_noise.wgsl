// Fills the two pictures with three dimensions that clouds are made of. Both
// repeat at their edges. The number of the instance is the slice.

struct SliceOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) @interpolate(flat) slice: u32,
}

@vertex
fn vs_slice(
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) slice: u32,
) -> SliceOutput {
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    return SliceOutput(vec4<f32>(x, y, 0.0, 1.0), slice);
}

// Jarzynski and Olano 2020.
fn random3(cell: vec3<i32>) -> vec3<f32> {
    var v = vec3<u32>(cell) * 1664525u + 1013904223u;
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v ^= v >> vec3<u32>(16u);
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    return vec3<f32>(v >> vec3<u32>(8u)) / 16777216.0;
}

// The remainder is positive for all numbers from -count up.
fn wrapped(cell: vec3<i32>, count: i32, seed: i32) -> vec3<i32> {
    return (cell + count) % count + seed;
}

// 1 in the middle of round lumps, 0 far from any. `count`: of cells along a side.
fn lumps(at: vec3<f32>, count: i32, seed: i32) -> f32 {
    let p = at * f32(count);
    let cell = vec3<i32>(floor(p));
    let part = fract(p);
    var nearest = 1.0;
    for (var x = -1; x <= 1; x++) {
        for (var y = -1; y <= 1; y++) {
            for (var z = -1; z <= 1; z++) {
                let step = vec3<i32>(x, y, z);
                let away = vec3<f32>(step) + random3(wrapped(cell + step, count, seed)) - part;
                nearest = min(nearest, dot(away, away));
            }
        }
    }
    return 1.0 - sqrt(nearest);
}

fn slope_at(cell: vec3<i32>, away: vec3<f32>) -> f32 {
    return dot(random3(cell) * 2.0 - 1.0, away);
}

// Perlin noise, about -1 to 1.
fn waves(at: vec3<f32>, count: i32, seed: i32) -> f32 {
    let p = at * f32(count);
    let cell = vec3<i32>(floor(p));
    let f = fract(p);
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    var sum = 0.0;
    for (var i = 0; i < 8; i++) {
        let corner = vec3<i32>(i & 1, (i >> 1u) & 1, i >> 2u);
        let c = vec3<f32>(corner);
        let weight = mix(1.0 - u, u, c);
        let slope = slope_at(wrapped(cell + corner, count, seed), f - c);
        sum += slope * weight.x * weight.y * weight.z;
    }
    return sum;
}

fn stretch(value: f32, low: f32, high: f32, to_low: f32, to_high: f32) -> f32 {
    return to_low + (value - low) / (high - low) * (to_high - to_low);
}

override SIDE: f32 = 128.0;

// Large connected shapes made of round lumps (Schneider 2015).
@fragment
fn fs_shape(in: SliceOutput) -> @location(0) vec4<f32> {
    let at = vec3<f32>(in.clip_position.xy, f32(in.slice) + 0.5) / SIDE;
    var smooth_part = 0.0;
    var strength = 0.6;
    for (var i = 0; i < 4; i++) {
        smooth_part += waves(at, 3 << u32(i), 100 * i) * strength;
        strength *= 0.5;
    }
    let connected = saturate(smooth_part * 0.75 + 0.55);
    let large = lumps(at, 4, 500) * 0.65 + lumps(at, 9, 600) * 0.35;
    let small = lumps(at, 9, 700) * 0.6 + lumps(at, 18, 800) * 0.28 + lumps(at, 36, 900) * 0.12;
    let both = stretch(connected, 0.0, 1.0, saturate(large), 1.0);
    let frayed = stretch(both, small - 1.0, 1.0, 0.0, 1.0);
    // 98 of 100 values are between these.
    return vec4<f32>(saturate(stretch(frayed, 0.69, 0.95, 0.0, 1.0)), 0.0, 0.0, 1.0);
}

// What frays the edges.
@fragment
fn fs_detail(in: SliceOutput) -> @location(0) vec4<f32> {
    let at = vec3<f32>(in.clip_position.xy, f32(in.slice) + 0.5) / SIDE;
    let all = lumps(at, 4, 100) * 0.55 + lumps(at, 8, 200) * 0.3 + lumps(at, 16, 300) * 0.15;
    return vec4<f32>(saturate(stretch(all, 0.25, 0.74, 0.0, 1.0)), 0.0, 0.0, 1.0);
}
