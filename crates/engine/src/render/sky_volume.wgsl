// The sky with clouds that have a thickness. After `sky_draw.wgsl`.

// Light of the clouds, and how much of the sky is seen through them.
@group(1) @binding(0) var cloud_picture: texture_2d<f32>;

// A smooth curve through the pixels of a smaller picture, from four reads.
fn cloud_picture_at(uv: vec2<f32>) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(cloud_picture));
    let at = uv * size - 0.5;
    let base = floor(at);
    let f = at - base;
    let g = 1.0 - f;
    let w0 = g * g * g / 6.0;
    let w1 = (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0;
    let w3 = f * f * f / 6.0;
    let w2 = 1.0 - w0 - w1 - w3;
    let low = w0 + w1;
    let high = w2 + w3;
    let a = (base - 0.5 + w1 / low) / size;
    let b = (base + 1.5 + w3 / high) / size;
    return (textureSampleLevel(cloud_picture, sky_sampler, a, 0.0) * low.x
        + textureSampleLevel(cloud_picture, sky_sampler, vec2<f32>(b.x, a.y), 0.0) * high.x) * low.y
        + (textureSampleLevel(cloud_picture, sky_sampler, vec2<f32>(a.x, b.y), 0.0) * low.x
        + textureSampleLevel(cloud_picture, sky_sampler, b, 0.0) * high.x) * high.y;
}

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
    let clouds = cloud_picture_at(in.uv);
    var color = haze_color(direction);
    if any(sky.to_moon.xyz != vec3<f32>(0.0)) {
        color = with_night(color, direction, pixel, above, 1.0 - clouds.a);
    }
    // The sun is so bright that its disc would be seen through all of them.
    return vec4<f32>(color * clouds.a + sun * clouds.a * clouds.a * clouds.a + clouds.rgb, 1.0);
}
