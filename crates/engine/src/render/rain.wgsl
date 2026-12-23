// Rain, its splashes, rain that is seen from afar, and bolts of lightning, all
// blended over the finished scene. After `lights.wgsl`; see `rain.rs`. Nothing is
// uploaded for a drop: its place follows from its number and the time.
//
// Three things together look like rain: drops near the camera, each as long as it
// falls while a picture is exposed; veils, on which a texture of thousands of such
// drops falls at a few distances; and the haze, which is the business of the fog.

struct Rain {
    // For each of the layers: how far its drops have moved, as a part of the side of
    // the box that they are in, and that side in metres.
    layers: array<vec4<f32>, 3>,
    // What a drop does while a picture is exposed, seen from the camera: direction and
    // metres.
    streak: vec4<f32>,
    // Size of a pixel at a distance of one metre, seconds for the splashes, how
    // much is seen of a drop, 1 if there is a cover.
    look: vec4<f32>,
    // Of the cover: its corner, 1 / the size of a cell, the ground around it.
    cover: vec4<f32>,
    // Brightness of a bolt, and of its branches compared with that.
    flash: vec4<f32>,
    // Metres that the drops in the veils have fallen, how much rain there is, and how
    // far along x and z they get for each metre down.
    veil: vec4<f32>,
    // How far the wind has carried the denser parts, in metres along x and z.
    carried: vec4<f32>,
    // Rain somewhere else: the direction to it, how much is seen of it, sine of the
    // height that it reaches in the sky.
    distant: vec4<f32>,
}

@group(1) @binding(0) var<uniform> rain: Rain;
// The highest thing at each place, and whether water gets rings there.
@group(1) @binding(1) var cover: texture_2d<f32>;
// Many drops, each as long as it falls while a picture is exposed.
@group(1) @binding(2) var falling: texture_2d<f32>;

// Whether the pipeline is for a frame with local lights.
override LAMPS: bool = false;

struct RainOutput {
    @builtin(position) clip_position: vec4<f32>,
    // Across and along, -1 to 1.
    @location(0) uv: vec2<f32>,
    // Light, and how much of what is behind is hidden.
    @location(1) @interpolate(flat) color: vec4<f32>,
    // Of a splash: its age from 0 to 1, a random number.
    @location(2) @interpolate(flat) own: vec2<f32>,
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

// The highest thing below the sky, and how hard it is.
fn cover_at(at: vec2<f32>) -> vec2<f32> {
    if rain.look.w == 0.0 {
        return vec2<f32>(-1000.0, 0.0);
    }
    let cell = floor((at - rain.cover.xy) * rain.cover.z);
    let size = vec2<f32>(textureDimensions(cover));
    if any(cell < vec2<f32>(0.0)) || any(cell >= size) {
        return vec2<f32>(rain.cover.w, 0.0);
    }
    return textureLoad(cover, vec2<i32>(cell), 0).rg;
}

// Two triangles.
fn corner_of(index: u32) -> vec2<f32> {
    return vec2<f32>(
        select(-1.0, 1.0, index == 1u || index == 2u || index == 4u),
        select(-1.0, 1.0, index == 2u || index == 4u || index == 5u),
    );
}

fn nothing_there() -> RainOutput {
    return RainOutput(
        vec4<f32>(0.0, 0.0, 2.0, 1.0),
        vec2<f32>(0.0),
        vec4<f32>(0.0),
        vec2<f32>(0.0),
    );
}

// Water has no light of its own: a drop shows nearly all of the sky, bent into it,
// and is brightest in front of what shines (`ahead`: from the eye to it).
fn water_light(at: vec3<f32>, ahead: vec3<f32>) -> vec3<f32> {
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let through = pow(saturate(dot(ahead, -globals.light_direction.xyz)), 6.0);
    // At night surfaces get more light than the sky looks like.
    let night = mix(1.0, 0.45, sky.moon_air.w);
    var light = ambient_from(up) * 0.95 * night + globals.light_color.rgb * (0.22 + 0.9 * through);
    if LAMPS {
        light += local_light_soft(at, at, -ahead, 0.5, false) * 1.5;
    }
    return light;
}

// Of twenty drops one is in the first box and six are in the second: near ones are
// few, but each is seen.
fn layer_of(drop: u32) -> u32 {
    let place = drop % 20u;
    return select(select(2u, 1u, place < 7u), 0u, place == 0u);
}

@vertex
fn vs_streak(
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) drop: u32,
) -> RainOutput {
    let layer = rain.layers[layer_of(drop)];
    let side = layer.w;
    let eye = globals.camera_position.xyz;
    let ahead = globals.view_forward.xyz;
    // The box is mostly in front of the camera. Drops that leave it at one side come
    // in at the other, so that each stays in its place in the world.
    let middle = eye + vec3<f32>(ahead.x, ahead.y * 0.5, ahead.z) * side * 0.38;
    let chosen = random3(drop, 1u);
    let within = fract(chosen + layer.xyz - middle / side) - 0.5;
    let at = middle + within * side;
    let from_eye = at - eye;
    let distance = length(from_eye);
    let edges = max(abs(within.x), max(abs(within.y), abs(within.z)));
    if edges > 0.5 || distance < 0.5 || at.y < cover_at(at.xz).x {
        return nothing_there();
    }
    // Large drops are rare, fall faster and are seen better.
    let size = 0.55 + 0.9 * chosen.y * chosen.y;
    let long = rain.streak.w * (0.7 + 0.5 * size);
    // Out of focus near the eye, and never thinner than a pixel, or it would flicker;
    // for both it gets fainter.
    let thin = 0.0013 * size;
    let blurred = thin + 0.0035 * saturate(1.0 - distance / 3.0);
    let width = max(blurred, rain.look.x * distance * 0.7);
    let seen = rain.look.z * pow(thin / width, 0.65)
        * (1.0 - smoothstep(0.36, 0.5, edges))
        * smoothstep(0.5, 1.6, distance);
    if seen < 0.004 {
        return nothing_there();
    }
    // Not all in step.
    let aside = (random3(drop, 5u) - 0.5) * 0.09;
    let along = normalize(rain.streak.xyz + vec3<f32>(aside.x, 0.0, aside.z));
    let across = normalize(cross(along, from_eye) + vec3<f32>(1e-5, 0.0, 0.0));
    let corner = corner_of(index);
    let world = at + across * corner.x * width - along * (corner.y * 0.5 + 0.5) * long;
    var out: RainOutput;
    out.clip_position = globals.view_projection * vec4<f32>(world, 1.0);
    out.uv = corner;
    out.color = vec4<f32>(water_light(at, from_eye / distance), seen);
    return out;
}

@fragment
fn fs_streak(in: RainOutput) -> @location(0) vec4<f32> {
    // Soft on all sides: it has been moving.
    let across = 1.0 - in.uv.x * in.uv.x;
    let along = 1.0 - in.uv.y * in.uv.y;
    let alpha = in.color.a * across * across * along;
    return vec4<f32>(in.color.rgb * alpha, alpha);
}

// Side of the square with splashes; half of them are in the middle third of it.
const SPLASHES: f32 = 24.0;

// Even numbers are rings that lie on the ground, odd ones what jumps up.
@vertex
fn vs_splash(
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) number: u32,
) -> RainOutput {
    let own = random3(number >> 1u, 2u);
    let is_ring = (number & 1u) == 0u;
    // A ring lasts longer than what jumps up.
    let seconds = mix(0.30, 0.46, own.x);
    let turns = rain.look.y / seconds + own.y;
    let turn = floor(turns);
    let age = turns - turn;
    let chosen = random3(number >> 1u, u32(i32(turn)) + 3u);
    let eye = globals.camera_position.xyz;
    let side = select(SPLASHES, SPLASHES * 0.45, (number & 2u) == 0u);
    let middle = eye.xz + globals.view_forward.xz * side * 0.40;
    let within = fract(chosen.xy - middle / side) - 0.5;
    let at = middle + within * side;
    let below = cover_at(at);
    if below.x < -900.0 {
        return nothing_there();
    }
    // Above stones that stand out of the ground.
    let place = vec3<f32>(at.x, below.x + 0.03, at.y);
    let from_eye = place - eye;
    let distance = length(from_eye);
    let edges = max(abs(within.x), abs(within.y));
    var seen = rain.look.z * (1.0 - smoothstep(0.34, 0.5, edges))
        * smoothstep(0.6, 1.5, distance);
    let corner = corner_of(index);
    var world = place;
    var uv = corner;
    if is_ring {
        // Grass and sand swallow it.
        seen *= below.y * mix(0.35, 1.1, chosen.z * chosen.z);
        let radius = mix(0.012, mix(0.045, 0.10, own.z), sqrt(age));
        // A ring thinner than a pixel is none.
        seen *= smoothstep(0.8, 3.0, radius / (rain.look.x * distance));
        world += vec3<f32>(corner.x, 0.0, corner.y) * radius;
        seen *= (1.0 - age) * (1.0 - age);
    } else {
        let part = age * 1.7;
        if part >= 1.0 {
            return nothing_there();
        }
        let size = mix(0.022, 0.05, own.z * own.z) * mix(0.6, 1.0, below.y);
        let shown = max(size, rain.look.x * distance * 1.6);
        // Not every one is as high.
        seen *= size / shown * mix(0.8, 2.1, below.y * chosen.z) * (1.0 - part * part);
        let right = normalize(globals.view_right.xyz);
        world += right * corner.x * shown
            + vec3<f32>(0.0, (corner.y * 0.5 + 0.46) * shown * 1.7, 0.0);
        uv = corner * 0.5 + vec2<f32>(4.0, 0.0);
    }
    if seen < 0.004 {
        return nothing_there();
    }
    var out: RainOutput;
    out.clip_position = globals.view_projection * vec4<f32>(world, 1.0);
    out.uv = uv;
    out.color = vec4<f32>(water_light(place, from_eye / distance), seen);
    out.own = vec2<f32>(age * 1.7, own.y);
    return out;
}

fn dot_at(at: vec2<f32>, middle: vec2<f32>, size: f32) -> f32 {
    let away = (at - middle) / size;
    return saturate(1.0 - dot(away, away));
}

@fragment
fn fs_splash(in: RainOutput) -> @location(0) vec4<f32> {
    var shape: f32;
    if in.uv.x > 2.0 {
        // A few droplets that fly apart, and water that stands up in the middle.
        let at = (in.uv - vec2<f32>(4.0, 0.0)) * 2.0;
        let age = in.own.x;
        let up = -0.75 + 5.2 * age * (1.0 - age) * mix(0.7, 1.0, in.own.y);
        let out = 0.15 + 0.75 * age;
        let lean = in.own.y - 0.5;
        shape = dot_at(at, vec2<f32>(-out, up * 0.8), 0.24)
            + dot_at(at, vec2<f32>(out * 0.8, up), 0.20)
            + dot_at(at, vec2<f32>(lean, up + 0.25), 0.22);
        // The column gets lower while the droplets fly.
        let foot = vec2<f32>((at.x - lean * 0.3) * 4.5, (at.y + 0.8) * mix(1.1, 3.0, age));
        shape = min(shape + 0.9 * saturate(1.0 - dot(foot, foot)) * (1.0 - age), 1.0);
    } else {
        let from_middle = length(in.uv);
        let side = saturate(1.0 - abs(from_middle - 0.82) / 0.18);
        shape = side * side * (3.0 - 2.0 * side);
    }
    let alpha = in.color.a * shape;
    return vec4<f32>(in.color.rgb * alpha, alpha);
}

struct VeilOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world: vec3<f32>,
    // Metres above what is below.
    @location(1) above: f32,
    // Its distance, how much of it is seen.
    @location(2) @interpolate(flat) own: vec2<f32>,
}

// Pieces of each cylinder around the camera.
const PIECES: u32 = 64u;
// Metres that the texture covers.
const SHEET: f32 = 5.12;

// Drops that are too far away to be seen one by one, on cylinders around the camera.
// The scene hides them like anything else.
@vertex
fn vs_veil(
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) number: u32,
) -> VeilOutput {
    let far = array<vec2<f32>, 3>(
        vec2<f32>(44.0, 0.30),
        vec2<f32>(25.0, 0.22),
        vec2<f32>(14.0, 0.15),
    )[number % 3u];
    let corner = corner_of(index % 6u);
    let piece = f32(index / 6u) + corner.x * 0.5 + 0.5;
    let angle = piece * 6.2831853 / f32(PIECES);
    let eye = globals.camera_position.xyz;
    let at = eye.xz + vec2<f32>(cos(angle), sin(angle)) * far.x;
    let low = max(cover_at(at).x, eye.y - far.x);
    let high = eye.y + far.x * 1.1;
    let world = vec3<f32>(at.x, select(low, high, corner.y > 0.0), at.y);
    var out: VeilOutput;
    out.clip_position = globals.view_projection * vec4<f32>(world, 1.0);
    out.world = world;
    out.above = world.y - low;
    out.own = far;
    return out;
}

// The drops as they are seen on one flat side of the cylinder. In the middle of its
// time a drop that falls slanted stays on one line of the texture.
fn sheet_at(world: vec3<f32>, side: f32, far: f32) -> f32 {
    let angle = side * 0.78539816;
    let normal = vec2<f32>(cos(angle), sin(angle));
    let right = vec2<f32>(-normal.y, normal.x);
    let across = dot(world.xz, right) + world.y * dot(rain.veil.zw, right);
    let at = vec2<f32>(across, world.y + rain.veil.x) / SHEET + vec2<f32>(side * 0.37 + far * 0.1, side * 0.21);
    // Not in the order of the pixels: where two sides meet there is no neighbour.
    let level = log2(max(rain.look.x * far * 512.0 / SHEET, 1.0));
    return textureSampleLevel(falling, cloud_sampler, vec2<f32>(at.x, -at.y), level).r;
}

@fragment
fn fs_veil(in: VeilOutput) -> @location(0) vec4<f32> {
    let from_eye = in.world - globals.camera_position.xyz;
    let far = in.own.x;
    // Between two of eight sides.
    let place = atan2(from_eye.z, from_eye.x) / 0.78539816 + 8.0;
    let first = floor(place);
    let share = smoothstep(0.3, 0.7, place - first);
    var drops: f32;
    if share <= 0.0 {
        drops = sheet_at(in.world, first % 8.0, far);
    } else if share >= 1.0 {
        drops = sheet_at(in.world, (first + 1.0) % 8.0, far);
    } else {
        drops = mix(
            sheet_at(in.world, first % 8.0, far),
            sheet_at(in.world, (first + 1.0) % 8.0, far),
            share,
        );
    }
    // Denser and thinner parts that the wind carries along: sheets of rain.
    let ground = in.world.xz - rain.carried.xy + rain.veil.zw * in.world.y;
    let wide = textureSampleLevel(cloud_noise, cloud_sampler, ground / 210.0, 0.0).r;
    let small = textureSampleLevel(cloud_noise, cloud_sampler, ground / 47.0 + 0.4, 0.0).g;
    let curtains = smoothstep(0.30, 0.75, 0.65 * wide + 0.35 * small);
    let direction = normalize(from_eye);
    let up = in.own.x * 1.1;
    let edges = smoothstep(0.0, 2.5, in.above)
        * (1.0 - smoothstep(0.25, 0.95, from_eye.y / up));
    let amount = rain.veil.y;
    let alpha = in.own.y * amount * edges * mix(0.35, 1.0, curtains)
        * (0.42 + 1.5 * drops);
    // As bright as the air behind: that is what the drops show.
    let level = normalize(vec3<f32>(direction.x, max(direction.y, 0.06), direction.z));
    var light = haze_color(level) * 1.02;
    let through = pow(saturate(dot(direction, -globals.light_direction.xyz)), 6.0);
    light += globals.light_color.rgb * 0.25 * through;
    let shown = saturate(alpha);
    return vec4<f32>(light * shown, shown);
}

struct DistantOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) direction: vec3<f32>,
}

// Rain that hangs below clouds far away, in front of the sky and behind all else.
@vertex
fn vs_distant(@builtin(vertex_index) index: u32) -> DistantOutput {
    let corner = corner_of(index % 6u);
    let part = (f32(index / 6u) + corner.x * 0.5 + 0.5) / 16.0 * 2.0 - 1.0;
    let middle = atan2(rain.distant.y, rain.distant.x);
    let angle = middle + part * 1.75;
    let up = select(-0.06, rain.distant.w * 1.3, corner.y > 0.0);
    let direction = vec3<f32>(cos(angle), up, sin(angle));
    var out: DistantOutput;
    let clip = globals.view_projection
        * vec4<f32>(globals.camera_position.xyz + direction * 400.0, 1.0);
    out.clip_position = vec4<f32>(clip.xy, clip.w * 0.9999999, clip.w);
    out.direction = vec3<f32>(part, up, angle);
    return out;
}

@fragment
fn fs_distant(in: DistantOutput) -> @location(0) vec4<f32> {
    let part = in.direction.x;
    let up = in.direction.y;
    // Shafts, slanted like the rain, that change slowly.
    let across = in.direction.z * 1.4 + up * 0.35 + rain.carried.z;
    let wide = textureSampleLevel(cloud_noise, cloud_sampler, vec2<f32>(across * 0.31, 0.2), 0.0).r;
    let small = textureSampleLevel(cloud_noise, cloud_sampler, vec2<f32>(across * 1.7, up * 0.12 + 0.6), 0.0).g;
    let shafts = smoothstep(0.25, 0.75, 0.6 * wide + 0.4 * small);
    let top = max(rain.distant.w, 1e-3);
    let height = 1.0 - smoothstep(0.35, 1.2, up / top);
    let aside = 1.0 - smoothstep(0.35, 1.0, abs(part));
    let alpha = saturate(rain.distant.z * height * aside * mix(0.35, 1.0, shafts));
    let level = vec3<f32>(cos(in.direction.z), 0.05, sin(in.direction.z));
    // Darker than the air in front of it, and with less colour.
    let air = haze_color(normalize(level));
    let light = mix(air, vec3<f32>(sky_brightness(air)), 0.5) * vec3<f32>(0.40, 0.43, 0.48);
    return vec4<f32>(light * alpha, alpha);
}

struct BoltOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) across: f32,
    // Pixels from the middle to the edge; brightness.
    @location(1) size: vec2<f32>,
}

// The last number at both ends is how thick it is, below 0 for branches.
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
    let is_branch = from_end.w < 0.0 || to_end.w < 0.0;
    let thick = abs(here.w);
    // As thick as they look on photographs, not as they are.
    let wanted = 1.1 * thick;
    let core = max(wanted, pixel * 0.8);
    let half_width = core * 9.0;
    let along = normalize(to_end.xyz - from_end.xyz);
    let across = normalize(cross(along, from_eye));
    let world = here.xyz + across * corner.x * half_width;
    var out: BoltOutput;
    let clip = globals.view_projection * vec4<f32>(world, 1.0);
    // Behind everything, however far that is.
    out.clip_position = vec4<f32>(clip.xy, clip.w * 0.9999999, clip.w);
    out.across = corner.x;
    var strength = min(wanted / core, 1.0);
    if is_branch {
        strength = min(pow(strength, 0.5), 1.0) * thick * rain.flash.w;
    } else {
        strength = max(strength, 0.35);
    }
    // It comes out of the clouds, not out of nothing below them.
    strength *= 1.0 - smoothstep(800.0, 1150.0, here.y);
    out.size = vec2<f32>(half_width / core, strength);
    return out;
}

@fragment
fn fs_bolt(in: BoltOutput) -> @location(0) vec4<f32> {
    let away = abs(in.across) * in.size.x;
    let core = 1.0 - smoothstep(0.5, 1.5, away);
    let around = 0.05 * pow(1.0 - abs(in.across), 2.0);
    return vec4<f32>(rain.flash.rgb * (core + around) * in.size.y, 0.0);
}
