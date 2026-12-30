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
    // 1 if there are local lights; what an effect that darkens the world leaves
    // of its light, 1 without one (`scene_light`); the others are not used.
    switches: vec4<f32>,
    // 1 if materials have detail, 1 if ground is displaced.
    detail: vec4<f32>,
    // Texel size in metres, texels per side, 1 / depth range, 1 if enabled.
    shadow: vec4<f32>,
    cascades: Cascades,
    // For `ambient_at` in `sky.wgsl`: lowest corner of the space that it is
    // calculated in, 1 if there is one; 1 / its size in metres, side of a cell;
    // layers of the first picture and of those behind it, 1 if the latter are
    // filled.
    surroundings: array<vec4<f32>, 3>,
    // What is worked out once for a place; see `Settings` in `baked.rs`.
    still_sun_view: array<mat4x4<f32>, 2>,
    still_sun: array<vec4<f32>, 2>,
    // Map to be read and the one before it, how much the first counts; 0 without one, 1 if
    // it is for everything, 2 only for what is far away.
    still_sun_now: vec4<f32>,
    // How the place is seen from above.
    still_tops_view: mat4x4<f32>,
    still_lamps_low: vec4<f32>,
    still_lamps_scale: vec4<f32>,
    still_lamps_colors: array<vec4<f32>, 2>,
}

@group(0) @binding(0) var<uniform> globals: Globals;

// Bindings 0 and 1 are in `shadow.wgsl`.
// How much ambient light arrives at each pixel.
@group(2) @binding(2) var occlusion: texture_2d<f32>;
// How much of the sky is seen from where, and what the sun is thrown back by; see
// `surroundings.rs`.
@group(2) @binding(3) var surroundings: texture_3d<f32>;
@group(2) @binding(4) var surroundings_sampler: sampler;

// What is left of the light of sun, moon, sky and fog while an effect darkens
// the world (`Context::dim_scene`): 1 as a rule, 0 for black. `light_color`,
// `sky_light`, `ground_light`, `sky_color` and `fog_color` arrive with it
// already in them; whatever else comes from the sky (`sky.wgsl`) is multiplied
// with it where it is used. Local lights, glowing materials and effects are
// not: they stand out in the dark.
fn scene_light() -> f32 {
    return globals.switches.y;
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
