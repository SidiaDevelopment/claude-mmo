// Streams and ponds. Compiled after `water.wgsl`, from which it has the bindings, the
// ripples and what is reflected. No waves, no shore: only what is needed for fresh
// water that is seen from a bridge.

struct InlandInput {
    @location(0) position: vec3<f32>,
    // Metres along the way it flows and across.
    @location(1) along: vec2<f32>,
    // Where that is in the world.
    @location(2) way: vec2<f32>,
    // How fast it flows, how white it is.
    @location(3) flow: vec2<f32>,
}

struct InlandOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) along: vec2<f32>,
    @location(2) way: vec2<f32>,
    @location(3) flow: vec2<f32>,
}

// Light that a metre of fresh water takes away, and its own colour: greener and less
// clear than the sea.
const FRESH: vec3<f32> = vec3<f32>(1.15, 0.55, 0.75);
const FRESH_DEEP: vec3<f32> = vec3<f32>(0.020, 0.045, 0.030);

@vertex
fn vs_inland(in: InlandInput) -> InlandOutput {
    var out: InlandOutput;
    out.clip_position = globals.view_projection * vec4<f32>(in.position, 1.0);
    out.world = in.position;
    out.along = in.along;
    out.way = in.way;
    out.flow = in.flow;
    return out;
}

// `turns`: whole pictures in a minute, so that nothing jumps when the clock begins
// again.
fn flown(turns: vec2<f32>) -> vec2<f32> {
    return fract(settings.crests.w / 60.0 * turns);
}

@fragment
fn fs_inland(in: InlandOutput) -> @location(0) vec4<f32> {
    let to_world = in.world - globals.camera_position.xyz;
    let distance = length(to_world);
    let view = to_world / distance;
    let depth = dot(to_world, globals.view_forward.xyz);
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let to_light = -globals.light_direction.xyz;
    let step_x = dpdx(in.along);
    let step_y = dpdy(in.along);
    let world_x = dpdx(in.world.xz);
    let world_y = dpdy(in.world.xz);

    // --- Ripples: pulled long and carried along where it flows, and the wind's.
    let way = normalize(in.way + vec2<f32>(1e-5, 0.0));
    let long = vec2<f32>(1.0 / 2.1, 1.0 / 1.2);
    let a = textureSampleGrad(pattern, pattern_sampler, in.along * long - flown(vec2<f32>(19.0, 0.0)),
        step_x * long, step_y * long);
    let b = textureSampleGrad(pattern, pattern_sampler,
        turned(in.along, 0.8, 0.6) / 0.9 - flown(vec2<f32>(32.0, 24.0)),
        turned(step_x, 0.8, 0.6) / 0.9, turned(step_y, 0.8, 0.6) / 0.9);
    let c = textureSampleGrad(pattern, pattern_sampler, in.world.xz / 2.9 + settings.nets.xy,
        world_x / 2.9, world_y / 2.9);
    let strong = settings.absorption.w * in.flow.x * (1.3 + 2.0 * in.flow.y);
    let ripples_a = ripples_from(a, strong * 1.2, 1.0, 0.0);
    let ripples_b = ripples_from(b, strong, 0.8, 0.6);
    let ripples_c = ripples_from(c, settings.absorption.w * 0.35, 1.0, 0.0);
    let own = ripples_a.slope + ripples_b.slope;
    let slope = way * own.x + vec2<f32>(-way.y, way.x) * own.y + ripples_c.slope;
    let lost = ripples_a.lost + ripples_b.lost + ripples_c.lost;
    let normal = normalize(vec3<f32>(-slope.x, 1.0, -slope.y));
    let rough = sqrt(lost + 0.0008);

    // --- Light, as on the sea.
    let sun = globals.light_color.rgb * light_visibility(in.world, up, to_light.y);
    var lamps = LocalSum(vec3<f32>(0.0), vec3<f32>(0.0));
    if has_local_lights() {
        lamps = local_light_detailed(in.world, up, normal, -view, vec3<f32>(0.02), max(sqrt(rough), 0.2));
    }
    lamps.matte += still_lamp_light(in.world, up, normal);
    let arriving = ambient_at(in.world, up) + sun * max(to_light.y, 0.0) + lamps.matte;

    // --- What is below.
    let pixel = vec2<i32>(in.clip_position.xy);
    let uv = in.clip_position.xy / vec2<f32>(textureDimensions(scene_color));
    let straight = max(textureLoad(scene_distance, pixel, 0).r, depth);
    let through_here = (straight - depth) * distance / depth;
    let bend = vec3<f32>(normal.x, 0.0, normal.z) * min(through_here, 1.5) * 0.35;
    let across = vec2<f32>(
        dot(bend, globals.view_right.xyz) / dot(globals.view_right.xyz, globals.view_right.xyz),
        -dot(bend, globals.view_up.xyz) / dot(globals.view_up.xyz, globals.view_up.xyz),
    );
    var below_uv = clamp(uv + across * 0.5 / depth, vec2<f32>(0.001), vec2<f32>(0.999));
    var below = distance_at(below_uv);
    if below < depth {
        below = straight;
        below_uv = uv;
    }
    let through = max(below - depth, 0.0) * distance / depth;
    let deep = through * max(-view.y, 0.0);
    let ground = textureSampleLevel(scene_color, sky_sampler, below_uv, 0.0).rgb;
    let clear = exp(-FRESH * (through + deep));
    let below_light = ground * clear + FRESH_DEEP * arriving * (1.0 - clear);

    // --- What it reflects.
    let slopes = sqrt(lost * 0.5);
    let n_v = max(dot(normal, -view), 0.02);
    let mirror = 0.02 + 0.98 * pow(1.0 - n_v, 5.0 * exp(-2.69 * slopes)) / (1.0 + 22.7 * slopes * sqrt(slopes));
    var ray = reflect(view, normal);
    ray.y = abs(ray.y) + slopes * 0.8;
    var calm_ray = reflect(view, normalize(mix(up, normal, 0.45)));
    calm_ray.y = abs(calm_ray.y) + 0.02;
    // It lies between banks, which hide most of the sky from it: only as much is mirrored
    // as arrives.
    let open = saturate(sky_brightness(ambient_at(in.world, up)) / max(sky_brightness(sky_above(up)) * 2.2, 1e-4));
    let reflected = reflection(in.world, normalize(ray), normalize(calm_ray), distance, rough, mirror) * mix(0.45, 1.0, open);
    let alpha = max(rough, 0.05);
    let half_way = normalize(to_light - view);
    let n_h = saturate(dot(normal, half_way));
    let n_l = saturate(dot(normal, to_light));
    let spread = n_h * n_h * (alpha * alpha - 1.0) + 1.0;
    let hidden = 0.5 / max(mix(2.0 * n_l * n_v, n_l + n_v, alpha), 1e-3);
    let grazing = 0.02 + 0.98 * pow(1.0 - saturate(dot(to_light, half_way)), 5.0);
    let glitter = sun * (grazing * min(alpha * alpha / (spread * spread) * hidden, 40.0) * n_l);
    var color = mix(below_light, reflected, mirror) + glitter + lamps.highlight;

    // --- Foam where it falls, and threads of it along the banks.
    let film = through_here * max(-view.y, 0.15);
    let bank = in.flow.x * (1.0 - smoothstep(0.02, 0.12, film)) * 0.3;
    let foam = max(in.flow.y, bank);
    if foam > 0.02 {
        let size = vec2<f32>(1.0 / 1.5, 1.0 / 0.6);
        let seen = textureSampleGrad(foam_film, pattern_sampler, in.along * size - flown(vec2<f32>(33.0, 0.0)),
            step_x * size, step_y * size);
        let least = 1.0 - foam;
        let cover = smoothstep(least - 0.12, least + 0.12, seen.r) * smoothstep(0.0, 0.01, film);
        let light = (ambient_at(in.world, up) * 0.75 + sun * saturate((to_light.y + 0.3) / 1.3) + lamps.matte) * 0.55;
        color = mix(color, light, cover * 0.8);
    }

    // Thinner and thinner until there is nothing: no line where it meets the ground.
    let edge = smoothstep(0.0, 0.05, film);
    color = mix(textureLoad(scene_color, pixel, 0).rgb, color, edge);
    let shown = show_cascade(color, in.world);
    if has_sky() {
        return vec4<f32>(with_sky_fog(shown, in.world), 1.0);
    }
    return vec4<f32>(with_fog(shown, distance), 1.0);
}
