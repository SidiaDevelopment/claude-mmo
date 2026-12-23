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
    // 1 / (cosine of where the cone begins to fade - that of its edge); shadow,
    // -1 without; how large it is; 1 if it lights nothing above itself while it
    // has no shadow.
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
    shadows: array<LocalShadow, 32>,
    lights: array<LocalLight>,
}

@group(2) @binding(5) var<storage, read> local: LocalLights;
// For each cell where its list begins (24 bits) and how long it is; then the
// lists.
@group(2) @binding(6) var<storage, read> local_cells: array<u32>;
@group(2) @binding(7) var local_shadow_map: texture_depth_2d_array;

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

fn locally_lit_at(map: i32, uv: vec2<f32>, depth: f32) -> f32 {
    return textureSampleCompareLevel(local_shadow_map, shadow_sampler, uv, map, depth);
}

// The same filter as `soft_lit_at`.
fn soft_locally_lit_at(map: i32, clip: vec2<f32>, depth: f32, size: f32) -> f32 {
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
    sum += w0.x * w0.y * locally_lit_at(map, origin + vec2<f32>(p0.x, p0.y), depth);
    sum += w1.x * w0.y * locally_lit_at(map, origin + vec2<f32>(p1.x, p0.y), depth);
    sum += w2.x * w0.y * locally_lit_at(map, origin + vec2<f32>(p2.x, p0.y), depth);
    sum += w0.x * w1.y * locally_lit_at(map, origin + vec2<f32>(p0.x, p1.y), depth);
    sum += w1.x * w1.y * locally_lit_at(map, origin + vec2<f32>(p1.x, p1.y), depth);
    sum += w2.x * w1.y * locally_lit_at(map, origin + vec2<f32>(p2.x, p1.y), depth);
    sum += w0.x * w2.y * locally_lit_at(map, origin + vec2<f32>(p0.x, p2.y), depth);
    sum += w1.x * w2.y * locally_lit_at(map, origin + vec2<f32>(p1.x, p2.y), depth);
    sum += w2.x * w2.y * locally_lit_at(map, origin + vec2<f32>(p2.x, p2.y), depth);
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

// How much of a light arrives. `facing`: cosine of the angle between the normal
// and the way to the light. `soft`: with the good filter.
fn local_visibility(
    index: u32,
    world: vec3<f32>,
    normal: vec3<f32>,
    facing: f32,
    soft: bool,
) -> f32 {
    let slot = i32(local.lights[index].more.y);
    if slot < 0 {
        return under_cap(index, world);
    }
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
    var lit: f32;
    if soft {
        lit = soft_locally_lit_at(map, at.xy, at.z, numbers.w);
    } else {
        lit = locally_lit_at(map, at.xy * vec2<f32>(0.5, -0.5) + 0.5, at.z);
    }
    // Its shadow comes in place of the cap.
    if origin.w < 1.0 {
        return mix(under_cap(index, world), lit, origin.w);
    }
    return lit;
}

// On a matte surface.
fn local_light(world: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    let near = lights_near(world);
    var sum = vec3<f32>(0.0);
    for (var i = 0u; i < near.y; i++) {
        let index = local_cells[near.x + i];
        let ray = ray_to(index, world);
        let facing = dot(normal, ray.to_light);
        let strength = facing * max(ray.color.r, max(ray.color.g, ray.color.b));
        if strength > 0.0005 {
            sum += ray.color * facing * local_visibility(index, world, normal, facing, true);
        }
    }
    if near.y == 0u {
        return sum;
    }
    return sum * beside_daylight();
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
    let a = roughness * roughness;
    let n_v = max(dot(normal, to_eye), 1e-3);
    for (var i = 0u; i < near.y; i++) {
        let index = local_cells[near.x + i];
        let ray = ray_to(index, world);
        let facing = dot(smooth_normal, ray.to_light);
        let n_l = dot(normal, ray.to_light);
        if min(facing, n_l) * max(ray.color.r, max(ray.color.g, ray.color.b)) <= 0.0002 {
            continue;
        }
        let arriving = ray.color * n_l * saturate(facing * 10.0)
            * local_visibility(index, world, smooth_normal, facing, true);
        sum.matte += arriving;

        // Something large and close is reflected as something large: the
        // highlight gets wider, and so less bright.
        let wide = min(a + 0.35 * local.lights[index].more.z / ray.distance, 1.0);
        let half_way = normalize(ray.to_light + to_eye);
        let n_h = saturate(dot(normal, half_way));
        let spread = n_h * n_h * (wide * wide - 1.0) + 1.0;
        let lobe = wide * wide / (spread * spread);
        let hidden = 0.5 / max(mix(2.0 * n_l * n_v, n_l + n_v, a), 1e-3);
        let grazing = pow(1.0 - saturate(dot(ray.to_light, half_way)), 5.0);
        let mirror = reflecting + (1.0 - reflecting) * grazing;
        sum.highlight += arriving * mirror * min(lobe * hidden, 50.0);
    }
    let strength = beside_daylight();
    return LocalSum(sum.matte * strength, sum.highlight * strength);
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
