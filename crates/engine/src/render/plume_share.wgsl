// What the two shaders of the clouds of smoke have in common, `plumes.wgsl` and
// `plume_join.wgsl`: what they know of each cloud, and where it is on the screen.

// One cloud; see `PlumeData`.
struct Plume {
    to_local: mat4x4<f32>,
    to_world: mat4x4<f32>,
    // The lowest corner of its box; 0 for a ball, 1 for a mushroom.
    low: vec4<f32>,
    // The highest corner; 1 / size of the lumps.
    high: vec4<f32>,
    // Height, radius and thickness of the cap (a ball: its radius first); stem.
    cap: vec4<f32>,
    // Foot, rough, roll as an angle, rise.
    moves: vec4<f32>,
    // The density is in the alpha.
    color: vec4<f32>,
    // The heat is in the alpha.
    fire: vec4<f32>,
    // Height and radius of the ring around the stem, how much has fizzled out,
    // half the thickness of the foot.
    collar: vec4<f32>,
}

// Where on the screen a cloud can be; see `PlumeSight` in `plume.rs`.
struct PlumeSight {
    // Left, lower, right and upper edge, -1 to 1.
    corners: vec4<f32>,
    // Metres along the camera's axis at which its box begins and ends.
    reach: vec2<f32>,
    unused: vec2<f32>,
}

struct PlumeSettings {
    // Of the camera, in metres; how many clouds there are.
    near: f32,
    far: f32,
    count: f32,
    unused: f32,
    // Of the frame, in pixels.
    size: vec2<f32>,
    unused_too: vec2<f32>,
    plumes: array<Plume, 8>,
    sights: array<PlumeSight, 8>,
}

@group(1) @binding(0) var<uniform> plume_settings: PlumeSettings;

struct PlumeOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) @interpolate(flat) plume: u32,
}

// Two triangles around the box of each cloud, as the camera sees it.
@vertex
fn vs_plume(
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) plume: u32,
) -> PlumeOutput {
    let corners = plume_settings.sights[plume].corners;
    let x = select(corners.x, corners.z, index == 1u || index == 2u || index == 4u);
    let y = select(corners.y, corners.w, index == 2u || index == 4u || index == 5u);
    return PlumeOutput(vec4<f32>(x, y, 0.0, 1.0), plume);
}
