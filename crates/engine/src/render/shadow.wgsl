// The shadows of the sun. Behind `common.wgsl` and `sky.wgsl` in every shader that is lit; see
// `shadow.rs`.

@group(2) @binding(0) var shadow_map: texture_depth_2d_array;
@group(2) @binding(1) var shadow_sampler: sampler_comparison;

// Of everything that stands still in a place; see `baked.rs`.
@group(2) @binding(9) var still_sun_map: texture_depth_2d_array;

fn lit_at(map: i32, uv: vec2<f32>, depth: f32) -> f32 {
    return textureSampleCompareLevel(shadow_map, shadow_sampler, uv, map, depth);
}

// A 5x5 texel tent filter from 9 bilinear samples.
fn soft_lit_at(map: i32, clip: vec2<f32>, depth: f32) -> f32 {
    let size = globals.cascades.numbers.y;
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
    sum += w0.x * w0.y * lit_at(map, origin + vec2<f32>(p0.x, p0.y), depth);
    sum += w1.x * w0.y * lit_at(map, origin + vec2<f32>(p1.x, p0.y), depth);
    sum += w2.x * w0.y * lit_at(map, origin + vec2<f32>(p2.x, p0.y), depth);
    sum += w0.x * w1.y * lit_at(map, origin + vec2<f32>(p0.x, p1.y), depth);
    sum += w1.x * w1.y * lit_at(map, origin + vec2<f32>(p1.x, p1.y), depth);
    sum += w2.x * w1.y * lit_at(map, origin + vec2<f32>(p2.x, p1.y), depth);
    sum += w0.x * w2.y * lit_at(map, origin + vec2<f32>(p0.x, p2.y), depth);
    sum += w1.x * w2.y * lit_at(map, origin + vec2<f32>(p1.x, p2.y), depth);
    sum += w2.x * w2.y * lit_at(map, origin + vec2<f32>(p2.x, p2.y), depth);
    return sum / 144.0;
}

// How much of a place belongs to the next cascade, or to none after the last
// one.
fn beyond(map: i32, distance: f32) -> f32 {
    let size = globals.cascades.maps[map].size;
    return smoothstep(0.0, 1.0, (distance - size.z) * size.w);
}

// `soft`: with the good filter instead of two samples.
fn filtered(map: i32, clip: vec2<f32>, depth: f32, soft: bool) -> f32 {
    if soft {
        return soft_lit_at(map, clip, depth);
    }
    let uv = clip * vec2<f32>(0.5, -0.5) + 0.5;
    let step = vec2<f32>(1.0 / globals.cascades.numbers.y, 0.0);
    return 0.5 * (lit_at(map, uv - step, depth) + lit_at(map, uv + step, depth));
}

// The only map, without what cascades need.
fn sun_in_single(world: vec3<f32>, offset: vec3<f32>, lift: f32, soft: bool) -> f32 {
    let texel = globals.cascades.maps[0].size.x;
    let clip = globals.cascades.maps[0].view_projection * vec4<f32>(world + offset * texel, 1.0);
    let edge = max(abs(clip.x), abs(clip.y));
    if edge >= 1.0 || clip.z >= 1.0 {
        return 1.0;
    }
    let light = filtered(0, clip.xy, clip.z - lift * texel * globals.cascades.maps[0].size.y, soft);
    // Fades out towards the edge of the covered area instead of ending there.
    return mix(light, 1.0, smoothstep(0.8, 1.0, edge));
}

// Where two cascades change into each other, one that counts for less than this has the
// simple filter: both with the good one cost twice as much on most of what one sees. It
// must not count for much when its filter changes, or one would see a line there.
const MINOR: f32 = 0.35;

fn sun_in_cascades(world: vec3<f32>, offset: vec3<f32>, lift: f32, soft: bool) -> f32 {
    let distance = distance(world, globals.camera_position.xyz);
    // The last one is not one of these if there is a map of the whole place.
    let far = globals.cascades.numbers.w != 0.0;
    let count = i32(globals.cascades.numbers.x) - select(0, 1, far);
    var light = 0.0;
    // Not decided by the cascades so far.
    var open = 1.0;
    for (var map = 0; map < count; map++) {
        let size = globals.cascades.maps[map].size;
        let next = beyond(map, distance);
        if next >= 1.0 {
            continue;
        }
        let clip = globals.cascades.maps[map].view_projection
            * vec4<f32>(world + offset * size.x, 1.0);
        // Cannot happen in what the camera sees.
        if max(abs(clip.x), abs(clip.y)) >= 1.0 || clip.z >= 1.0 {
            break;
        }
        let depth = clip.z - lift * size.x * size.y;
        let share = open * (1.0 - next);
        light += share * filtered(map, clip.xy, depth, soft && share > MINOR);
        open *= next;
        if open <= 0.0 {
            break;
        }
    }
    if far && open > 0.0 {
        return light + open * sun_far_away(count, world, offset, lift, soft && open > MINOR);
    }
    return light + open;
}

fn past_still_things_of(
    map: i32,
    world: vec3<f32>,
    offset: vec3<f32>,
    lift: f32,
    soft: bool,
) -> f32 {
    let numbers = globals.still_sun[map];
    let clip = globals.still_sun_view[map] * vec4<f32>(world + offset * numbers.x, 1.0);
    if max(abs(clip.x), abs(clip.y)) >= 1.0 || clip.z >= 1.0 {
        return 1.0;
    }
    let depth = clip.z - lift * numbers.x * numbers.y;
    let uv = clip.xy * vec2<f32>(0.5, -0.5) + 0.5;
    if !soft {
        return textureSampleCompareLevel(still_sun_map, shadow_sampler, uv, map, depth);
    }
    let step = 0.75 * numbers.z;
    var sum = 0.0;
    sum += textureSampleCompareLevel(still_sun_map, shadow_sampler, uv + vec2<f32>(-step, -step), map, depth);
    sum += textureSampleCompareLevel(still_sun_map, shadow_sampler, uv + vec2<f32>(step, -step), map, depth);
    sum += textureSampleCompareLevel(still_sun_map, shadow_sampler, uv + vec2<f32>(-step, step), map, depth);
    sum += textureSampleCompareLevel(still_sun_map, shadow_sampler, uv + vec2<f32>(step, step), map, depth);
    return 0.25 * sum;
}

fn past_still_things(world: vec3<f32>, offset: vec3<f32>, lift: f32, soft: bool) -> f32 {
    let now = globals.still_sun_now;
    let light = past_still_things_of(i32(now.x), world, offset, lift, soft);
    if now.z >= 1.0 {
        return light;
    }
    // The sun has moved on: one comes gradually in place of the other.
    return mix(past_still_things_of(i32(now.y), world, offset, lift, soft), light, now.z);
}

// `moving`: the cascade of who moves.
fn sun_far_away(
    moving: i32,
    world: vec3<f32>,
    offset: vec3<f32>,
    lift: f32,
    soft: bool,
) -> f32 {
    let still = past_still_things(world, offset, lift, soft);
    let next = beyond(moving, distance(world, globals.camera_position.xyz));
    if still <= 0.0 || next >= 1.0 {
        return still;
    }
    let size = globals.cascades.maps[moving].size;
    let clip = globals.cascades.maps[moving].view_projection
        * vec4<f32>(world + offset * size.x, 1.0);
    if max(abs(clip.x), abs(clip.y)) >= 1.0 || clip.z >= 1.0 {
        return still;
    }
    let light = filtered(moving, clip.xy, clip.z - lift * size.x * size.y, false);
    return min(still, mix(light, 1.0, next));
}

// How much of the light arrives at a place: 0 in full shadow, 1 without any.
// `offset`: where to look it up instead, and `lift`: how much closer to the
// light, both in texels of the map.
fn sun_at(world: vec3<f32>, offset: vec3<f32>, lift: f32, soft: bool) -> f32 {
    if globals.still_sun_now.w == 1.0 {
        let still = past_still_things(world, offset, lift, soft);
        if still <= 0.0 {
            return 0.0;
        }
        // Only who moves is in the other one.
        return min(still, sun_in_single(world, offset, lift, false));
    }
    if globals.cascades.numbers.x > 1.0 {
        return sun_in_cascades(world, offset, lift, soft);
    }
    return sun_in_single(world, offset, lift, soft);
}

// For a surface; `facing` is the cosine of the angle to the light.
fn light_visibility(world: vec3<f32>, normal: vec3<f32>, facing: f32) -> f32 {
    if globals.cascades.numbers.x == 0.0 || facing <= 0.0 {
        return below_clouds(world);
    }
    // The filter reads up to 2.5 texels away. On a surface at an angle to the
    // light those lie at another depth; looking up a point that far above the
    // surface keeps it from shadowing itself.
    let slope = sqrt(max(1.0 - facing * facing, 0.0));
    return sun_at(world, normal * (0.5 + 3.0 * slope), 1.0, true) * below_clouds(world);
}

// From fewer samples, for what has no smooth surface: nobody sees the edge of a
// shadow on grass and leaves.
fn thin_visibility(world: vec3<f32>) -> f32 {
    if globals.cascades.numbers.x == 0.0 {
        return below_clouds(world);
    }
    return sun_at(world, -globals.light_direction.xyz * 2.0, 0.0, false) * below_clouds(world);
}

// Colours the cascades, for looking for their borders. A single map is not
// coloured.
fn show_cascade(color: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    if globals.cascades.numbers.z == 0.0 || globals.cascades.numbers.x < 2.0 {
        return color;
    }
    var colors = array<vec3<f32>, 4>(
        vec3<f32>(1.0, 0.3, 0.3),
        vec3<f32>(0.3, 1.0, 0.3),
        vec3<f32>(0.35, 0.5, 1.0),
        vec3<f32>(1.0, 0.9, 0.2),
    );
    let distance = distance(world, globals.camera_position.xyz);
    var tint = vec3<f32>(0.0);
    var open = 1.0;
    for (var map = 0; map < i32(globals.cascades.numbers.x); map++) {
        let next = beyond(map, distance);
        tint += open * (1.0 - next) * colors[map];
        open *= next;
    }
    return color * (tint + open);
}
