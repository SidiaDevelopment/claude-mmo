// Light of the local lights, for everything that the sun lights too. Behind
// `shadow.wgsl`; see `lights.rs` and `local_shadow.rs`. Only to be called if
// `has_local_lights`: without any nothing here is read, and the picture is, bit by
// bit, the one from before there were local lights.

struct LocalLight {
    // Where it is; 1 / radius.
    place: vec4<f32>,
    // Its light at one metre; size, squared.
    color: vec4<f32>,
    // Direction of the cone; cosine of its edge, -2 without one.
    cone: vec4<f32>,
    // 1 / (cosine of where the cone begins to fade - that of its edge); sharp
    // shadow, -1 without; plain shadow, -1 without; 1 if it lights nothing above
    // itself while it has no shadow.
    more: vec4<f32>,
}

struct LocalShadow {
    // Where the light was when the maps were drawn; how much of the shadow is
    // seen.
    origin: vec4<f32>,
    // First map, how many there are (1 or 6), size of a texel at a distance of
    // one metre, texels per side.
    numbers: vec4<f32>,
    maps: array<mat4x4<f32>, 6>,
}

struct LocalLights {
    // From a place relative to the camera to where it is in the grid of cells,
    // times its depth.
    right: vec4<f32>,
    up: vec4<f32>,
    // Depth of the first slice, slices for each doubling after that, how much
    // daylight counts.
    slices: vec4<f32>,
    // Cells to the right, up and forwards.
    size: vec4<u32>,
    // 32 sharp ones, then 128 plain ones.
    shadows: array<LocalShadow, 160>,
    lights: array<LocalLight>,
}

@group(2) @binding(5) var<storage, read> local: LocalLights;
// For each cell where its list begins (24 bits) and how long it is; then the
// lists.
@group(2) @binding(6) var<storage, read> local_cells: array<u32>;
@group(2) @binding(7) var sharp_shadow_map: texture_depth_2d_array;
@group(2) @binding(8) var plain_shadow_map: texture_depth_2d_array;
const FIRST_PLAIN: i32 = 32;

fn has_local_lights() -> bool {
    return globals.switches.x != 0.0;
}

// First entry and number of the lights that may reach a place. What is out of
// view gets those at the edge of it.
fn lights_near(world: vec3<f32>) -> vec2<u32> {
    let place = world - globals.camera_position.xyz;
    let depth = dot(place, globals.view_forward.xyz);
    let at = vec2<f32>(dot(place, local.right.xyz), dot(place, local.up.xyz)) / max(depth, 0.01);
    let size = vec3<f32>(local.size.xyz);
    let part = vec3<f32>(
        (at * 0.5 + 0.5) * size.xy,
        1.0 + log2(max(depth, 0.001) / local.slices.x) * local.slices.y,
    );
    let cell = vec3<u32>(clamp(part, vec3<f32>(0.0), size - 1.0));
    let entry = local_cells[cell.x + local.size.x * (cell.y + local.size.y * cell.z)];
    return vec2<u32>(entry & 0xffffffu, entry >> 24u);
}

// The eye gets used to daylight and hardly notices a lantern then. The exposure
// is the same at all times, so the lamps have to get weaker instead. A full moon
// gives about 0.3, noon more than 1.
fn beside_daylight() -> f32 {
    let day = ambient_from(vec3<f32>(0.0, 1.0, 0.0))
        + globals.light_color.rgb * max(-globals.light_direction.y, 0.0);
    return 1.0 / (1.0 + local.slices.z * max(sky_brightness(day) - 0.3, 0.0));
}

struct LocalRay {
    to_light: vec3<f32>,
    distance: f32,
    // What a white surface facing the light would get.
    color: vec3<f32>,
}

fn ray_to(index: u32, world: vec3<f32>) -> LocalRay {
    let light = local.lights[index];
    let way = light.place.xyz - world;
    let squared = dot(way, way);
    let distance = max(sqrt(squared), 1e-4);
    let to_light = way / distance;
    // The square of the distance, softened near the light and bent to reach zero
    // at the radius.
    let part = distance * light.place.w;
    let left = saturate(1.0 - part * part * part * part);
    var amount = left * left * (1.0 + light.color.w) / (squared + light.color.w);
    if light.cone.w > -2.0 {
        let inside = saturate((dot(-to_light, light.cone.xyz) - light.cone.w) * light.more.x);
        amount *= inside * inside * (3.0 - 2.0 * inside);
    }
    return LocalRay(to_light, distance, light.color.rgb * amount);
}

fn locally_lit_at(maps: texture_depth_2d_array, map: i32, uv: vec2<f32>, depth: f32) -> f32 {
    return textureSampleCompareLevel(maps, shadow_sampler, uv, map, depth);
}

// The same filter as `soft_lit_at`.
fn soft_locally_lit_at(
    map: i32,
    clip: vec2<f32>,
    depth: f32,
    size: f32,
) -> f32 {
    let at = (clip * vec2<f32>(0.5, -0.5) + 0.5) * size;
    let base = floor(at + 0.5);
    let f = at + 0.5 - base;
    let origin = (base - 0.5) / size;
    let w0 = 4.0 - 3.0 * f;
    let w1 = vec2<f32>(7.0);
    let w2 = 1.0 + 3.0 * f;
    let p0 = ((3.0 - 2.0 * f) / w0 - 2.0) / size;
    let p1 = ((3.0 + f) / w1) / size;
    let p2 = (f / w2 + 2.0) / size;
    var sum = 0.0;
    sum += w0.x * w0.y * locally_lit_at(sharp_shadow_map, map, origin + vec2<f32>(p0.x, p0.y), depth);
    sum += w1.x * w0.y * locally_lit_at(sharp_shadow_map, map, origin + vec2<f32>(p1.x, p0.y), depth);
    sum += w2.x * w0.y * locally_lit_at(sharp_shadow_map, map, origin + vec2<f32>(p2.x, p0.y), depth);
    sum += w0.x * w1.y * locally_lit_at(sharp_shadow_map, map, origin + vec2<f32>(p0.x, p1.y), depth);
    sum += w1.x * w1.y * locally_lit_at(sharp_shadow_map, map, origin + vec2<f32>(p1.x, p1.y), depth);
    sum += w2.x * w1.y * locally_lit_at(sharp_shadow_map, map, origin + vec2<f32>(p2.x, p1.y), depth);
    sum += w0.x * w2.y * locally_lit_at(sharp_shadow_map, map, origin + vec2<f32>(p0.x, p2.y), depth);
    sum += w1.x * w2.y * locally_lit_at(sharp_shadow_map, map, origin + vec2<f32>(p1.x, p2.y), depth);
    sum += w2.x * w2.y * locally_lit_at(sharp_shadow_map, map, origin + vec2<f32>(p2.x, p2.y), depth);
    return sum / 144.0;
}

// What a capped light without a shadow leaves: nothing well above it, where the
// roof is that it hangs under.
fn under_cap(index: u32, world: vec3<f32>) -> f32 {
    let light = local.lights[index];
    if light.more.w == 0.0 {
        return 1.0;
    }
    let way = world - light.place.xyz;
    let up = way.y / max(length(way), 1e-4);
    return 1.0 - smoothstep(0.0, 0.3, up);
}

// From four samples: a plain map is seen from far away or for a moment.
fn plainly_lit_at(map: i32, clip: vec2<f32>, depth: f32, size: f32) -> f32 {
    let uv = clip * vec2<f32>(0.5, -0.5) + 0.5;
    let step = 0.75 / size;
    var sum = 0.0;
    sum += locally_lit_at(plain_shadow_map, map, uv + vec2<f32>(-step, -step), depth);
    sum += locally_lit_at(plain_shadow_map, map, uv + vec2<f32>(step, -step), depth);
    sum += locally_lit_at(plain_shadow_map, map, uv + vec2<f32>(-step, step), depth);
    sum += locally_lit_at(plain_shadow_map, map, uv + vec2<f32>(step, step), depth);
    return 0.25 * sum;
}

// How much of a light its shadow `slot` lets through. `facing`: cosine of the angle
// between the normal and the way to the light. `soft`: a sharp one with the good filter.
fn past_things(
    slot: i32,
    world: vec3<f32>,
    normal: vec3<f32>,
    facing: f32,
    soft: bool,
) -> f32 {
    let origin = local.shadows[slot].origin;
    let numbers = local.shadows[slot].numbers;
    var way = world - origin.xyz;
    let far = abs(way);
    let texel = numbers.z * max(max(far.x, far.y), max(far.z, 0.01));
    // As for the sun: looked up a little above the surface, and closer to the
    // light.
    let slope = sqrt(max(1.0 - facing * facing, 0.0));
    way += normal * texel * (0.5 + 3.0 * slope);
    way -= normalize(way) * texel;

    var face = 0;
    if numbers.y > 1.0 {
        let size = abs(way);
        if size.x >= size.y && size.x >= size.z {
            face = select(0, 1, way.x < 0.0);
        } else if size.y >= size.z {
            face = select(2, 3, way.y < 0.0);
        } else {
            face = select(4, 5, way.z < 0.0);
        }
    }
    let clip = local.shadows[slot].maps[face] * vec4<f32>(origin.xyz + way, 1.0);
    if clip.w <= 0.0 {
        return 1.0;
    }
    let at = clip.xyz / clip.w;
    // In front of where shadows start; or beside the cone, where there is no
    // light.
    if at.z <= 0.0 || max(abs(at.x), abs(at.y)) >= 1.0 {
        return 1.0;
    }
    let map = i32(numbers.x) + face;
    if slot >= FIRST_PLAIN {
        return plainly_lit_at(map, at.xy, at.z, numbers.w);
    }
    if soft {
        return soft_locally_lit_at(map, at.xy, at.z, numbers.w);
    }
    return locally_lit_at(sharp_shadow_map, map, at.xy * vec2<f32>(0.5, -0.5) + 0.5, at.z);
}

// How much of a light arrives: behind its sharp shadow if it has one, else behind
// its plain one, else as far as its cap says. One comes gradually in place of the
// other.
fn local_visibility(
    index: u32,
    world: vec3<f32>,
    normal: vec3<f32>,
    facing: f32,
    soft: bool,
) -> f32 {
    let sharp = i32(local.lights[index].more.y);
    var sharpness = 0.0;
    var lit = 1.0;
    if sharp >= 0 {
        sharpness = local.shadows[sharp].origin.w;
        if sharpness > 0.0 {
            lit = past_things(sharp, world, normal, facing, soft);
        }
        if sharpness >= 1.0 {
            return lit;
        }
    }
    let plain = i32(local.lights[index].more.z);
    var other = 1.0;
    var strength = 0.0;
    if plain >= 0 {
        strength = local.shadows[FIRST_PLAIN + plain].origin.w;
        if strength > 0.0 {
            other = past_things(FIRST_PLAIN + plain, world, normal, facing, soft);
        }
    }
    if strength < 1.0 {
        other = mix(under_cap(index, world), other, strength);
    }
    return mix(other, lit, sharpness);
}

// Below this one does not see what a light adds, and below twice as much it fades. Most
// lights that reach a place are so weak there, and each costs a look at its shadow.
const UNSEEN: f32 = 0.004;
// Up to this a light, and up to this many metres from the camera a place, does not
// need the good filter for its shadow.
const FAINT: f32 = 0.03;
const NEAR_BY: f32 = 20.0;
// Nor does a light that adds less than this part of what those before it add: where many
// overlap only the few strongest have it.
const MINOR_LIGHT: f32 = 0.25;

// How much of a light counts that adds `amount` to a white surface.
fn worth(amount: f32) -> f32 {
    return saturate(amount / UNSEEN - 1.0);
}

fn near_by(world: vec3<f32>) -> bool {
    return distance(world, globals.camera_position.xyz) < NEAR_BY;
}

// On a matte surface.
fn local_light(world: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    let near = lights_near(world);
    if near.y == 0u {
        return vec3<f32>(0.0);
    }
    let beside = beside_daylight();
    let close = near_by(world);
    var before = 0.0;
    var sum = vec3<f32>(0.0);
    for (var i = 0u; i < near.y; i++) {
        let index = local_cells[near.x + i];
        let ray = ray_to(index, world);
        let facing = dot(normal, ray.to_light);
        let amount = beside * facing * max(ray.color.r, max(ray.color.g, ray.color.b));
        let part = worth(amount);
        if part > 0.0 {
            let soft = close && amount > max(FAINT, MINOR_LIGHT * before);
            before += amount;
            sum += ray.color * facing * part
                * local_visibility(index, world, normal, facing, soft);
        }
    }
    return sum * beside;
}

struct LocalSum {
    matte: vec3<f32>,
    highlight: vec3<f32>,
}

// With bumps and highlights, as `shade_detailed` does it for the sun.
fn local_light_detailed(
    world: vec3<f32>,
    smooth_normal: vec3<f32>,
    normal: vec3<f32>,
    to_eye: vec3<f32>,
    reflecting: vec3<f32>,
    roughness: f32,
) -> LocalSum {
    var sum = LocalSum(vec3<f32>(0.0), vec3<f32>(0.0));
    let near = lights_near(world);
    if near.y == 0u {
        return sum;
    }
    let beside = beside_daylight();
    let close = near_by(world);
    var before = 0.0;
    let a = roughness * roughness;
    let n_v = max(dot(normal, to_eye), 1e-3);
    for (var i = 0u; i < near.y; i++) {
        let index = local_cells[near.x + i];
        let ray = ray_to(index, world);
        let facing = dot(smooth_normal, ray.to_light);
        let n_l = dot(normal, ray.to_light);
        let amount = beside * min(facing, n_l)
            * max(ray.color.r, max(ray.color.g, ray.color.b));
        let part = worth(amount);
        if part <= 0.0 {
            continue;
        }
        let soft = close && amount > max(FAINT, MINOR_LIGHT * before);
        before += amount;
        let arriving = ray.color * n_l * part * saturate(facing * 10.0)
            * local_visibility(index, world, smooth_normal, facing, soft);
        sum.matte += arriving;

        // Something large and close is reflected as something large: the
        // highlight gets wider, and so less bright.
        let wide = min(a + 0.35 * sqrt(local.lights[index].color.w) / ray.distance, 1.0);
        let half_way = normalize(ray.to_light + to_eye);
        let n_h = saturate(dot(normal, half_way));
        let spread = n_h * n_h * (wide * wide - 1.0) + 1.0;
        let lobe = wide * wide / (spread * spread);
        let hidden = 0.5 / max(mix(2.0 * n_l * n_v, n_l + n_v, a), 1e-3);
        let grazing = pow(1.0 - saturate(dot(ray.to_light, half_way)), 5.0);
        let mirror = reflecting + (1.0 - reflecting) * grazing;
        sum.highlight += arriving * mirror * min(lobe * hidden, 50.0);
    }
    return LocalSum(sum.matte * beside, sum.highlight * beside);
}

// On thin or soft things, calculated for a vertex: light gets around and
// through. `wrap`: how much of it, 0 to 0.5. `place` says which lights to take:
// it must be in view if anything of the thing is.
fn local_light_soft(
    world: vec3<f32>,
    place: vec3<f32>,
    normal: vec3<f32>,
    wrap: f32,
    shadows: bool,
) -> vec3<f32> {
    let near = lights_near(place);
    if near.y == 0u {
        return vec3<f32>(0.0);
    }
    var sum = vec3<f32>(0.0);
    for (var i = 0u; i < near.y; i++) {
        let index = local_cells[near.x + i];
        let ray = ray_to(index, world);
        let facing = saturate(dot(normal, ray.to_light) * (1.0 - wrap) + wrap);
        let color = ray.color * facing;
        if max(color.r, max(color.g, color.b)) > 0.001 {
            if shadows {
                sum += color * local_visibility(index, world, ray.to_light, 1.0, false);
            } else {
                sum += color;
            }
        }
    }
    return sum * beside_daylight();
}

// --- Lamps that stand still, worked out once for a place; see `baked.rs` ---------

// How much arrives in each cell of the place, and from where, times that.
@group(2) @binding(10) var still_lamps: texture_3d<f32>;
// The place seen from above.
@group(2) @binding(11) var still_tops: texture_depth_2d;

// 0 if nothing is more than a bit above a place. That bit is the thing itself.
fn is_below_top(world: vec3<f32>) -> f32 {
    let higher = world + vec3<f32>(0.0, 0.25, 0.0);
    let seen = (globals.still_tops_view * vec4<f32>(higher, 1.0)).xyz;
    let at = seen.xy * vec2<f32>(0.5, -0.5) + 0.5;
    return 1.0 - textureSampleCompareLevel(still_tops, shadow_sampler, at, seen.z);
}

// 0 on the outside of a roof, also on the lower edges of its tiles. A wall has its roof
// above it behind its surface, the underside of a roof in front of it.
fn is_below_something(world: vec3<f32>, normal: vec3<f32>) -> f32 {
    return max(is_below_top(world - normal * 0.15), is_below_top(world + normal * 0.2));
}

// From the lamps that are turned up together, with an intensity of 1. `at`: 0 to 1.
fn from_still_group(
    world: vec3<f32>,
    at: vec3<f32>,
    group: f32,
    smooth_normal: vec3<f32>,
    normal: vec3<f32>,
) -> f32 {
    // The cells of the groups are above each other and must not blend.
    let groups = globals.still_lamps_low.w;
    let edge = 0.5 * groups / f32(textureDimensions(still_lamps).z);
    let up = (clamp(at.z, edge, 1.0 - edge) + group) / groups;
    let there = vec3<f32>(at.xy, up);
    let sum = textureSampleLevel(still_lamps, surroundings_sampler, there, 0.0);
    let strong = length(sum.xyz);
    let from_lamps = sum.xyz / max(strong, 1e-5);
    // A cell has light on both sides of a roof. What shines on its back must not be seen
    // on the bumps of its front.
    let facing = dot(smooth_normal, from_lamps);
    // Right for a single lamp, and for light from everywhere.
    let amount = strong * clamp(dot(normal, from_lamps), 0.0, max(facing * 2.0, 0.0))
        + 0.25 * max(sum.w - strong, 0.0) * saturate(1.0 + 2.0 * facing);
    // The lower edges of tiles look at the lamps below the roof, and a cell is larger than
    // the roof is thick.
    let from_below = saturate(-from_lamps.y * 4.0);
    if amount * from_below > 0.0 {
        let below = is_below_something(world, smooth_normal);
        if below < 1.0 {
            // Above a roof it is dark, while around a pennant the light goes on.
            let higher = min(at.z + globals.still_lamps_scale.z, 1.0 - edge);
            let above = textureSampleLevel(
                still_lamps,
                surroundings_sampler,
                vec3<f32>(at.xy, (higher + group) / groups),
                0.0,
            );
            let open = saturate(1.5 * above.w / max(sum.w, 1e-5));
            return amount * mix(1.0, max(below, open), from_below);
        }
    }
    return amount;
}

// On a matte surface; `normal` may have bumps. Nothing without such lamps.
fn still_lamp_light(
    world: vec3<f32>,
    smooth_normal: vec3<f32>,
    normal: vec3<f32>,
) -> vec3<f32> {
    let low = globals.still_lamps_low;
    if low.w == 0.0 {
        return vec3<f32>(0.0);
    }
    let scale = globals.still_lamps_scale;
    // In the air in front of the surface, but not behind a lamp that hangs on it.
    let at = (world + smooth_normal * scale.w * 0.35 - low.xyz).xzy * scale.xyz;
    if any(at <= vec3<f32>(0.0)) || any(at >= vec3<f32>(1.0)) {
        return vec3<f32>(0.0);
    }
    var light = vec3<f32>(0.0);
    for (var group = 0u; group < u32(low.w); group++) {
        let color = globals.still_lamps_colors[group].rgb;
        // Lanterns by day.
        if color.r + color.g + color.b > 0.0 {
            light += color * from_still_group(world, at, f32(group), smooth_normal, normal);
        }
    }
    // As `beside_daylight`.
    let day = ambient_from(vec3<f32>(0.0, 1.0, 0.0))
        + globals.light_color.rgb * max(-globals.light_direction.y, 0.0);
    let beside = globals.still_lamps_colors[0].w;
    return light / (1.0 + beside * max(sky_brightness(day) - 0.3, 0.0));
}
