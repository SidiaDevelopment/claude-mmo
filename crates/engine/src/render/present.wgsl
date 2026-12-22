// Copies the finished frame to the window with one full-screen triangle.
@group(0) @binding(0) var frame: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    // Same size as the window, so this is a 1:1 copy; for the single frame
    // after a resize where it may differ, clamp instead of reading outside.
    let last = vec2<i32>(textureDimensions(frame)) - 1;
    return textureLoad(frame, min(vec2<i32>(position.xy), last), 0);
}
