// What the calculated sky gives to everything else: ambient light, reflections
// and the colour of the fog. Put between `common.wgsl` and the shaders that use
// it; see `sky.rs`. Without such a sky all of it is as if this was not there.

struct SkyModel {
    // Direction to the sun; cosine of the edge of its disc.
    to_sun: vec4<f32>,
    // Colour of the disc; 1 if there is a calculated sky.
    disc: vec4<f32>,
    // Of the ground; 1 if the ambient light comes from the sky.
    ground: vec4<f32>,
    // Clouds in the sun; how much of the sky they cover.
    cloud_lit: vec4<f32>,
    // Clouds in the shade; how much of the sky they hide on average.
    cloud_shade: vec4<f32>,
    // Mean colour of the clouds; brightness of the haze towards the sun.
    cloud_mean: vec4<f32>,
    // Where the large and the small lumps of the clouds have moved to.
    cloud_offsets: vec4<f32>,
    // Height of the fog, 1 / metres in which it gets thinner, and the direction
    // to the sun on the map.
    fog: vec4<f32>,
    // See `ambient` in `SkyLight`.
    ambient: array<vec4<f32>, 9>,
    // From here on everything is 0 without a night. Direction to the moon; sine
    // of the angle from its middle to its edge.
    to_moon: vec4<f32>,
    // Colour of its lit part; how much of its light there is.
    moon_disc: vec4<f32>,
    // Colour of the air in its light; how much night it is.
    moon_air: vec4<f32>,
    // Clouds in its light; haze.
    cloud_moonlit: vec4<f32>,
    // The axes of the stars in the world. Brightness of the stars; where in its
    // time the twinkling is.
    to_stars: array<vec4<f32>, 3>,
    // The shadows of clouds on the map: their middle, 1 / their size in metres, 1
    // if there are any.
    cloud_shadow: vec4<f32>,
    // How far along x and z a beam of light gets for a metre up; the height that
    // the picture of the shadows is for.
    cloud_slope: vec4<f32>,
    // The part of `ground` that it has from the sky; brightness of its colour.
    ground_by_sky: vec4<f32>,
    // x: the factor of `LightLevels` on the sky.
    levels: vec4<f32>,
    // How wet it is, how much it rains, seconds for the rings on puddles.
    weather: vec4<f32>,
    // Light that a flash of lightning adds everywhere; its strength, 0 without one.
    flash: vec4<f32>,
    // To the clouds that it lights.
    to_flash: vec4<f32>,
}

@group(3) @binding(0) var<uniform> sky: SkyModel;
// The clear sky, by angle and height.
@group(3) @binding(1) var sky_picture: texture_2d<f32>;
@group(3) @binding(2) var sky_sampler: sampler;
// Sky and ground, blurred more in each smaller version.
@group(3) @binding(3) var sky_cube: texture_cube<f32>;
@group(3) @binding(4) var cloud_noise: texture_2d<f32>;
@group(3) @binding(5) var cloud_sampler: sampler;

// How much light of the sun or moon the clouds let through.
@group(3) @binding(6) var cloud_shadow: texture_2d<f32>;

// The same at a place in the world.
fn below_clouds(world: vec3<f32>) -> f32 {
    if sky.cloud_shadow.w == 0.0 {
        return 1.0;
    }
    let at = world.xz + sky.cloud_slope.xy * (sky.cloud_slope.z - world.y);
    let uv = (at - sky.cloud_shadow.xy) * sky.cloud_shadow.z + 0.5;
    // The picture ends somewhere.
    let aside = max(abs(uv.x - 0.5), abs(uv.y - 0.5));
    if aside >= 0.49 {
        return 1.0;
    }
    // Only a part of the texture is used.
    let left = textureSampleLevel(cloud_shadow, sky_sampler, uv * sky.cloud_shadow.w, 0.0).r;
    return mix(left, 1.0, smoothstep(0.4, 0.49, aside));
}

fn has_sky() -> bool {
    return sky.disc.w != 0.0;
}

fn sky_brightness(color: vec3<f32>) -> f32 {
    return dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// The part of the ambient light that comes from above, on a surface that faces this
// way in the open.
fn ambient_of_sky(normal: vec3<f32>) -> vec3<f32> {
    if sky.ground.w == 0.0 {
        return globals.sky_light.rgb * (0.5 + 0.5 * normal.y);
    }
    let n = normal;
    let sum = sky.ambient[0].rgb
        + sky.ambient[1].rgb * n.y
        + sky.ambient[2].rgb * n.z
        + sky.ambient[3].rgb * n.x
        + sky.ambient[4].rgb * (n.x * n.y)
        + sky.ambient[5].rgb * (n.y * n.z)
        + sky.ambient[6].rgb * (3.0 * n.z * n.z - 1.0)
        + sky.ambient[7].rgb * (n.x * n.z)
        + sky.ambient[8].rgb * (n.x * n.x - n.y * n.y);
    return max(sum, vec3<f32>(0.0)) * scene_light();
}

// Light of the ground in the open.
fn ground_glow() -> vec3<f32> {
    return select(globals.ground_light.rgb, sky.ground.rgb * scene_light(), sky.ground.w != 0.0);
}

// Ambient light on a surface that faces this way and has nothing around it.
fn ambient_from(normal: vec3<f32>) -> vec3<f32> {
    return ambient_of_sky(normal) + ground_glow() * (0.5 - 0.5 * normal.y);
}

// Part of the light of the open sky. Only the first bounce is worked out, so this stands for
// all others: with less, whoever is a few steps under a roof is black beside a sunny street.
const MORE_BOUNCES: f32 = 0.26;

// The ambient light at a place: of the sky what is seen of it from there, and what
// the ground and the walls around throw back of the light that they get. All
// surfaces ask here, whether they move or not.
fn ambient_at(world: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    let low = globals.surroundings[0];
    if low.w == 0.0 {
        return ambient_from(normal);
    }
    let scale = globals.surroundings[1];
    let layers = globals.surroundings[2];
    // In the air in front of the surface: a cell that it goes through also has the
    // light on its back.
    let at = (world + normal * scale.w * 0.7 - low.xyz) * scale.xyz;
    // Towards the edge everything is open.
    let aside = min(min(at.x, 1.0 - at.x), min(at.z, 1.0 - at.z));
    var inside = smoothstep(0.0, 0.04, aside) * (1.0 - smoothstep(1.0, 1.15, at.y));
    // What another space did not have, or will not have, comes and goes slowly.
    if layers.w < 1.0 {
        let part = globals.surroundings[3];
        let kept = min(min(at.x - part.x, part.z - at.x), min(at.z - part.y, part.w - at.z));
        inside *= mix(smoothstep(0.0, 0.04, kept), 1.0, layers.w);
    }
    let from_above = ambient_of_sky(normal);
    let glow = ground_glow() * (0.5 - 0.5 * normal.y);
    if inside <= 0.0 {
        return from_above + glow;
    }

    let all = layers.x + layers.y;
    let layer = clamp(at.y * layers.x, 0.5, layers.x - 0.5) / all;
    let seen = textureSampleLevel(surroundings, surroundings_sampler, vec3<f32>(at.xz, layer), 0.0);
    let open = 0.5 * seen.a + dot(seen.rgb * 2.0 - 1.0, normal);
    // Compared with that of a place without anything around it.
    let whole = 0.5 + 0.5 * normal.y;
    let part = saturate((open + 0.02) / (whole + 0.02) * 1.03);
    var back = glow * mix(0.25, 1.0, seen.a);
    if layers.z != 0.0 {
        // Two pictures side by side, with half as many cells.
        let size = vec2<f32>(textureDimensions(surroundings).xy);
        let half_way = clamp(at.xz * 0.5, 0.5 / size, 0.5 - 0.5 / size);
        let above = (layers.x + clamp(at.y * layers.y, 0.5, layers.y - 0.5)) / all;
        let first = vec3<f32>(half_way, above);
        let light = textureSampleLevel(surroundings, surroundings_sampler, first, 0.0).rgb;
        let second = first + vec3<f32>(0.5, 0.0, 0.0);
        let more = textureSampleLevel(surroundings, surroundings_sampler, second, 0.0);
        let turned = max(1.0 + 2.0 * dot(more.rgb * 2.0 - 1.0, normal), 0.0);
        var by_sky = globals.ground_light.rgb;
        if sky.ground.w != 0.0 {
            by_sky = sky.ground_by_sky.rgb / max(sky.ground_by_sky.w, 1e-3) * scene_light();
        }
        back = (light * light * globals.light_color.rgb * below_clouds(world)
            + by_sky * more.a * more.a) * turned;
    }
    // What hides the sky is not black either: light that was thrown back more than
    // once comes from everywhere.
    let often = ambient_of_sky(vec3<f32>(0.0, 1.0, 0.0)) * (1.0 - part) * MORE_BOUNCES;
    return mix(from_above + glow, from_above * part + back + often, inside);
}

// The clear sky without its sun, and what far things fade into. Below the
// horizon it is the same as at the horizon. As dark as an effect makes the
// world; `bright_haze` is without that.
fn haze_color(direction: vec3<f32>) -> vec3<f32> {
    return bright_haze(direction) * scene_light();
}

// For the picture of the sky, which is darkened as a whole.
fn bright_haze(direction: vec3<f32>) -> vec3<f32> {
    return calm_haze(direction) + flash_in_air(direction);
}

// Air in the light of a flash, brighter towards it.
fn flash_in_air(direction: vec3<f32>) -> vec3<f32> {
    if sky.flash.w == 0.0 {
        return vec3<f32>(0.0);
    }
    let near = 0.5 + 0.5 * dot(direction, sky.to_flash.xyz);
    return sky.flash.rgb * (0.35 + 0.6 * pow(near, 7.0));
}

// The same without lightning, for what is not drawn anew in every frame.
fn calm_haze(direction: vec3<f32>) -> vec3<f32> {
    let level = max(length(direction.xz), 1e-4);
    let around = dot(direction.xz, sky.fog.zw) / level;
    // The sky gets darker quickly in the last degree above the horizon, which
    // would end in a line on everything lower than the camera.
    let up = saturate(0.5 * (direction.y + sqrt(direction.y * direction.y + 0.0009)));
    // As in `Calculation::seen`. The first and last values are in the middle of
    // the pixels at the edges.
    let size = vec2<f32>(textureDimensions(sky_picture));
    let part = sqrt(saturate(vec2<f32>(0.5 - 0.5 * around, up)));
    let place = (part * (size - 1.0) + 0.5) / size;
    let clear = textureSampleLevel(sky_picture, sky_sampler, place, 0.0).rgb;
    let to_sun = saturate(dot(direction, sky.to_sun.xyz));
    let low = 1.0 - up;
    let glow = pow(to_sun, 6.0) * low * low * low * sky.cloud_mean.w;
    // As `moonlit_air` in `sky.rs`.
    let to_moon = dot(direction, sky.to_moon.xyz);
    let moonlit = (0.6 + 0.4 * to_moon * to_moon) * (0.7 + 0.9 * low * low * low)
        + 1.5 * pow(saturate(to_moon), 12.0);
    return clear * (1.0 + 0.6 * glow) + sky.moon_air.rgb * moonlit;
}

fn cloud_fade(up: f32) -> f32 {
    return smoothstep(0.02, 0.22, up);
}

// The mean of the clouds instead of single ones, and the ground.
fn surroundings_at(direction: vec3<f32>) -> vec3<f32> {
    let share = sky.cloud_shade.w * cloud_fade(direction.y);
    let seen = mix(calm_haze(direction), sky.cloud_mean.rgb, share);
    // With all of its colour, grey steel would look painted blue.
    let above = mix(seen, vec3<f32>(sky_brightness(seen)), 0.4);
    return mix(above, sky.ground.rgb, smoothstep(0.0, 0.12, -direction.y));
}

// What a surface reflects, before it is multiplied with how much that is.
// `ambient`: the light that arrives here. Compared with what an open place would
// get it says how much of the sky is hidden; what hides it is about as bright as
// the light there.
fn sky_reflection(
    direction: vec3<f32>,
    roughness: f32,
    normal: vec3<f32>,
    ambient: vec3<f32>,
) -> vec3<f32> {
    let level = roughness * f32(textureNumLevels(sky_cube) - 1u);
    let seen = (textureSampleLevel(sky_cube, sky_sampler, direction, level).rgb * sky.levels.x
        + flash_in_air(direction)) * scene_light();
    let open = sky_brightness(ambient) / max(sky_brightness(ambient_from(normal)), 1e-4);
    return mix(ambient * 0.5, seen, saturate(open));
}

// How much of a thing is hidden by fog, which is thinner higher up.
fn sky_fog_share(world: vec3<f32>, distance: f32) -> f32 {
    let eye = globals.camera_position.y;
    // The density at both ends and between them, relative to that at `fog.x`.
    let a = (eye - sky.fog.x) * sky.fog.y;
    let b = (world.y - sky.fog.x) * sky.fog.y;
    let step = b - a;
    var density = exp(-(a + b) * 0.5);
    if abs(step) > 0.01 {
        density = (exp(-a) - exp(-b)) / step;
    }
    let far = distance * min(density, 2.0);
    let share = smoothstep(0.0, 1.0, (far - globals.fog.x) * globals.fog.y);
    // The world has to end where the game says, on mountains as well.
    let end = smoothstep(0.75, 1.0, (distance - globals.fog.x) * globals.fog.y);
    return max(share, end) * globals.fog.z;
}

// For light, that is before the tone mapping.
fn with_sky_fog(color: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    let to_world = world - globals.camera_position.xyz;
    let distance = length(to_world);
    let share = sky_fog_share(world, distance);
    if share <= 0.0 {
        return color;
    }
    return mix(color, haze_color(to_world / max(distance, 1e-4)), share);
}
