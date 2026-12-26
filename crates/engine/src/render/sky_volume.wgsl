// The sky with clouds that have a thickness. After `sky_draw.wgsl` and
// `cloud_sharp.wgsl`.

// Light of the clouds, and how much of the sky is seen through them.
@group(1) @binding(0) var cloud_picture: texture_2d<f32>;

struct VolumeOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) direction: vec3<f32>,
    @location(1) uv: vec2<f32>,
}

@vertex
fn vs_volume(@builtin(vertex_index) index: u32) -> VolumeOutput {
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    let direction = globals.view_forward + globals.view_right * x + globals.view_up * y;
    let uv = vec2<f32>(x, -y) * 0.5 + 0.5;
    return VolumeOutput(vec4<f32>(x, y, 1.0, 1.0), direction.xyz, uv);
}

@fragment
fn fs_volume(in: VolumeOutput) -> @location(0) vec4<f32> {
    let direction = normalize(in.direction);
    let above = smoothstep(-0.004, 0.004, direction.y);
    let sun = sun_at(direction, above);
    let pixel = max(length(dpdx(direction)), length(dpdy(direction)));
    let clouds = sharp_read(cloud_picture, sky_sampler, in.uv);
    var color = bright_haze(direction);
    if any(sky.to_moon.xyz != vec3<f32>(0.0)) {
        color = with_night(color, direction, pixel, above, 1.0 - clouds.a);
    }
    // The sun is so bright that its disc would be seen through all of them.
    let all = color * clouds.a + sun * clouds.a * clouds.a * clouds.a + clouds.rgb
        + flash_in_clouds(direction, 1.0 - clouds.a);
    return vec4<f32>(all * scene_light(), 1.0);
}
