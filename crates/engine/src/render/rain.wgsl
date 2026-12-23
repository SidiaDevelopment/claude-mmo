// Rain near the camera, its splashes, and bolts of lightning, all blended over the
// finished scene. After `lights.wgsl`; see `rain.rs`. Nothing is uploaded for a
// drop: its place follows from its number and the time.

struct Rain {
    // For each of the layers: how far its drops have moved, as a part of the side of
    // the box that they are in, and that side in metres.
    layers: array<vec4<f32>, 4>,
    // Where they fall to; metres per second.
    fall: vec4<f32>,
    // Size of a pixel at a distance of one metre, seconds for the splashes, how
    // much is seen of a drop, 1 if there is a cover.
    look: vec4<f32>,
    // Of the cover: its corner, 1 / the size of a cell, the ground around it.
    cover: vec4<f32>,
    // Brightness of a bolt.
    flash: vec4<f32>,
}

@group(1) @binding(0) var<uniform> rain: Rain;
@group(1) @binding(1) var cover: texture_2d<f32>;

// Whether the pipeline is for a frame with local lights.
override LAMPS: bool = false;

struct RainOutput {
    @builtin(position) clip_position: vec4<f32>,
    // Across and along, -1 to 1.
    @location(0) uv: vec2<f32>,
    // Light, and how much of what is behind is hidden.
    @location(1) @interpolate(flat) color: vec4<f32>,
}

// Three numbers from 0 to 1 for two (Jarzynski and Olano 2020).
fn random3(index: u32, turn: u32) -> vec3<f32> {
    var v = vec3<u32>(index, turn, index ^ 0x9E3779B9u) * 1664525u + 1013904223u;
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v = v ^ (v >> vec3<u32>(16u));
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    return vec3<f32>(v >> vec3<u32>(8u)) / 16777216.0;
}

// The highest thing below the sky.
fn cover_at(at: vec2<f32>) -> f32 {
    if rain.look.w == 0.0 {
        return -1000.0;
    }
    let cell = floor((at - rain.cover.xy) * rain.cover.z);
    let size = vec2<f32>(textureDimensions(cover));
    if any(cell < vec2<f32>(0.0)) || any(cell >= size) {
        return rain.cover.w;
    }
    return textureLoad(cover, vec2<i32>(cell), 0).r;
}

// Two triangles.
fn corner_of(index: u32) -> vec2<f32> {
    return vec2<f32>(
        select(-1.0, 1.0, index == 1u || index == 2u || index == 4u),
        select(-1.0, 1.0, index == 2u || index == 4u || index == 5u),
    );
}

fn nothing_there() -> RainOutput {
    return RainOutput(vec4<f32>(0.0, 0.0, 2.0, 1.0), vec2<f32>(0.0), vec4<f32>(0.0));
}

// Water has no light of its own: it shows what is around it.
fn water_light(at: vec3<f32>) -> vec3<f32> {
    let up = vec3<f32>(0.0, 1.0, 0.0);
    var light = ambient_from(up) * 1.15 + globals.light_color.rgb * 0.3;
    if LAMPS {
        let to_eye = normalize(globals.camera_position.xyz - at);
        // Drops between the eye and a lamp shine most.
        light += local_light_soft(at, at, to_eye, 0.5, false) * 1.3;
    }
    return light;
}

@vertex
fn vs_streak(
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) drop: u32,
) -> RainOutput {
    let layer = rain.layers[drop & 3u];
    let side = layer.w;
    let eye = globals.camera_position.xyz;
    let ahead = globals.view_forward.xyz;
    // The box is mostly in front of the camera. Drops that leave it at one side come
    // in at the other, so that each stays in its place in the world.
    let middle = eye + vec3<f32>(ahead.x, ahead.y * 0.5, ahead.z) * side * 0.38;
    let chosen = random3(drop, 1u);
    let within = fract(chosen + layer.xyz - middle / side) - 0.5;
    let at = middle + within * side;
    if at.y < cover_at(at.xz) {
        return nothing_there();
    }
    let from_eye = at - eye;
    let distance = length(from_eye);
    let long = mix(0.35, 0.75, chosen.y) * (0.8 + side * 0.02);
    // Not thinner than a pixel, or it would flicker; it gets fainter instead.
    let thin = 0.0022;
    let width = max(thin, rain.look.x * distance * 0.75);
    let faint = pow(thin / width, 0.6);
    let edges = max(abs(within.x), max(abs(within.y), abs(within.z)));
    let seen = rain.look.z * faint
        * (1.0 - smoothstep(0.38, 0.5, edges))
        * smoothstep(1.2, 4.0, distance);
    if seen < 0.004 {
        return nothing_there();
    }
    let along = rain.fall.xyz;
    let across = normalize(cross(along, from_eye) + vec3<f32>(1e-5, 0.0, 0.0));
    let corner = corner_of(index);
    let world = at + across * corner.x * width - along * (corner.y * 0.5 + 0.5) * long;
    var out: RainOutput;
    out.clip_position = globals.view_projection * vec4<f32>(world, 1.0);
    out.uv = corner;
    out.color = vec4<f32>(water_light(at), seen);
    return out;
}

@fragment
fn fs_streak(in: RainOutput) -> @location(0) vec4<f32> {
    let across = 1.0 - in.uv.x * in.uv.x;
    // The end below is the drop itself.
    let along = smoothstep(1.0, 0.1, in.uv.y) * smoothstep(-1.0, -0.85, in.uv.y);
    let alpha = in.color.a * across * along;
    return vec4<f32>(in.color.rgb * alpha, alpha);
}

const SPLASHES: f32 = 22.0;

// Even numbers are rings that lie on the ground, odd ones what jumps up.
@vertex
fn vs_splash(
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) number: u32,
) -> RainOutput {
    let own = random3(number >> 1u, 2u);
    let seconds = mix(0.26, 0.42, own.x);
    let turns = rain.look.y / seconds + own.y;
    let turn = floor(turns);
    let age = turns - turn;
    let chosen = random3(number >> 1u, u32(i32(turn)) + 3u);
    let eye = globals.camera_position.xyz;
    let middle = eye.xz + globals.view_forward.xz * SPLASHES * 0.38;
    let within = fract(chosen.xy - middle / SPLASHES) - 0.5;
    let at = middle + within * SPLASHES;
    let height = cover_at(at);
    if height < -900.0 {
        return nothing_there();
    }
    // Above stones that stand out of the ground.
    let place = vec3<f32>(at.x, height + 0.025, at.y);
    let from_eye = place - eye;
    let distance = length(from_eye);
    let edges = max(abs(within.x), abs(within.y));
    var seen = rain.look.z * 1.5 * (1.0 - smoothstep(0.36, 0.5, edges));
    let corner = corner_of(index);
    var world = place;
    var uv = corner;
    if (number & 1u) == 0u {
        let radius = mix(0.012, mix(0.03, 0.065, own.z), sqrt(age));
        world += vec3<f32>(corner.x, 0.0, corner.y) * radius;
        seen *= (1.0 - age) * 0.6;
    } else {
        let part = age * 2.2;
        if part >= 1.0 {
            return nothing_there();
        }
        let size = max(mix(0.008, 0.022, own.z), rain.look.x * distance * 0.8);
        let right = normalize(globals.view_right.xyz);
        let jump = 0.16 * part * (1.0 - part) * 4.0 * own.z;
        world += right * corner.x * size
            + vec3<f32>(0.0, jump + (corner.y * 0.5 + 0.5) * size * 2.2, 0.0);
        seen *= 1.0 - part * part;
        uv = corner * 0.5 + vec2<f32>(4.0, 0.0);
    }
    var out: RainOutput;
    out.clip_position = globals.view_projection * vec4<f32>(world, 1.0);
    out.uv = uv;
    out.color = vec4<f32>(water_light(place), seen);
    return out;
}

@fragment
fn fs_splash(in: RainOutput) -> @location(0) vec4<f32> {
    var shape: f32;
    if in.uv.x > 2.0 {
        let from_middle = length((in.uv - vec2<f32>(4.0, 0.0)) * 2.0);
        shape = 1.0 - smoothstep(0.2, 1.0, from_middle);
    } else {
        let from_middle = length(in.uv);
        shape = smoothstep(0.55, 0.8, from_middle) * (1.0 - smoothstep(0.8, 1.0, from_middle));
    }
    let alpha = in.color.a * shape;
    return vec4<f32>(in.color.rgb * alpha, alpha);
}

struct BoltOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) across: f32,
    // Pixels from the middle to the edge; brightness.
    @location(1) size: vec2<f32>,
}

@vertex
fn vs_bolt(
    @builtin(vertex_index) index: u32,
    @location(0) from_end: vec4<f32>,
    @location(1) to_end: vec4<f32>,
) -> BoltOutput {
    let corner = corner_of(index);
    let here = select(from_end, to_end, corner.y > 0.0);
    let from_eye = here.xyz - globals.camera_position.xyz;
    let distance = max(length(from_eye), 1.0);
    let pixel = rain.look.x * distance;
    // As thick as they look on photographs, not as they are.
    let core = max(1.1 * here.w, pixel * 1.1);
    let half_width = core * 9.0;
    let along = normalize(to_end.xyz - from_end.xyz);
    let across = normalize(cross(along, from_eye));
    let world = here.xyz + across * corner.x * half_width;
    var out: BoltOutput;
    let clip = globals.view_projection * vec4<f32>(world, 1.0);
    // Behind everything, however far that is.
    out.clip_position = vec4<f32>(clip.xy, clip.w * 0.9999999, clip.w);
    out.across = corner.x;
    out.size = vec2<f32>(half_width / core, here.w);
    return out;
}

@fragment
fn fs_bolt(in: BoltOutput) -> @location(0) vec4<f32> {
    let away = abs(in.across) * in.size.x;
    let core = 1.0 - smoothstep(0.5, 1.5, away);
    let around = 0.05 * pow(1.0 - abs(in.across), 2.0);
    return vec4<f32>(rain.flash.rgb * (core + around) * in.size.y, 0.0);
}
