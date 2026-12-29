// Copies the finished scene for surfaces that bend what is behind them
// (`fs_bend` in `effects.wgsl`), which cannot read what they draw into: the
// light of all samples of a pixel as one, and beside it the distance of the first
// one along the camera's axis, in metres.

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

@vertex
fn vs_copy(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs_copy(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(at.xy);
    var light = vec3<f32>(0.0);
    for (var i = 0; i < SCENE_SAMPLES; i++) {
        light += textureLoad(scene, pixel, i).rgb;
    }
    let depth = textureLoad(scene_depth, pixel, 0);
    let distance = settings.near * settings.far
        / (settings.far - depth * (settings.far - settings.near));
    // 16 bits are enough to know what is in front.
    return vec4<f32>(light / f32(SCENE_SAMPLES), min(distance, 60000.0));
}
