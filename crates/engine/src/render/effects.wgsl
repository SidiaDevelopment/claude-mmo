// Surfaces of light with a picture on them, and ribbons: blended over the
// finished scene like the particles, in the same pass. Their corners come from
// `effects.rs`, already in the world. Compiled after `tone.wgsl`, `common.wgsl`
// and `sky.wgsl`.

struct EffectSettings {
    // Of the camera, in metres.
    near: f32,
    far: f32,
    unused: vec2<f32>,
    // Of the frame, in pixels.
    size: vec2<f32>,
    unused_too: vec2<f32>,
}

// One for each thing drawn; see `LookData`.
struct Look {
    // The alpha is all that decides how much is seen.
    color: vec4<f32>,
    // Scale and offset of the picture.
    uv: vec4<f32>,
    mask_uv: vec4<f32>,
    // The parts of u over which it fades in and out, then those of v.
    fade: vec4<f32>,
    // How much is eaten away, how soft that edge is, how much it glows; rim.
    dissolve: vec4<f32>,
    // 1 if it only adds light, softness in metres, metres by which it bends
    // what is behind it; 1 for a mask + 2 for normals of something round + 4 if
    // only the wall that faces the camera bends + 8 if only the other one + 16
    // for a decal.
    kind: vec4<f32>,
    // For a decal: the rows that take a place of the world into its box.
    decal_x: vec4<f32>,
    decal_y: vec4<f32>,
    decal_z: vec4<f32>,
}

@group(1) @binding(0) var<uniform> settings: EffectSettings;
@group(1) @binding(1) var scene_depth: texture_depth_multisampled_2d;
@group(1) @binding(2) var<storage, read> looks: array<Look>;
@group(1) @binding(3) var effect_sampler: sampler;
@group(1) @binding(4) var picture: texture_2d<f32>;
@group(1) @binding(5) var mask: texture_2d<f32>;
// The scene before anything of this pass, with the distance in metres beside
// its light. Only read by `fs_bend`.
@group(1) @binding(6) var scene_copy: texture_2d<f32>;

// As wide as the brighter line along an eaten edge, in parts of the range from
// dark to bright.
const GLOW_WIDTH: f32 = 0.08;

struct EffectInput {
    @location(0) position: vec3<f32>,
    @location(1) look: u32,
    // With u.
    @location(2) normal: vec4<f32>,
    // With v.
    @location(3) push: vec4<f32>,
}

struct EffectOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) world: vec3<f32>,
    @location(2) normal: vec3<f32>,
    @location(3) push: vec3<f32>,
    @location(4) @interpolate(flat) look: u32,
}

@vertex
fn vs_effect(in: EffectInput) -> EffectOutput {
    var out: EffectOutput;
    out.clip_position = globals.view_projection * vec4<f32>(in.position, 1.0);
    out.uv = vec2<f32>(in.normal.w, in.push.w);
    out.world = in.position;
    out.normal = in.normal.xyz;
    out.push = in.push.xyz;
    out.look = in.look;
    return out;
}

// How much a place of a picture counts: for a mask, its grey.
fn strength(sample: vec4<f32>) -> f32 {
    return sample.a * max(sample.r, max(sample.g, sample.b));
}

struct Seen {
    color: vec3<f32>,
    // How much of it is there, without the alpha of the look.
    part: f32,
    // Metres along the camera's axis.
    depth: f32,
    // Where in the world it is.
    world: vec3<f32>,
}

fn seen_of(in: EffectOutput) -> Seen {
    let look = looks[in.look];
    let flags = u32(look.kind.w);
    var uv = in.uv;
    var world = in.world;
    // How much of a decal is at this place: nothing outside its box.
    var laid = 1.0;
    let decal = (flags & 16u) != 0u;
    if decal {
        // The sheet is close before the camera: the place is what the world
        // shows behind it.
        let d = textureLoad(scene_depth, vec2<i32>(in.clip_position.xy), 0);
        let behind = settings.near * settings.far
            / (settings.far - d * (settings.far - settings.near));
        let ray = in.world - globals.camera_position.xyz;
        world = globals.camera_position.xyz
            + ray * (behind / max(dot(ray, globals.view_forward.xyz), 1e-6));
        let place = vec4<f32>(world, 1.0);
        let local = vec3<f32>(dot(look.decal_x, place), dot(look.decal_y, place), dot(look.decal_z, place));
        let within = all(abs(local) <= vec3<f32>(1.0));
        laid = select(0.0, 1.0 - smoothstep(0.6, 1.0, abs(local.y)), within);
        uv = local.xz * 0.5 + 0.5;
    }
    let first = textureSample(picture, effect_sampler, uv * look.uv.xy + look.uv.zw);
    let second = textureSample(mask, effect_sampler, uv * look.mask_uv.xy + look.mask_uv.zw);
    var color = look.color.rgb * first.rgb;
    var part = first.a;
    var value = strength(first);
    if (flags & 1u) != 0u {
        color *= second.rgb;
        part *= second.a;
        value = strength(second);
    }

    // Eaten away where it is dark. The threshold begins below black, so that
    // nothing is missing and nothing glows before it starts.
    if look.dissolve.x > 0.0 {
        let soft = look.dissolve.y;
        let glow = select(0.0, GLOW_WIDTH, look.dissolve.z > 0.0);
        let threshold = mix(-glow, 1.0 + soft, look.dissolve.x);
        let left = smoothstep(0.0, 1.0, (value - threshold + soft) / max(soft, 1e-4));
        let edge = 1.0 - saturate((value - threshold) / max(glow, 1e-4));
        part *= left;
        color *= 1.0 + look.dissolve.z * edge * left;
    }

    // Soft towards the ends. Not where nothing fades: at the edge of a triangle
    // a pixel can be a little outside it, and would be missing there.
    let ends = vec4<f32>(uv.x, 1.0 - uv.x, uv.y, 1.0 - uv.y);
    let faded = smoothstep(vec4<f32>(0.0), vec4<f32>(1.0), ends / max(look.fade, vec4<f32>(1e-5)));
    let ended = select(vec4<f32>(1.0), faded, look.fade > vec4<f32>(0.0));
    part *= ended.x * ended.y * ended.z * ended.w;

    let rim = look.dissolve.w;
    if rim != 0.0 && !decal {
        // 1 where the surface is seen face on, 0 at its outline.
        var facing = sqrt(max(1.0 - dot(in.normal, in.normal), 0.0));
        if (flags & 2u) == 0u {
            let to_eye = normalize(globals.camera_position.xyz - in.world);
            let long = length(in.normal);
            facing = select(1.0, abs(dot(in.normal / max(long, 1e-6), to_eye)), long > 1e-6);
        }
        if rim > 0.0 {
            part *= pow(1.0 - facing, rim);
        } else {
            part *= pow(facing, -rim);
        }
    }

    var seen: Seen;
    seen.depth = dot(world - globals.camera_position.xyz, globals.view_forward.xyz);
    seen.world = world;
    part *= laid;
    let softness = look.kind.y;
    if softness > 0.0 && !decal {
        let d = textureLoad(scene_depth, vec2<i32>(in.clip_position.xy), 0);
        let behind = settings.near * settings.far
            / (settings.far - d * (settings.far - settings.near));
        part *= saturate((behind - seen.depth) / softness);
    }
    seen.color = color;
    seen.part = part;
    return seen;
}

@fragment
fn fs_effect(in: EffectOutput) -> @location(0) vec4<f32> {
    let look = looks[in.look];
    let seen = seen_of(in);
    let alpha = seen.part * look.color.a;
    if alpha <= 0.0 {
        discard;
    }
    let distance = length(seen.world - globals.camera_position.xyz);
    if look.kind.x > 0.5 {
        // The fog hides its light, but has no light of its own to add here.
        var hidden = fog_part(distance);
        if has_sky() {
            hidden = sky_fog_share(seen.world, distance);
        }
        return vec4<f32>(seen.color * alpha * (1.0 - hidden), 0.0);
    }
    if has_sky() {
        return vec4<f32>(with_sky_fog(seen.color, seen.world) * alpha, alpha);
    }
    return vec4<f32>(with_fog(seen.color, distance) * alpha, alpha);
}

// Instead of the scene behind the surface, the scene a little beside it: what
// is there seems pushed away.
@fragment
fn fs_bend(in: EffectOutput, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let look = looks[in.look];
    let seen = seen_of(in);
    let long = length(in.push);
    // Of a ball or a pipe only one wall bends: the near one from outside, the far
    // one from within. Both would undo each other.
    let flags = u32(look.kind.w);
    let other_wall = ((flags & 4u) != 0u && !front) || ((flags & 8u) != 0u && front);
    if seen.part <= 0.0 || long < 1e-6 || other_wall {
        discard;
    }
    // Where the place that is pushed here comes from.
    let origin = in.world - in.push / long * look.kind.z * seen.part;
    let clip = globals.view_projection * vec4<f32>(origin, 1.0);
    if clip.w <= 1e-3 {
        discard;
    }
    let here = in.clip_position.xy / settings.size;
    let there = clip.xy / clip.w * vec2<f32>(0.5, -0.5) + 0.5;
    // Never from further than a fifth of the picture, or from outside it.
    let shift = clamp(there - here, vec2<f32>(-0.2), vec2<f32>(0.2));
    let pixel = 0.5 / settings.size;
    let behind = textureSampleLevel(scene_copy, effect_sampler, clamp(here + shift, pixel, 1.0 - pixel), 0.0);
    // What stands in front of the surface is not part of what it bends.
    if behind.a < seen.depth - 0.05 {
        discard;
    }
    // Less than a pixel is no change: the smooth edges there stay as they are.
    let share = saturate(length(shift * settings.size));
    return vec4<f32>(behind.rgb * share, share);
}
