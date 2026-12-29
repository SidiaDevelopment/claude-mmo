// The boxes around water that are drawn to find out whether anything of it can be seen;
// see `water_seen.rs`. They leave neither colour nor depth. Compiled after
// `common.wgsl`.

// `index`: 36 for the twelve triangles of a box.
@vertex
fn vs_box(
    @builtin(vertex_index) index: u32,
    @location(0) low: vec3<f32>,
    @location(1) high: vec3<f32>,
) -> @builtin(position) vec4<f32> {
    let corner = index % 6u;
    // Two triangles with the corners 0, 1, 2 and 2, 1, 3 of a side: the bits of these.
    let across = f32((50u >> corner) & 1u);
    let along = f32((44u >> corner) & 1u);
    let side = index / 6u;
    let end = f32(side / 3u);
    var part = vec3<f32>(end, across, along);
    if side % 3u == 1u {
        part = vec3<f32>(along, end, across);
    } else if side % 3u == 2u {
        part = vec3<f32>(across, along, end);
    }
    var clip = globals.view_projection * vec4<f32>(mix(low, high, part), 1.0);
    // As in `vs_water`: the sea goes on where the camera sees nothing else any more.
    clip.z = min(clip.z, clip.w * 0.9999999);
    return clip;
}

@fragment
fn fs_box() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0);
}
