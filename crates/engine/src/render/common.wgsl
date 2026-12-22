// What every shader of the scene needs. Put in front of the others when they are
// compiled; see `shader_source`.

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
    // Exposure, 1 if there is tone mapping, 1 if there is ambient occlusion.
    tone: vec4<f32>,
    // 1 if there is baked light, 1 if there is a light map as well, strength of
    // the ambient occlusion where it is used.
    baked: vec4<f32>,
    // 1 if materials have detail, 1 if ground is displaced.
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

fn with_fog(color: vec3<f32>, distance: f32) -> vec3<f32> {
    let part = smoothstep(0.0, 1.0, (distance - globals.fog.x) * globals.fog.y);
    return mix(color, globals.fog_color.rgb, part * globals.fog.z);
}

// Chosen so that at an exposure of 1 the middle tones stay about as bright and
// as colourful as without tone mapping.
const EXPOSURE: f32 = 1.25;
const CONTRAST: f32 = 1.2;
const SATURATION: f32 = 1.2;

// The AgX film curve in the approximation by Benjamin Wrensch. Very bright
// colours turn white instead of staying at full saturation, dark ones keep
// their differences.
fn tone_map(color: vec3<f32>) -> vec3<f32> {
    if globals.tone.y == 0.0 {
        return color;
    }
    let to_film = mat3x3<f32>(
        vec3<f32>(0.842479062, 0.042328242, 0.042375655),
        vec3<f32>(0.078433600, 0.878468636, 0.078433600),
        vec3<f32>(0.079223745, 0.079166127, 0.879142974),
    );
    let to_screen = mat3x3<f32>(
        vec3<f32>(1.196879005, -0.052896852, -0.052971636),
        vec3<f32>(-0.098020881, 1.151903130, -0.098043450),
        vec3<f32>(-0.099029744, -0.098961177, 1.151073673),
    );
    // Darkest and brightest light of the film, as powers of two.
    let darkest = -12.47393;
    let brightest = 4.026069;
    let light = to_film * max(color, vec3<f32>(0.0)) * globals.tone.x * EXPOSURE;
    let x = saturate((log2(max(light, vec3<f32>(1e-10))) - darkest) / (brightest - darkest));
    let x2 = x * x;
    let x4 = x2 * x2;
    var film = 15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x
        + 0.4298 * x2 + 0.1191 * x - 0.00232;
    // The curve alone looks pale.
    film = pow(max(film, vec3<f32>(0.0)), vec3<f32>(CONTRAST));
    let grey = dot(film, vec3<f32>(0.2126, 0.7152, 0.0722));
    film = grey + (film - grey) * SATURATION;
    return pow(saturate(to_screen * film), vec3<f32>(2.2));
}
