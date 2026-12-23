// Fills what no mesh covers with the calculated sky. After `common.wgsl`,
// `sky.wgsl` and `sky_night.wgsl`.

struct SkyOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) direction: vec3<f32>,
}

@vertex
fn vs_model_sky(@builtin(vertex_index) index: u32) -> SkyOutput {
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    let direction = globals.view_forward + globals.view_right * x + globals.view_up * y;
    return SkyOutput(vec4<f32>(x, y, 1.0, 1.0), direction.xyz);
}

// Metres that the noise covers before it repeats. No common multiple, so that
// both together do not repeat within sight.
const LARGE: f32 = 13000.0;
const SMALL: f32 = 3700.0;

// 0 outside of the clouds, 1 where they are thick. `at`: metres on the map.
fn cloud_at(at: vec2<f32>) -> f32 {
    let large = textureSample(cloud_noise, cloud_sampler, at / LARGE + sky.cloud_offsets.xy).r;
    let small = textureSample(cloud_noise, cloud_sampler, at / SMALL + sky.cloud_offsets.zw).g;
    let least = 1.2 - 1.45 * sky.cloud_lit.w;
    return smoothstep(least, least + 0.45, large + (small - 0.5) * 0.7);
}

// Light of the sun itself. `above`: 0 below the horizon.
fn sun_at(direction: vec3<f32>, above: f32) -> vec3<f32> {
    let cos_sun = dot(direction, sky.to_sun.xyz);
    // The disc is darker towards its edge, and air scatters some light around it.
    let edge = 1.0 - sky.to_sun.w;
    let from_middle = (1.0 - cos_sun) / max(edge, 1e-9);
    let soft = max(fwidth(from_middle), 0.05);
    let disc = (1.0 - smoothstep(1.0 - soft, 1.0 + soft, from_middle))
        * sqrt(max(1.0 - 0.6 * from_middle, 0.1));
    let shine = 0.0045 / (1.0 + max(from_middle - 1.0, 0.0) * 0.6)
        * (1.0 - smoothstep(0.0, 220.0, from_middle));
    let has_disc = select(0.0, 1.0, edge > 0.0);
    return sky.disc.rgb * (disc + shine) * above * has_disc;
}

// Clouds that are lit from inside by lightning. Added to the finished picture, not
// drawn into theirs, which is put together from several frames. `thick`: how much of
// the sky they hide here.
fn flash_in_clouds(direction: vec3<f32>, thick: f32) -> vec3<f32> {
    if sky.flash.w == 0.0 || direction.y <= 0.0 {
        return vec3<f32>(0.0);
    }
    let near = 0.5 + 0.5 * dot(direction, sky.to_flash.xyz);
    // Darker lumps in front of it.
    let at = direction.xz / (direction.y + 0.12);
    let large = textureSampleLevel(cloud_noise, cloud_sampler, at * 0.11, 0.0).g;
    let small = textureSampleLevel(cloud_noise, cloud_sampler, at * 0.37 + 0.31, 0.0).g;
    let lumps = smoothstep(0.22, 0.78, large * 0.62 + small * 0.38);
    let spread = 0.3 + 0.9 * pow(near, 9.0) + 4.5 * pow(near, 70.0);
    return sky.flash.rgb * spread * mix(0.35, 1.5, lumps) * thick * cloud_fade(direction.y);
}

@fragment
fn fs_model_sky(in: SkyOutput) -> @location(0) vec4<f32> {
    let direction = normalize(in.direction);
    let cos_sun = dot(direction, sky.to_sun.xyz);
    var color = bright_haze(direction);
    let above = smoothstep(-0.004, 0.004, direction.y);
    let sun = sun_at(direction, above);

    // A flat layer, seen a little less flat near the horizon.
    let at = direction.xz / (max(direction.y, 0.0) + 0.07) * 2200.0;
    let thick = cloud_at(at);
    let towards_sun = cloud_at(at + sky.fog.zw * 380.0);
    let share = (1.0 - exp(-3.0 * thick)) * cloud_fade(direction.y);
    // Bright edges, darker where there is more cloud between here and the sun.
    let lit = exp(-0.7 * thick - 1.1 * towards_sun);
    let through = pow(saturate(cos_sun), 24.0) * (1.0 - thick);
    var cloud = sky.cloud_shade.rgb + sky.cloud_lit.rgb * (0.25 + 0.9 * lit + 0.9 * through);

    // Not in a branch: these need to know their neighbours.
    let pixel = max(length(dpdx(direction)), length(dpdy(direction)));
    let towards_moon = cloud_at(at + normalize(sky.to_moon.xz + vec2<f32>(1e-5, 0.0)) * 380.0);
    if any(sky.to_moon.xyz != vec3<f32>(0.0)) {
        let cos_moon = dot(direction, sky.to_moon.xyz);
        let moonlit = exp(-0.7 * thick - 1.1 * towards_moon);
        let around = pow(saturate(cos_moon), 60.0) * (1.0 - 0.7 * thick);
        cloud += sky.cloud_moonlit.rgb * (0.25 + 0.9 * moonlit + 6.0 * around);
        color = with_night(color, direction, pixel, above, share);
    }

    color = mix(color + sun, cloud, share) + flash_in_clouds(direction, share);
    // Light, as it is: not `shown_as`, which is for colours that were chosen.
    return vec4<f32>(color * scene_light(), 1.0);
}
