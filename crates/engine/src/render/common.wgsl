// What every shader of the scene needs. Put in front of the others when they are
// compiled, after `tone.wgsl`.

// For `shadow.wgsl`.
struct Cascade {
    view_projection: mat4x4<f32>,
    // Size of a texel in metres, 1 / depth range in metres, distance from the
    // camera at which it begins to change into the next one, 1 / (its end -
    // that). The last two are not used with a single map.
    size: vec4<f32>,
}

struct Cascades {
    // How many there are (0: no shadows), texels per side, 1 to colour them.
    numbers: vec4<f32>,
    maps: array<Cascade, 4>,
}

struct Globals {
    view_projection: mat4x4<f32>,
    light_view_projection: mat4x4<f32>,
    // Direction the light travels in, normalised.
    light_direction: vec4<f32>,
    light_color: vec4<f32>,
    // Ambient light from above and from below.
    sky_light: vec4<f32>,
    ground_light: vec4<f32>,
    sky_color: vec4<f32>,
    fog_color: vec4<f32>,
    camera_position: vec4<f32>,
    // From the camera to the middle of the view at a distance of 1, and from
    // there to its right and upper edge.
    view_forward: vec4<f32>,
    view_right: vec4<f32>,
    view_up: vec4<f32>,
    // Start in metres, 1 / (end - start), 1 if there is any.
    fog: vec4<f32>,
    // Exposure, 1 if there is tone mapping, 1 if there is ambient occlusion,
    // strength of glowing surfaces.
    tone: vec4<f32>,
    // 1 if there is baked light, 1 if there is a light map as well, strength of
    // the ambient occlusion where it is used, 1 if there are local lights.
    baked: vec4<f32>,
    // 1 if materials have detail, 1 if ground is displaced, factor on baked
    // light.
    detail: vec4<f32>,
    // Texel size in metres, texels per side, 1 / depth range, 1 if enabled.
    shadow: vec4<f32>,
    cascades: Cascades,
}

@group(0) @binding(0) var<uniform> globals: Globals;

// Bindings 0 and 1 are in `shadow.wgsl`.
// How much ambient light arrives at each pixel.
@group(2) @binding(2) var occlusion: texture_2d<f32>;
@group(2) @binding(3) var lightmap: texture_2d<f32>;
@group(2) @binding(4) var lightmap_sampler: sampler;

// Three numbers with 9 bits each and a common exponent, like `Rgb9e5Ufloat`.
fn unpack_color(packed: u32) -> vec3<f32> {
    let digits = vec3<u32>(packed, packed >> 9u, packed >> 18u) & vec3<u32>(511u);
    return vec3<f32>(digits) * exp2(f32(packed >> 27u) - 24.0);
}

// What a surface receives from an ambient cube.
fn cube_light(xy: vec4<u32>, z: vec2<u32>, normal: vec3<f32>) -> vec3<f32> {
    let facing_x = select(xy.x, xy.y, normal.x < 0.0);
    let facing_y = select(xy.z, xy.w, normal.y < 0.0);
    let facing_z = select(z.x, z.y, normal.z < 0.0);
    let part = normal * normal;
    return unpack_color(facing_x) * part.x
        + unpack_color(facing_y) * part.y
        + unpack_color(facing_z) * part.z;
}

// Light of the sky and of the ground, for a surface that faces this high.
fn hemisphere(height: f32) -> vec3<f32> {
    return mix(globals.ground_light.rgb, globals.sky_light.rgb, 0.5 + 0.5 * height);
}

// How much of what lies at this distance is hidden by fog.
fn fog_part(distance: f32) -> f32 {
    return smoothstep(0.0, 1.0, (distance - globals.fog.x) * globals.fog.y) * globals.fog.z;
}

// Light in, light out. The fog's colour appears as it was chosen, and the two
// are mixed the way the eye sees them: mixed as light, thin fog would already
// hide everything dark.
fn with_fog(color: vec3<f32>, distance: f32) -> vec3<f32> {
    let part = fog_part(distance);
    if part <= 0.0 {
        return color;
    }
    // Lamps and fire are more than that and shine through: what they have on top
    // is mixed as light.
    let dimmed = min(color, vec3<f32>(2.0 / max(globals.tone.x, 1e-3)));
    let mixed = mix(tone_map(dimmed), globals.fog_color.rgb, part);
    return shown_as(mixed) + (color - dimmed) * (1.0 - part);
}

// What the final pass will show for this light.
fn tone_map(color: vec3<f32>) -> vec3<f32> {
    if globals.tone.y == 0.0 {
        return color;
    }
    return film(color, globals.tone.x);
}

// The light for which the final pass will show this colour.
fn shown_as(color: vec3<f32>) -> vec3<f32> {
    if globals.tone.y == 0.0 {
        return color;
    }
    return film_light(color, globals.tone.x);
}
