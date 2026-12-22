// The surface of the water. Compiled after `tone.wgsl`, `common.wgsl`, `sky.wgsl`,
// `shadow.wgsl`, `lights.wgsl` and `water_model.wgsl`. It is drawn as something
// solid: what is seen through it comes from a copy of the scene, so that it can be
// bent, coloured and blurred.

struct WaterSettings {
    // Light that a metre of water takes away; slope of the ripples.
    absorption: vec4<f32>,
    // Colour of deep water; how much foam there is.
    deep: vec4<f32>,
    // How much a crest has to be squeezed together to break, 1 / until it is all
    // foam, how much of it is seen.
    crests: vec4<f32>,
    // Where the three layers of ripples and the foam have moved to.
    drift: array<vec4<f32>, 2>,
}

@group(1) @binding(0) var<uniform> settings: WaterSettings;
@group(1) @binding(1) var scene_color: texture_2d<f32>;
@group(1) @binding(2) var scene_distance: texture_2d<f32>;
// Slope of ripples along x and z (in 1 / 8, 0.5 is level), foam, and the square of
// the slope (in 1 / 32).
@group(1) @binding(3) var pattern: texture_2d<f32>;
@group(1) @binding(4) var pattern_sampler: sampler;
// The sky on the screen, small and blurred, times the share of it in each pixel.
@group(1) @binding(5) var small_sky: texture_2d<f32>;

// Steps on the way of a reflected ray over the screen; 0: only the sky is
// reflected.
override STEPS: i32 = 0;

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
    @location(0) world: vec3<f32>,
    // Where this water would be without waves.
    @location(1) rest: vec2<f32>,
    // Height of the surface above the calm one.
    @location(2) height: f32,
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
    let swell = swell_at(rest, coast.depth, spacing);
    let incoming = incoming_wave(coast, rest);
    var out: WaterOutput;
    out.height = swell.height + incoming.height;
    out.rest = rest;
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

fn turned(v: vec2<f32>, c: f32, s: f32) -> vec2<f32> {
    return vec2<f32>(v.x * c - v.y * s, v.x * s + v.y * c);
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
        return mix(haze_color(direction), sky.cloud_mean.rgb, share);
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
// `rough`: how much the ray really is a bundle.
fn reflection(world: vec3<f32>, ray: vec3<f32>, distance: f32, rough: f32, mirror: f32) -> vec3<f32> {
    var seen = sky_above(ray);
    // What is hardly seen is not worth a search.
    let worth = smoothstep(0.03, 0.06, mirror) * (1.0 - smoothstep(90.0, 140.0, distance));
    if STEPS == 0 || worth <= 0.0 {
        return seen;
    }
    // The picture of the sky itself, with its clouds. The sun in it would be there
    // twice.
    let end = globals.view_projection * vec4<f32>(ray, 0.0);
    if end.w > 0.0 {
        let uv = end.xy / end.w * vec2<f32>(0.5, -0.5) + 0.5;
        // Waves that face the eye reflect what is above the picture: over a small
        // slope from one to the other, so it needs a wide border.
        let border = min(uv, 1.0 - uv);
        let share = smoothstep(0.0, 0.15, border.x) * smoothstep(0.0, 0.45, uv.y)
            * step(uv.y, 1.0) * (1.0 - smoothstep(0.15, 0.40, rough));
        if share > 0.0 {
            let there = textureSampleLevel(small_sky, sky_sampler, uv, 0.0);
            let bright = min(there.rgb, (seen * 3.0 + 0.05) * there.a);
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
    let share = inside(place.uv) * (1.0 - smoothstep(0.2, 0.6, miss / (1.0 + 0.02 * distance)));
    return mix(seen, textureSampleLevel(scene_color, sky_sampler, place.uv, 0.0).rgb, share * worth);
}

// How much foam covers a place: `amount` from 0 to more than 1, in the shape of the
// pattern.
fn foam_cover(amount: f32, shape: f32) -> f32 {
    return smoothstep(1.0 - amount, 1.35 - amount, shape) * saturate(amount * 6.0);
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
    let swell = swell_at(rest, coast.depth, max(length(step_x), length(step_y)) * 0.7);
    let incoming = incoming_wave(coast, rest);
    let s = swell.slope + incoming.slope;
    let q = swell.squeeze;
    let smooth_normal = normalize(vec3<f32>(
        -s.y * q.z - (1.0 - q.y) * s.x,
        max((1.0 - q.x) * (1.0 - q.y) - q.z * q.z, 0.15),
        -s.x * q.z - (1.0 - q.x) * s.y,
    ));
    // Gusts, and quiet water where it is only a film.
    let strength = settings.absorption.w
        * (0.55 + 0.75 * water_noise(rest / 37.0, 7u))
        * (0.25 + 0.75 * smoothstep(-0.05, 0.6, coast.depth));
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
    let lost = swell.lost + ripples_a.lost + ripples_b.lost + ripples_c.lost;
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
    let arriving = ambient_from(up) + sun * max(facing, 0.0) + lamps.matte;

    // --- What is below -----------------------------------------------------
    let uv = in.clip_position.xy / vec2<f32>(textureDimensions(scene_color));
    let straight = textureLoad(scene_distance, vec2<i32>(in.clip_position.xy), 0).r;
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
        below_uv = uv;
    }
    let through = max(below - depth, 0.0) * distance / depth;
    let deep = through * max(-view.y, 0.0);
    var ground = textureSampleLevel(scene_color, sky_sampler, below_uv, 0.0).rgb;
    // To the ground and back up to the eye.
    let clear = exp(-settings.absorption.rgb * (through + deep));
    if STEPS > 0 && clear.g > 0.02 {
        // Water is never entirely clear.
        let blur = min(through * 0.006, 0.06) / depth / length(globals.view_up.xyz);
        let wide = vec2<f32>(blur * globals_aspect(), blur);
        ground = ground * 0.4 + 0.15 * (
            textureSampleLevel(scene_color, sky_sampler, below_uv + wide * vec2<f32>(0.4, 1.0), 0.0).rgb
            + textureSampleLevel(scene_color, sky_sampler, below_uv + wide * vec2<f32>(-1.0, 0.4), 0.0).rgb
            + textureSampleLevel(scene_color, sky_sampler, below_uv + wide * vec2<f32>(-0.4, -1.0), 0.0).rgb
            + textureSampleLevel(scene_color, sky_sampler, below_uv + wide * vec2<f32>(1.0, -0.4), 0.0).rgb);
        // Bright lines that the waves throw on the ground.
        let on_ground = (in.world + view * through).xz;
        let first = textureSampleGrad(pattern, pattern_sampler, on_ground / 2.3 + settings.drift[0].zw,
            step_x / 2.3, step_y / 2.3).b;
        let second = textureSampleGrad(pattern, pattern_sampler, on_ground.yx / 2.9 - settings.drift[0].xy,
            step_x / 2.9, step_y / 2.9).b;
        let lines = min(first, second);
        let lit = sky_brightness(sun) * max(facing, 0.0) / max(sky_brightness(arriving), 1e-4);
        ground *= 1.0 + lit * (lines * 2.2 - 0.45) * smoothstep(0.05, 0.5, deep) * exp(-deep * 0.5);
    }
    // A crest with the sun behind it lets light through.
    let behind_crest = pow(saturate(dot(view, to_light) * 0.5 + 0.5), 4.0)
        * saturate(in.height / 0.8) * saturate(length(s) * 2.0);
    let body = settings.deep.rgb * (arriving + sun * behind_crest * 2.5);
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
    let reflected = reflection(in.world, ray, distance, rough, mirror);

    // The highlight of the sun or moon, as in `shade_detailed`.
    let alpha = max(rough, 0.03);
    let half_way = normalize(to_light + to_eye);
    let n_h = saturate(dot(normal, half_way));
    let n_l = saturate(dot(normal, to_light));
    let spread = n_h * n_h * (alpha * alpha - 1.0) + 1.0;
    let hidden = 0.5 / max(mix(2.0 * n_l * n_v, n_l + n_v, alpha), 1e-3);
    let grazing = 0.02 + 0.98 * pow(1.0 - saturate(dot(to_light, half_way)), 5.0);
    let glitter = sun * (grazing * min(alpha * alpha / (spread * spread) * hidden, 80.0) * n_l);

    // --- Foam --------------------------------------------------------------
    // On crests in open water.
    let folded = saturate((max(q.x + q.y, 0.0) - settings.crests.x) * settings.crests.y);
    var foam = folded * settings.crests.z;
    // Where waves break, and what they leave behind them.
    let since = (incoming.part - incoming.rise) * SURF_PERIOD;
    var surf = 0.0;
    if since < 0.0 {
        surf = 0.95 * smoothstep(-incoming.rise * SURF_PERIOD, 0.0, since);
    } else {
        surf = 0.95 * exp(-since * 0.8) + 0.12;
    }
    foam = max(foam, surf * incoming.breaking * (0.55 + 0.6 * incoming.size) * smoothstep(-0.02, 0.1, coast.depth));
    // The edge of the water on the beach: a line while it comes, shreds when it
    // goes.
    let film = incoming.height + coast.depth;
    let coming = 1.0 - smoothstep(SURF_UP * 0.8, 0.75, incoming.part);
    if water.clock.z != 0.0 && coast.depth < water.place.z * 3.0 {
        let line = 1.0 - smoothstep(0.0, 0.04 + 0.10 * water.place.z, film);
        foam = max(foam, line * (0.35 + 0.75 * coming));
        foam = max(foam, 0.42 * (0.4 + 0.6 * coming) * (1.0 - smoothstep(0.0, water.place.z * 1.2, film)));
    }
    // Around what stands in the water.
    if coast.depth > 0.35 {
        foam = max(foam, 0.55 * (1.0 - smoothstep(0.02, 0.22, through_here)));
    }
    foam *= settings.deep.w;
    var color = mix(below_light, reflected, mirror) + glitter + lamps.highlight;
    if foam > 0.01 {
        // It goes to and fro with the water.
        // The ripples pull its web out of shape.
        let moved = rest - coast.slowness * incoming.height * 1.5
            + 0.5 * vec2<f32>(water_noise(rest * 0.9, 11u), water_noise(rest * 0.9, 12u));
        // Thicker here, thinner there.
        foam *= 0.55 + 0.6 * water_noise(rest * 0.45, 13u) + 0.3 * water_noise(rest * 1.7, 14u);
        let coarse = textureSampleGrad(pattern, pattern_sampler, moved / 1.9 + settings.drift[1].zw,
            step_x / 1.9, step_y / 1.9).b;
        let fine = textureSampleGrad(pattern, pattern_sampler, moved.yx / 0.67 + settings.drift[1].zw,
            step_x.yx / 0.67, step_y.yx / 0.67).b;
        let cover = foam_cover(foam, coarse * 0.65 + fine * 0.35);
        let rounded = normalize(mix(up, normal, 0.7));
        let light = ambient_from(rounded) + sun * max(dot(rounded, to_light), 0.0) + lamps.matte;
        color = mix(color, light * 0.8, cover * 0.92);
    }

    // --- Its edge ----------------------------------------------------------
    // No line where it meets the ground.
    let edge = saturate(through_here * max(-view.y, 0.15) / 0.025);
    if edge < 1.0 {
        color = mix(textureLoad(scene_color, vec2<i32>(in.clip_position.xy), 0).rgb, color, edge);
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
