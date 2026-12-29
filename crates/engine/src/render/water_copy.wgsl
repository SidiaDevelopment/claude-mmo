// Copies the finished scene for the water, which cannot read what it draws into:
// the light, and the distance along the camera's axis in metres. A pixel at an edge
// has several surfaces; the furthest is taken, because that is what is seen below
// the surface of the water beside a post.

struct CopySettings {
    // Of the camera, in metres.
    near: f32,
    far: f32,
}

// The number is replaced, and with 1 the types of the textures as well; see
// `reading_scene` in `targets.rs`.
const SCENE_SAMPLES: i32 = 4;

@group(0) @binding(0) var<uniform> settings: CopySettings;
@group(0) @binding(1) var scene: texture_multisampled_2d<f32>;
@group(0) @binding(2) var scene_depth: texture_depth_multisampled_2d;

struct Copy {
    @location(0) color: vec4<f32>,
    @location(1) distance: f32,
}

@vertex
fn vs_copy(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs_copy(@builtin(position) at: vec4<f32>) -> Copy {
    let pixel = vec2<i32>(at.xy);
    // Two samples on opposite sides are enough to find most edges, and half the work.
    let first = textureLoad(scene_depth, pixel, 0);
    let last = textureLoad(scene_depth, pixel, SCENE_SAMPLES - 1);
    let depth = max(first, last);
    let color = textureLoad(scene, pixel, select(0, SCENE_SAMPLES - 1, last > first));
    // The sky is further than anything.
    var distance = 1e6;
    if depth < 1.0 {
        distance = settings.near * settings.far
            / (settings.far - depth * (settings.far - settings.near));
    }
    // Also beside the light, for whoever reads that anywhere else than here: 16 bits
    // are enough to know what is in front of the water.
    return Copy(vec4<f32>(color.rgb, min(distance, 60000.0)), distance);
}

// The sky alone, in an eighth of the size and blurred, times how much of it is seen
// there: one pixel of the waves reflects many of the clouds, which would flicker.
@fragment
fn fs_sky(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let first = vec2<i32>(at.xy) * 8;
    let last = vec2<i32>(textureDimensions(scene)) - 1;
    var sum = vec4<f32>(0.0);
    for (var i = 0; i < 16; i++) {
        // Every fourth pixel of twice the width.
        let pixel = clamp(first + vec2<i32>(i & 3, i >> 2u) * 4 - 2, vec2<i32>(0), last);
        if textureLoad(scene_depth, pixel, 0) >= 1.0 {
            sum += vec4<f32>(min(textureLoad(scene, pixel, 0).rgb, vec3<f32>(20.0)), 1.0);
        }
    }
    return sum / 16.0;
}
