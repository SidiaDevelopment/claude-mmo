// Draws the surroundings into the sides of a small cube, more blurred in each
// smaller version: what surfaces of a certain roughness reflect. After
// `common.wgsl` and `sky.wgsl`. Which side and which version is said by the
// number of the instance.

struct CubeOutput {
    @builtin(position) clip_position: vec4<f32>,
    // To the right and down.
    @location(0) place: vec2<f32>,
    @location(1) @interpolate(flat) index: u32,
}

// With 256, rough metal has patches while the sun is low. All of them cost 0.28 ms
// on an RTX 3090 (64: 0.08 ms), only when the sky has changed.
const SAMPLES: u32 = 512u;

override LAST_LEVEL: f32 = 4.0;

@vertex
fn vs_cube(
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) instance: u32,
) -> CubeOutput {
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    return CubeOutput(vec4<f32>(x, y, 0.0, 1.0), vec2<f32>(x, -y), instance);
}

fn direction_at(side: u32, p: vec2<f32>) -> vec3<f32> {
    switch side {
        case 0u: { return vec3<f32>(1.0, -p.y, -p.x); }
        case 1u: { return vec3<f32>(-1.0, -p.y, p.x); }
        case 2u: { return vec3<f32>(p.x, 1.0, p.y); }
        case 3u: { return vec3<f32>(p.x, -1.0, -p.y); }
        case 4u: { return vec3<f32>(p.x, -p.y, 1.0); }
        default: { return vec3<f32>(-p.x, -p.y, -1.0); }
    }
}

@fragment
fn fs_cube(in: CubeOutput) -> @location(0) vec4<f32> {
    let normal = normalize(direction_at(in.index % 6u, in.place));
    let roughness = f32(in.index / 6u) / LAST_LEVEL;
    if roughness == 0.0 {
        return vec4<f32>(surroundings_at(normal), 1.0);
    }
    // Karis 2013: directions as they are common for this roughness, looked at
    // from straight above.
    let a = roughness * roughness;
    let helper = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(normal.z) < 0.9);
    let across = normalize(cross(helper, normal));
    let along = cross(normal, across);
    var sum = vec3<f32>(0.0);
    var weights = 0.0;
    for (var i = 0u; i < SAMPLES; i++) {
        let part = (f32(i) + 0.5) / f32(SAMPLES);
        let angle = f32(reverseBits(i)) * 2.3283064365386963e-10 * 6.2831853;
        let up = sqrt((1.0 - part) / (1.0 + (a * a - 1.0) * part));
        let level = sqrt(max(1.0 - up * up, 0.0));
        let half_way = across * (level * cos(angle)) + along * (level * sin(angle)) + normal * up;
        let direction = 2.0 * dot(normal, half_way) * half_way - normal;
        let weight = dot(normal, direction);
        if weight > 0.0 {
            sum += surroundings_at(direction) * weight;
            weights += weight;
        }
    }
    return vec4<f32>(sum / max(weights, 1e-4), 1.0);
}
