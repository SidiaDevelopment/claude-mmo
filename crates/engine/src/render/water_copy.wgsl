// Copies the finished scene for the water, which cannot read what it draws into:
// the light, and the distance along the camera's axis in metres. A pixel at an edge
// has several surfaces; the furthest is taken, because that is what is seen below
// the surface of the water beside a post.

struct CopySettings {
    // Of the camera, in metres.
    near: f32,
    far: f32,
}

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
    var furthest = 0;
    var depth = textureLoad(scene_depth, pixel, 0);
    for (var i = 1; i < 4; i++) {
        let other = textureLoad(scene_depth, pixel, i);
        if other > depth {
            depth = other;
            furthest = i;
        }
    }
    let color = textureLoad(scene, pixel, furthest);
    // The sky is further than anything.
    var distance = 1e6;
    if depth < 1.0 {
        distance = settings.near * settings.far
            / (settings.far - depth * (settings.far - settings.near));
    }
    return Copy(color, distance);
}
