// The surface of the water. Compiled after `tone.wgsl`, `common.wgsl`, `sky.wgsl`,
// `shadow.wgsl`, `lights.wgsl`, `water_model.wgsl` and `water_ripples.wgsl`. It is drawn
// as something solid: what is seen through it comes from a copy of the scene, so that it
// can be bent, coloured and blurred.

@group(1) @binding(1) var scene_color: texture_2d<f32>;
@group(1) @binding(2) var scene_distance: texture_2d<f32>;
// The sky on the screen, small and blurred, times the share of it in each pixel.
@group(1) @binding(5) var small_sky: texture_2d<f32>;
struct Obstacle {
    // Middle, and from there to where its round end begins.
    shape: vec4<f32>,
    // Where the waves go to; radius; how much foam it makes.
    way: vec4<f32>,
    // Foam that was made in front of it now, half a second ago, and so on.
    foam: array<vec4<f32>, 2>,
}

struct Obstacles {
    // Corner of the map of cells, size of a cell, 1 if there are any.
    place: vec4<f32>,
    all: array<Obstacle, 250>,
}

@group(1) @binding(7) var<uniform> obstacles: Obstacles;
// For each cell the numbers of up to four obstacles near it, plus one.
@group(1) @binding(8) var obstacle_cells: texture_2d<u32>;

// Steps on the way of a reflected ray over the screen; 0: only the sky is
// reflected.
override STEPS: i32 = 0;
// Whether `water_light.wgsl` has gathered the light that goes through the waves. Else
// there is a net that was calculated once.
override GATHERED: bool = false;

// Cells along one side of a block. A ring has two of them from its middle to its
// edge.
override CELLS: u32 = 32u;

struct WaterInput {
    // Middle of the ring, size of its cells, 1 if there is a smaller one inside.
    @location(0) ring: vec4<f32>,
    // First cell of this block; how far the hole has moved, in cells.
    @location(1) block: vec4<f32>,
}

struct WaterOutput {
    @builtin(position) clip_position: vec4<f32>,
    // `centroid`: at the horizon the net covers only a part of a pixel, and the middle
    // of that pixel can be a place behind the camera, without any haze.
    @location(0) @interpolate(perspective, centroid) world: vec3<f32>,
    // Where this water would be without waves.
    @location(1) @interpolate(perspective, centroid) rest: vec2<f32>,
    // Height of the surface above the calm one.
    @location(2) @interpolate(perspective, centroid) height: f32,
    // See `gusts_at`, and 1 in open water: the shore has its own.
    @location(3) @interpolate(perspective, centroid) gusts: vec3<f32>,
    // `Groups`.
    @location(4) @interpolate(perspective, centroid) high: vec4<f32>,
    @location(5) @interpolate(perspective, centroid) deep: f32,
    // How white the wave before the one that is here now has broken.
    @location(6) @interpolate(perspective, centroid) before: f32,
}

@vertex
fn vs_water(@builtin(vertex_index) index: u32, in: WaterInput) -> WaterOutput {
    var cell = in.block.xy + vec2<f32>(f32(index % (CELLS + 1u)), f32(index / (CELLS + 1u)));
    // The smaller ring is not always in the middle: the edge of the hole goes along
    // with it.
    if in.ring.w != 0.0 && max(abs(cell.x), abs(cell.y)) == f32(CELLS) {
        cell += in.block.zw;
    }
    let size = in.ring.z;
    var rest = in.ring.xy + cell * size;
    // Towards its edge each ring turns into the next one, whose cells are twice as
    // large. All vertices stay at whole cells: the surface does not swim along with
    // the camera.
    let away = abs(rest - globals.camera_position.xz);
    let ring = max(away.x, away.y) / size;
    let odd = fract(cell * 0.5) * 2.0;
    rest -= odd * size * saturate((ring / f32(CELLS) - 1.4) / 0.4);

    let coast = coast_at(rest);
    let spacing = max(length(rest - globals.camera_position.xz) / f32(CELLS), 0.25);
    let groups = groups_at(rest, coast.depth);
    let swell = swell_at(rest, coast.depth, spacing, 1.0, groups);
    let incoming = incoming_wave(coast, rest);
    var out: WaterOutput;
    out.height = swell.height + incoming.height;
    out.rest = rest;
    let gusts = gusts_at(rest, spacing);
    out.gusts = vec3<f32>(gusts.rough, gusts.tint, openness(coast.depth));
    out.high = groups.high;
    out.deep = groups.deep;
    out.before = 0.0;
    if coast.depth < breaks_from() && coast.depth > -0.5 && incoming.rise < 1.0 {
        let size = stretch_at(rest, (incoming.crest + 1023u) & 1023u).size;
        out.before = breaking_at(size, coast.depth) * whiteness(size) * (1.0 - stillness(coast));
    }
    out.world = vec3<f32>(rest.x + swell.offset.x, water.place.x + out.height, rest.y + swell.offset.y);
    out.clip_position = globals.view_projection * vec4<f32>(out.world, 1.0);
    // The sea reaches the horizon, also where the camera sees nothing else any more.
    out.clip_position.z = min(out.clip_position.z, out.clip_position.w * 0.9999999);
    return out;
}

struct Ripples {
    slope: vec2<f32>,
    lost: f32,
}

fn ripples_from(texel: vec4<f32>, strength: f32, c: f32, s: f32) -> Ripples {
    let mean = (texel.xy * 2.0 - 1.0) * 4.0;
    let lost = max(texel.w * 32.0 - dot(mean, mean), 0.0);
    return Ripples(turned(mean, c, -s) * strength, lost * strength * strength);
}

// The sky without anything else, as a smooth surface reflects it.
fn sky_above(direction: vec3<f32>) -> vec3<f32> {
    if has_sky() {
        let share = sky.cloud_shade.w * cloud_fade(direction.y);
        return mix(haze_color(direction), sky.cloud_mean.rgb * scene_light(), share);
    }
    let haze = (1.0 - smoothstep(0.0, 0.3, direction.y)) * globals.fog.z;
    return shown_as(mix(globals.sky_color.rgb, globals.fog_color.rgb, haze));
}

fn distance_at(uv: vec2<f32>) -> f32 {
    let size = vec2<f32>(textureDimensions(scene_distance));
    return textureLoad(scene_distance, vec2<i32>(uv * size), 0).r;
}

// 1 in the picture, and 0 at its edge.
fn inside(uv: vec2<f32>) -> f32 {
    let edge = min(uv, 1.0 - uv);
    return smoothstep(0.0, 0.08, edge.x) * smoothstep(0.0, 0.05, edge.y);
}

struct OnScreen {
    uv: vec2<f32>,
    distance: f32,
}

fn on_screen(world: vec3<f32>) -> OnScreen {
    let clip = globals.view_projection * vec4<f32>(world, 1.0);
    return OnScreen(clip.xy / max(clip.w, 1e-4) * vec2<f32>(0.5, -0.5) + 0.5, clip.w);
}

// What is on the screen, where the ray meets something of it; elsewhere the sky.
// `sky_ray`: for the sky, with all small slopes. `rough`: how much the ray really is
// a bundle.
fn reflection(world: vec3<f32>, sky_ray: vec3<f32>, ray: vec3<f32>, distance: f32, rough: f32, mirror: f32) -> vec3<f32> {
    var seen = sky_above(sky_ray);
    // What is hardly seen is not worth a search.
    let worth = smoothstep(0.022, 0.04, mirror) * (1.0 - smoothstep(90.0, 140.0, distance));
    if STEPS == 0 || worth <= 0.0 {
        return seen;
    }
    // The picture of the sky itself, with its clouds. The sun in it would be there
    // twice.
    let end = globals.view_projection * vec4<f32>(sky_ray, 0.0);
    if end.w > 0.0 {
        let uv = end.xy / end.w * vec2<f32>(0.5, -0.5) + 0.5;
        // Waves that face the eye reflect what is above the picture: over a small
        // slope from one to the other, so it needs a wide border.
        let border = min(uv, 1.0 - uv);
        let share = smoothstep(0.0, 0.15, border.x) * smoothstep(0.0, 0.45, uv.y)
            * step(uv.y, 1.0) * (1.0 - smoothstep(0.15, 0.40, rough));
        if share > 0.0 {
            let there = textureSampleLevel(small_sky, sky_sampler, uv, 0.0);
            // The picture is as bright as ever; `seen` is as dark as the world.
            let left = scene_light();
            let bright = min(there.rgb * left, (seen * 3.0 + 0.05 * left) * there.a);
            seen = mix(seen, bright + seen * (1.0 - there.a), share);
        }
    }

    // Longer and longer steps, about as many metres as the thing is away.
    let begin = 0.05 + distance * 0.004;
    let growth = pow((12.0 + distance * 1.5) / begin, 1.0 / f32(max(STEPS, 1)));
    var before = 0.0;
    var after = begin;
    var hit = false;
    for (var i = 0; i < STEPS; i++) {
        let place = on_screen(world + ray * after);
        if place.distance <= 0.0 || any(place.uv <= vec2<f32>(0.0)) || any(place.uv >= vec2<f32>(1.0)) {
            break;
        }
        let behind = place.distance - distance_at(place.uv);
        // Further behind than the step was long: it went past behind it.
        if behind > 0.0 && behind < (after - before) * 1.2 + 0.1 {
            hit = true;
            break;
        }
        before = after;
        after *= growth;
    }
    if !hit {
        return seen;
    }
    for (var i = 0; i < 5; i++) {
        let middle = 0.5 * (before + after);
        let place = on_screen(world + ray * middle);
        if place.distance > distance_at(place.uv) {
            after = middle;
        } else {
            before = middle;
        }
    }
    let place = on_screen(world + ray * after);
    let miss = abs(place.distance - distance_at(place.uv));
    let share = inside(place.uv) * (1.0 - smoothstep(0.2, 0.7, miss / (1.0 + 0.02 * distance)));
    return mix(seen, textureSampleLevel(scene_color, sky_sampler, place.uv, 0.0).rgb, share * worth);
}

struct Foam {
    // How much of the place it covers; how thick it is there, 0 to 1.
    cover: f32,
    thick: f32,
    // Of its surface, along x and z.
    slope: vec2<f32>,
}

// Metres that the picture of foam covers along the crests; along the way of the
// waves it is longer, because the water pulls foam into streaks.
const FOAM_LARGE: f32 = 3.1;
const FOAM_SMALL: f32 = 0.83;
const FOAM_BUBBLES: f32 = 0.27;
const FOAM_STREAKS: f32 = 1.8;

// `amount`: the part of the water that is covered. `at`: moves with the water.
// `crest`: number of the wave, each has foam of its own.
fn foam_at(amount: f32, at: vec2<f32>, step_x: vec2<f32>, step_y: vec2<f32>, crest: f32) -> Foam {
    let way = settings.drift[1].zw;
    let across = vec2<f32>(-way.y, way.x);
    let own = fract(crest * vec2<f32>(0.618034, 0.754878));
    let place = vec2<f32>(dot(at, way) / FOAM_STREAKS, dot(at, across));
    let dx = vec2<f32>(dot(step_x, way) / FOAM_STREAKS, dot(step_x, across));
    let dy = vec2<f32>(dot(step_y, way) / FOAM_STREAKS, dot(step_y, across));
    let large = textureSampleGrad(foam_film, pattern_sampler, place / FOAM_LARGE + own,
        dx / FOAM_LARGE, dy / FOAM_LARGE);
    // Turned a little, so that the two never meet in the same way again.
    let small = textureSampleGrad(foam_film, pattern_sampler,
        turned(place, 0.9211, 0.3894) / FOAM_SMALL - own,
        turned(dx, 0.9211, 0.3894) / FOAM_SMALL, turned(dy, 0.9211, 0.3894) / FOAM_SMALL);
    // Close to the eye it is seen that all of it is bubbles. They are not streaks.
    let near = 1.0 - smoothstep(0.004, 0.02, max(length(step_x), length(step_y)));
    var bubbles = 0.5;
    if near > 0.0 {
        bubbles = textureSampleGrad(foam_film, pattern_sampler, at / FOAM_BUBBLES,
            step_x / FOAM_BUBBLES, step_y / FOAM_BUBBLES).r;
    }
    let grain = (bubbles - 0.5) * near;
    // The mean of two is seldom near 0 or 1, so it is spread again.
    let film = saturate((large.r * 0.6 + small.r * 0.4 - 0.5) * 1.35 + 0.5 + grain * 0.24);
    let least = 1.0 - amount;
    // From far away single threads are not seen, only how many there are.
    let blurred = smoothstep(0.02, 0.6, max(length(dx), length(dy)));
    let soft = mix(0.045, 0.5, blurred);
    let leans = (large.gb - 0.5) * (128.0 * 0.6 / FOAM_LARGE)
        + turned(small.gb - 0.5, 0.9211, -0.3894) * (128.0 * 0.4 / FOAM_SMALL);
    return Foam(
        smoothstep(least - soft, least + soft, film) * saturate(amount * 8.0),
        saturate((film - least) * 1.6 + 0.1 + grain * 0.35),
        (way * (leans.x / FOAM_STREAKS) + across * leans.y) * (1.0 - blurred),
    );
}

// Metres in a second at which foam is carried past an obstacle.
const FOAM_DRIFT: f32 = 0.75;

struct Contact {
    // How much of the place is covered.
    foam: f32,
    // 1 next to something that the game has told about, and foam there now.
    near: f32,
    now: f32,
}

// Foam where waves hit something: on the side they come from it swells with each
// crest; the water takes it along both sides, and behind it goes away.
fn contact_at(at: vec2<f32>) -> Contact {
    var contact = Contact(0.0, 0.0, 0.0);
    let cell = (at - obstacles.place.xy) / max(obstacles.place.z, 1e-3);
    if obstacles.place.w == 0.0 || any(cell < vec2<f32>(0.0)) || any(cell >= vec2<f32>(128.0)) {
        return contact;
    }
    let near = textureLoad(obstacle_cells, vec2<i32>(cell), 0);
    if near.x == 0u {
        return contact;
    }
    let uneven = water_noise(at * 2.3, 31u);
    for (var i = 0; i < 4; i++) {
        if near[i] == 0u {
            break;
        }
        let it = obstacles.all[near[i] - 1u];
        let away = at - it.shape.xy;
        let along = clamp(dot(away, it.shape.zw) / max(dot(it.shape.zw, it.shape.zw), 1e-4), -1.0, 1.0);
        let gap = length(away - it.shape.zw * along) - it.way.z;
        // How far it reaches along the way of the waves, and across.
        let across = vec2<f32>(-it.way.y, it.way.x);
        let long = abs(dot(it.shape.zw, it.way.xy)) + it.way.z;
        let half_width = abs(dot(it.shape.zw, across)) + it.way.z;
        let ahead = dot(away, it.way.xy);
        let beside = abs(dot(away, across));
        // Seconds since the water here was in front of it.
        let ago = max(ahead + long * 0.6, 0.0) / FOAM_DRIFT;
        let step = min(ago * 2.0, 6.0);
        let whole = i32(step);
        let left = it.foam[whole / 4][whole % 4];
        let next = it.foam[(whole + 1) / 4][(whole + 1) % 4];
        let much = mix(left, next, step - f32(whole)) * it.way.w;
        // Close around it, further out the harder it was hit.
        let wide = (0.20 + 0.85 * much * min(it.way.z + 0.35, 1.0)) * (0.55 + 0.9 * uneven);
        let facing = 1.0 - smoothstep(-long, long, ahead);
        let collar = (1.0 - smoothstep(wide * 0.3, wide, gap)) * mix(0.7, 1.0, facing);
        // Behind it a trail that gets wider and thinner.
        let trail = smoothstep(-long * 0.3, long, ahead)
            * (1.0 - smoothstep(half_width * 0.55, half_width + 0.10 + 0.10 * ago, beside + 0.25 * uneven))
            * exp(-0.65 * ago) * 0.9;
        contact.foam = max(contact.foam, max(collar, trail) * much);
        let close = 1.0 - smoothstep(0.25, 0.5, gap);
        contact.now = max(contact.now, close * much);
        contact.near = max(contact.near, close);
    }
    return contact;
}

// How much of the foam of a breaking wave is left after some seconds: most bubbles
// burst at once, threads of them stay until the wave after the next.
fn foam_left(age: f32) -> f32 {
    return (0.68 * exp(-age * 1.15) + 0.48 * exp(-age * 0.21)) * (1.0 - smoothstep(7.5, 10.5, age));
}

// Metres of water in which the highest waves of all begin to break.
fn breaks_from() -> f32 {
    return pow(5.3 * water.place.w, 0.8);
}

// Low stretches of a wave hardly get white where they break.
fn whiteness(size: f32) -> f32 {
    return smoothstep(0.12, 0.75, size) * (0.75 + 0.3 * size);
}

// The scene below the water at a place on the screen, and 1; all 0 where something
// in front of the water is there, or a part of it: that is not seen through it.
// `least`: the distance of what may be seen.
fn below_at(uv: vec2<f32>, least: f32) -> vec4<f32> {
    let there = textureSampleLevel(scene_color, sky_sampler, uv, 0.0);
    return vec4<f32>(there.rgb, 1.0) * step(least, there.a);
}

const NET_CONTRAST: f32 = 0.9;

// What `water_light.wgsl` has gathered. `at`: see `through_at`; the steps from one pixel to
// the next; `soft`: metres over which it is blurred.
fn light_through_waves(at: vec2<f32>, step_x: vec2<f32>, step_y: vec2<f32>, soft: f32) -> f32 {
    let dx = step_x + vec2<f32>(soft, 0.0);
    let dy = step_y + vec2<f32>(0.0, soft);
    let side = f32(textureDimensions(light_map).x);
    var light = 1.0;
    // The large one, and over it the small one. Both come from the same waves, so nobody
    // sees where one becomes the other.
    for (var i = 1; i >= 0; i--) {
        let area = water.light_areas[i];
        let size = area.z * side;
        let middle = select(water.light_middles.zw, water.light_middles.xy, i == 0);
        let away = abs(at - middle) / size;
        let share = 1.0 - smoothstep(0.36, 0.47, max(away.x, away.y));
        if share > 0.0 {
            let there = textureSampleGrad(light_map, pattern_sampler, (at - area.xy) / size, dx / size, dy / size);
            light = mix(light, there[i], share);
        }
    }
    return light;
}

// The same without the work: two nets that were calculated once, one times the other. The
// waves carry them to and fro, pull them out of shape and brighten them.
fn net_of_light(at: vec2<f32>, step_x: vec2<f32>, step_y: vec2<f32>, soft: f32, swell: Swell, incoming: Incoming) -> f32 {
    let dx = step_x + vec2<f32>(soft, 0.0);
    let dy = step_y + vec2<f32>(0.0, soft);
    // Ripples that go different ways bend it, each net in its own way: so its meshes open,
    // close and change their shape, and it does not slide.
    let a = textureSampleGrad(pattern, pattern_sampler, at / 7.3 + settings.drift[0].xy, dx / 7.3, dy / 7.3).xy - 0.5;
    let b = textureSampleGrad(pattern, pattern_sampler,
        turned(at, 0.7986, 0.6018) / 4.7 + settings.drift[0].zw, dx / 4.7, dy / 4.7).xy - 0.5;
    // The water goes to and fro below the waves.
    let carried = at - swell.offset + (swell.slope + incoming.slope) * 0.6;
    let first = textureSampleGrad(pattern, pattern_sampler,
        (carried + a * 0.5) / 1.9 + settings.nets.xy, dx / 1.9, dy / 1.9).b;
    let second = textureSampleGrad(pattern, pattern_sampler,
        (turned(carried, 0.7071, 0.7071) - b * 0.5) / 2.6 - settings.nets.zw, dx / 2.6, dy / 2.6).b;
    let lines = max(first * second * 16.0 - 0.35, 0.0) * 1.35;
    // Crests are lenses: under them light is dense, under troughs thin.
    let crest = clamp((swell.squeeze.x + swell.squeeze.y) * settings.crests.y, -1.0, 1.0);
    return max(1.0 + (lines - 1.0) * (1.0 + 0.45 * crest) + 0.25 * crest, 0.0);
}

@fragment
fn fs_water(in: WaterOutput) -> @location(0) vec4<f32> {
    let eye = globals.camera_position.xyz;
    let to_world = in.world - eye;
    let distance = length(to_world);
    let view = to_world / distance;
    let depth = dot(to_world, globals.view_forward.xyz);
    let step_x = dpdx(in.rest);
    let step_y = dpdy(in.rest);
    let rest = in.rest;
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let to_light = -globals.light_direction.xyz;

    // --- Shape -------------------------------------------------------------
    let coast = coast_at(rest);
    let open = in.gusts.z;
    let gusts = Gusts(in.gusts.x, in.gusts.y);
    let footprint = max(length(step_x), length(step_y));
    let swell = swell_at(rest, coast.depth, footprint * 0.7,
        mix(1.0, mix(0.12, 1.6, gusts.rough), open), Groups(in.high, in.deep));
    let incoming = incoming_wave(coast, rest);
    let s = swell.slope + incoming.slope;
    let q = swell.squeeze;
    let smooth_normal = normalize(vec3<f32>(
        -s.y * q.z - (1.0 - q.y) * s.x,
        max((1.0 - q.x) * (1.0 - q.y) - q.z * q.z, 0.15),
        -s.x * q.z - (1.0 - q.x) * s.y,
    ));
    // White crests in open water: where the wind is, and the waves are high.
    let folded = saturate((max(q.x + q.y, 0.0) - settings.crests.x) * settings.crests.y);
    let white = folded * settings.crests.z * mix(1.0, 1.6 * gusts.rough * gusts.rough, open);
    // How much less can be seen through it than usual: 1 near the shore.
    let murky = mix(1.0, mix(1.9, 0.55, gusts.tint), open);
    let strength = ripples_at(rest, coast.depth, gusts.rough, open);
    let a = textureSampleGrad(pattern, pattern_sampler, rest / 7.3 + settings.drift[0].xy,
        step_x / 7.3, step_y / 7.3);
    let b = textureSampleGrad(pattern, pattern_sampler,
        turned(rest, 0.7986, 0.6018) / 2.9 + settings.drift[0].zw,
        turned(step_x, 0.7986, 0.6018) / 2.9, turned(step_y, 0.7986, 0.6018) / 2.9);
    let c = textureSampleGrad(pattern, pattern_sampler,
        turned(rest, 0.4848, -0.8746) / 1.13 + settings.drift[1].xy,
        turned(step_x, 0.4848, -0.8746) / 1.13, turned(step_y, 0.4848, -0.8746) / 1.13);
    let ripples_a = ripples_from(a, strength, 1.0, 0.0);
    let ripples_b = ripples_from(b, strength * 0.9, 0.7986, 0.6018);
    let ripples_c = ripples_from(c, strength * 0.6, 0.4848, -0.8746);
    let ripple = ripples_a.slope + ripples_b.slope + ripples_c.slope;
    let lost = swell.lost + ripples_a.lost + ripples_b.lost + ripples_c.lost
        + open * gusts.rough * gusts.rough * 0.016;
    let normal = normalize(smooth_normal - vec3<f32>(ripple.x, 0.0, ripple.y) * smooth_normal.y);
    // Slopes that are too small to be seen make it matte instead.
    let rough = sqrt(lost + 0.0006);

    // --- Light -------------------------------------------------------------
    let facing = to_light.y;
    let shade = light_visibility(in.world, up, facing);
    let sun = globals.light_color.rgb * shade;
    var lamps = LocalSum(vec3<f32>(0.0), vec3<f32>(0.0));
    let shine = sqrt(rough);
    if has_local_lights() {
        lamps = local_light_detailed(in.world, up, normal, -view, vec3<f32>(0.02), max(shine, 0.2));
    }
    lamps.matte += still_lamp_light(in.world, up, normal);
    let arriving = ambient_at(in.world, up) + sun * max(facing, 0.0) + lamps.matte;

    // --- What is below -----------------------------------------------------
    let uv = in.clip_position.xy / vec2<f32>(textureDimensions(scene_color));
    var pixel = vec2<i32>(in.clip_position.xy);
    var straight = textureLoad(scene_distance, pixel, 0).r;
    // At the outline of something in front of the water the copy has that instead of
    // what is below. The pixel next to it knows more.
    if straight < depth * 0.98 - 0.1 {
        let at = pixel;
        for (var i = 0; i < 4; i++) {
            let next = at + vec2<i32>(select(-1, 1, (i & 1) == 1), select(-1, 1, i > 1));
            let there = textureLoad(scene_distance, next, 0).r;
            if there > straight {
                straight = there;
                pixel = next;
            }
        }
        if straight < depth {
            // Nothing is known: open water, without anything close below it.
            straight = depth + 4.0;
        }
    }
    let straight_uv = (vec2<f32>(pixel) + 0.5) / vec2<f32>(textureDimensions(scene_color));
    let through_here = max(straight - depth, 0.0) * distance / depth;
    // Bent, but never so far that something in front of the water is seen in it.
    let bend = (normal.xz - normal.xz * smoothstep(60.0, 200.0, distance)) * min(through_here, 3.0) * 0.25;
    let shifted = vec3<f32>(bend.x, 0.0, bend.y);
    let across = vec2<f32>(
        dot(shifted, globals.view_right.xyz) / dot(globals.view_right.xyz, globals.view_right.xyz),
        -dot(shifted, globals.view_up.xyz) / dot(globals.view_up.xyz, globals.view_up.xyz),
    );
    var below_uv = clamp(uv + across * 0.5 / depth, vec2<f32>(0.001), vec2<f32>(0.999));
    var below = distance_at(below_uv);
    if below < depth {
        below = straight;
        below_uv = straight_uv;
    }
    let through = max(below - depth, 0.0) * distance / depth;
    let deep = through * max(-view.y, 0.0);
    let least = mix(depth, min(below, 50000.0), 0.7);
    let straight_below = below_at(below_uv, least);
    var ground = straight_below.rgb;
    if straight_below.w == 0.0 {
        // Between two pixels, one of which is something else.
        let there = textureLoad(scene_color, vec2<i32>(below_uv * vec2<f32>(textureDimensions(scene_color))), 0);
        ground = select(settings.deep.rgb * arriving, there.rgb, there.a >= depth);
    }
    // To the ground and back up to the eye.
    // Sand and weeds make patches, so the shallow water does not end in a line.
    let clear = exp(-settings.absorption.rgb * ((through + deep) * murky));
    if STEPS > 0 && clear.g > 0.02 {
        // Water is never entirely clear.
        let blur = min(through * 0.006, 0.06) / depth / length(globals.view_up.xyz);
        let wide = vec2<f32>(blur * globals_aspect(), blur);
        let near = below_at(below_uv + wide * vec2<f32>(0.4, 1.0), least)
            + below_at(below_uv + wide * vec2<f32>(-1.0, 0.4), least)
            + below_at(below_uv + wide * vec2<f32>(-0.4, -1.0), least)
            + below_at(below_uv + wide * vec2<f32>(1.0, -0.4), least);
        ground = (ground * 0.4 + 0.15 * near.rgb) / (0.4 + 0.15 * near.w);
        // Light that the waves have gathered into a net of bright lines.
        let shown = smoothstep(0.02, 0.22, deep) * exp(-deep * 0.35) * (1.0 - smoothstep(3.0, 4.8, deep))
            // None under the moon, and hardly any when clouds hide the sun.
            * smoothstep(0.25, 1.3, sky_brightness(sun)) * (1.0 - smoothstep(25.0, 60.0, distance));
        if shown > 0.01 {
            // The place that is seen, through the bent surface: the net lies still on the
            // ground, and both are bent alike.
            let aside = globals.view_right.xyz * ((below_uv.x - uv.x) * 2.0 * depth)
                - globals.view_up.xyz * ((below_uv.y - uv.y) * 2.0 * depth);
            let seen = eye + (to_world + aside) * (below / depth);
            // Where light that goes straight would have come through the calm surface.
            let through_at = seen.xz + settings.lean.xy * max(water.place.x - seen.y, 0.0);
            // The deeper, the less sharp: the sun is no point, and the lines cross.
            let soft = 0.003 + 0.010 * deep;
            var gathered: f32;
            if GATHERED {
                // The net is as sharp as on the ground of the sea. On something that stands
                // higher the light has had less way to come together: its lines are wider
                // and weaker, and just below the surface there are none.
                let own = bends(max(water.place.x + in.height - seen.y, 0.0));
                let ground_there = lit_depth(coast_at(through_at).depth) + in.height;
                let together = saturate(own / max(bends(max(ground_there, 0.0)), 1e-3));
                gathered = light_through_waves(through_at, step_x, step_y, soft + 0.12 * (1.0 - together));
                gathered = mix(1.0, gathered, together);
            } else {
                gathered = net_of_light(through_at, step_x, step_y, soft, swell, incoming);
            }
            // Water bends blue light more than red: cold edges around a warm middle.
            let colors = pow(vec3<f32>(gathered), vec3<f32>(1.12, 1.0, 0.88));
            let lit = sky_brightness(sun) * max(facing, 0.0) / max(sky_brightness(arriving), 1e-4);
            ground *= 1.0 + lit * shown * NET_CONTRAST * (min(colors, vec3<f32>(5.0)) - 1.0);
        }
    }
    // A crest with the sun behind it lets light through.
    let behind_crest = pow(saturate(dot(view, to_light) * 0.5 + 0.5), 4.0)
        * saturate(in.height / 0.8) * saturate(length(s) * 2.0);
    let body = settings.deep.rgb * (1.0 + (1.0 - murky) * vec3<f32>(0.41, 0.78, 0.52))
        * (arriving + sun * behind_crest * 2.5);
    let below_light = ground * clear + body * (1.0 - clear);

    // --- What it reflects --------------------------------------------------
    let to_eye = -view;
    let slopes = sqrt(lost * 0.5);
    let n_v = max(dot(normal, to_eye), 0.02);
    // Of many slopes at once (Bruneton 2010).
    let mirror = 0.02 + 0.98 * pow(1.0 - n_v, 5.0 * exp(-2.69 * slopes)) / (1.0 + 22.7 * slopes * sqrt(slopes));
    var ray = reflect(view, normal);
    // Seen flat, the slopes that face the eye count, and those reflect what is
    // higher.
    ray.y = abs(ray.y) + slopes * 0.8;
    ray = normalize(ray);
    // Things that stand in the water are reflected by its larger slopes: the small
    // ones would tear their picture into shreds.
    let calm = normalize(mix(smooth_normal, normal, 0.45));
    var calm_ray = reflect(view, calm);
    calm_ray.y = abs(calm_ray.y) + 0.02;
    let reflected = reflection(in.world, ray, normalize(calm_ray), distance, rough, mirror);

    // The highlight of the sun or moon, as in `shade_detailed`.
    let alpha = max(rough, 0.03);
    let half_way = normalize(to_light + to_eye);
    let n_h = saturate(dot(normal, half_way));
    let n_l = saturate(dot(normal, to_light));
    let spread = n_h * n_h * (alpha * alpha - 1.0) + 1.0;
    let hidden = 0.5 / max(mix(2.0 * n_l * n_v, n_l + n_v, alpha), 1e-3);
    let grazing = 0.02 + 0.98 * pow(1.0 - saturate(dot(to_light, half_way)), 5.0);
    let glitter = sun * (grazing * min(alpha * alpha / (spread * spread) * hidden, 80.0) * n_l);

    var color = mix(below_light, reflected, mirror) + glitter + lamps.highlight;

    // --- Its edge ----------------------------------------------------------
    // It gets thinner until there is nothing: no line where it meets the ground.
    var film = through_here * max(-view.y, 0.15);
    let on_beach = water.clock.z != 0.0 && coast.depth < water.place.z * 3.0;
    var along = 0.0;
    if on_beach {
        // Grains and hollows hold it back here and let it pass there.
        along = water_noise(rest * 1.7, 15u) * 0.6 + water_noise(rest * 6.0, 16u) * 0.4;
        film = max(film - 0.03 * along, 0.0);
    }
    if coast.depth < 0.0 {
        // On land there is only water that has come from the sea: it has to be higher
        // than all that lies between. A hollow is not filled from below.
        film = mix(min(film, max(in.height + coast.depth + 0.02, 0.0)), film, stillness(coast));
    }
    let edge = smoothstep(0.0, 0.03, film);
    if edge < 1.0 {
        color = mix(textureLoad(scene_color, pixel, 0).rgb, color, edge);
    }

    // --- Foam --------------------------------------------------------------
    var foam = white;
    // Each wave has foam of its own, which gets older, drifts and is pulled apart.
    var crest = select(0.0, f32(incoming.crest), on_beach);
    var old = 0.0;
    // Where even the highest waves do not break yet, there is none.
    if coast.depth < breaks_from() && coast.depth > -0.02 && incoming.rise < 1.0 {
        // No wave breaks along a straight line. Only later, never earlier: before
        // its foot is the end of the wave in front, which has other numbers.
        let ragged = 0.7 * water_noise(rest * 0.45, 13u) + 0.3 * water_noise(rest * 1.9, 14u) - 1.0;
        let front = incoming.rise * SURF_PERIOD;
        let since = incoming.part * SURF_PERIOD - front + ragged * 0.6;
        let there = smoothstep(-0.02, 0.08, coast.depth) * (1.0 - stillness(coast));
        // Water that has broken tumbles down its whole front, down to its foot;
        // before that only the crest is white.
        let foot = -front * mix(0.15, 0.97, incoming.breaking);
        let age = max(since, 0.0);
        // Most bubbles burst at once, threads of them stay.
        let surf = smoothstep(foot, foot * 0.55, since) * foam_left(age) * incoming.breaking
            * whiteness(incoming.size) * there;
        foam = max(foam, surf);
        if surf > 0.0 {
            crest = f32(incoming.crest);
            old = age;
        }
        let older = max(fract(water.clock.x + coast.arrival / SURF_PERIOD) * SURF_PERIOD
            + SURF_PERIOD - front + ragged * 0.6, 0.0);
        if STEPS > 0 {
            // What the wave before has left, until this one covers it. Where this one does
            // not break it stays, and is lifted as the wave goes through below.
            let rest_of_it = foam_left(older) * in.before * there;
            if rest_of_it > surf {
                foam = max(foam, rest_of_it);
                crest = f32((incoming.crest + 1023u) & 1023u);
                old = older;
            }
        }
    }
    // The edge of the water on the beach: a thin line of bubbles while it comes,
    // of which little is left when it goes.
    if on_beach {
        let coming = 1.0 - smoothstep(SURF_UP * 0.8, 0.8, incoming.part);
        let line = 1.0 - smoothstep(0.002, 0.004 + 0.030 * along * along, film);
        foam = max(foam, line * (0.2 + 0.7 * coming) * smoothstep(0.2, 0.7, along + 0.2 * coming));
        // Shreds that the wave has carried up with it.
        foam = max(foam, 0.30 * (0.3 + 0.7 * coming) * (1.0 - smoothstep(0.0, water.place.z * 1.3, film)));
    }
    // Around what stands in the water.
    let contact = contact_at(in.world.xz);
    let hit = min(contact.foam, 1.0);
    foam = max(foam, hit * (2.0 - hit) * 0.95 * smoothstep(0.0, 0.03, film));
    if coast.depth > 0.35 {
        // Whatever the game has not told about, such as legs, has a thin edge all the time.
        let edge = 0.55 * (1.0 - smoothstep(0.02, 0.22, through_here));
        foam = max(foam, edge * mix(1.0, 0.25 + contact.now, contact.near));
    }
    foam *= settings.deep.w * (1.0 - stillness(coast));
    if foam > 0.03 {
        // Eddies pull it out of shape; it goes to and fro with the water.
        let eddies = vec2<f32>(water_noise(rest * 0.31, 11u), water_noise(rest * 0.31, 12u)) - 0.5;
        // Old foam is pulled into longer shreds, and the water that runs back off the
        // beach takes it out to sea.
        // One direction for the whole beach: `coast.slowness` jumps at the edge of a pool,
        // and the foam would be pulled into stripes there.
        let moved = rest + settings.drift[1].zw * (0.9 * incoming.height + 0.2 * old) + eddies * 2.0;
        // Thicker here, thinner there, in other places for each wave.
        foam *= 0.42 + 1.16 * water_noise(rest * 0.23, 17u + u32(crest));
        let white = foam_at(foam, moved, step_x, step_y, crest);
        // The last millimetres of water carry single bubbles.
        let cover = white.cover * smoothstep(0.0, 0.0025, film);
        if cover > 0.0 {
            // A film of bubbles a few centimetres high: it has a side towards the
            // light and one away from it.
            let bumpy = normalize(mix(up, normal, 0.8) - vec3<f32>(white.slope.x, 0.0, white.slope.y) * 0.02);
            // Lit like everything that is matte. Light of a low sun does not only
            // graze it, it goes on from bubble to bubble. Some light gets lost
            // between them, the more the thinner the foam is.
            let grazed = saturate((dot(bumpy, to_light) + 0.3) / 1.3);
            let light = (ambient_at(in.world, bumpy) * 0.75 + sun * grazed + lamps.matte)
                * mix(0.42, 0.68, white.thick);
            color = mix(color, light, cover * mix(0.72, 0.96, white.thick));
        }
    }
    let shown = show_cascade(color, in.world);
    if has_sky() {
        return vec4<f32>(with_sky_fog(shown, in.world), 1.0);
    }
    return vec4<f32>(with_fog(shown, distance), 1.0);
}

fn globals_aspect() -> f32 {
    return length(globals.view_up.xyz) / length(globals.view_right.xyz);
}
