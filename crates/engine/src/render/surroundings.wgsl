// The other steps of `surroundings.rs`. All pictures lie with x, z and y of the
// world along their three axes. Where a surface hides the light of the sky or of
// the sun is found by walking through the cells in steps that get longer with the
// distance, in smaller versions of the pictures (Crassin et al. 2011).

struct Place {
    // Lowest corner; side of a cell in metres.
    low: vec4<f32>,
    // Number of cells along x, z and y.
    cells: vec4<u32>,
    // Direction to the sun or moon; how far is looked, in metres.
    to_sun: vec4<f32>,
    // Rays for the sky and for the sun; first layer of this step.
    rays: vec4<u32>,
}

const PER_CELL: u32 = 10u;
const WHOLE: f32 = 4096.0;
// The largest density that a picture holds; the same is in `through`.
const DENSEST: f32 = 4.0;
const LAST_LEVEL: f32 = 2.0;
// What is thrown back where there is no ground.
const SEA: vec3<f32> = vec3<f32>(0.06, 0.09, 0.10);

@group(0) @binding(0) var<uniform> place: Place;
@group(0) @binding(1) var<storage, read> sums: array<u32>;
// For each axis, how much hides a view along it.
@group(0) @binding(2) var dense: texture_3d<f32>;
// For each axis, whether that faces up or down it; how much there is.
@group(0) @binding(3) var sides: texture_3d<f32>;
@group(0) @binding(4) var colors: texture_3d<f32>;
@group(0) @binding(5) var smooth_sampler: sampler;
// What `cs_see` has found, and `cs_shine`.
@group(0) @binding(6) var seen: texture_3d<f32>;
@group(0) @binding(7) var shone: texture_3d<f32>;
@group(1) @binding(0) var out_a: texture_storage_3d<rgba8unorm, write>;
@group(1) @binding(1) var out_b: texture_storage_3d<rgba8unorm, write>;
@group(1) @binding(2) var out_c: texture_storage_3d<rgba8unorm, write>;

// --- What is where ---------------------------------------------------------

@compute @workgroup_size(4, 4, 4)
fn cs_fill(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= place.cells.xyz) {
        return;
    }
    let first = (id.x + place.cells.x * (id.y + place.cells.y * id.z)) * PER_CELL;
    var up = vec3<f32>(0.0);
    var down = vec3<f32>(0.0);
    var color = vec3<f32>(0.0);
    for (var i = 0u; i < 3u; i++) {
        up[i] = f32(sums[first + i * 2u]) / WHOLE;
        down[i] = f32(sums[first + i * 2u + 1u]) / WHOLE;
        color[i] = f32(sums[first + 6u + i]) / WHOLE;
    }
    // Front and back of the same thing hide only once.
    let cover = max(up, down);
    // A wall lets nothing through, wherever it lies between the cells; a post
    // hides only as much as it is wide.
    let density = cover * mix(vec3<f32>(1.0), vec3<f32>(3.5), smoothstep(vec3<f32>(0.25), vec3<f32>(0.8), cover));
    let total = dot(up + down, vec3<f32>(1.0));
    let weight = min(total, 1.0);
    let side = (up - down) / max(up + down, vec3<f32>(1e-4));
    let tint = color / max(f32(sums[first + 9u]) / WHOLE, 1e-4);
    textureStore(out_a, id, vec4<f32>(min(density / DENSEST, vec3<f32>(1.0)), 1.0));
    textureStore(out_b, id, vec4<f32>(0.5 + 0.5 * side * weight, weight));
    textureStore(out_c, id, vec4<f32>(min(tint, vec3<f32>(1.0)) * weight, weight));
}

// Eight cells become one.
@compute @workgroup_size(4, 4, 4)
fn cs_shrink(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= textureDimensions(out_a)) {
        return;
    }
    var a = vec4<f32>(0.0);
    var b = vec4<f32>(0.0);
    var c = vec4<f32>(0.0);
    for (var i = 0u; i < 8u; i++) {
        let from_cell = id * 2u + vec3<u32>(i & 1u, (i >> 1u) & 1u, i >> 2u);
        a += textureLoad(dense, from_cell, 0);
        b += textureLoad(sides, from_cell, 0);
        c += textureLoad(colors, from_cell, 0);
    }
    // One passes through two of the cells instead of one.
    textureStore(out_a, id, min(a / 4.0, vec4<f32>(1.0)));
    textureStore(out_b, id, b / 8.0);
    textureStore(out_c, id, c / 8.0);
}

// --- Rays --------------------------------------------------------------------

fn at_in(world: vec3<f32>) -> vec3<f32> {
    return ((world - place.low.xyz) / place.low.w).xzy / vec3<f32>(place.cells.xyz);
}

fn middle_of(cell: vec3<u32>) -> vec3<f32> {
    return place.low.xyz + (vec3<f32>(cell.xzy) + 0.5) * place.low.w;
}

// Where rays of a cell begin: in front of what is in it. From the middle they
// would run into the ground that the cell itself is on.
fn before(cell: vec3<u32>) -> vec3<f32> {
    let side = (textureLoad(sides, cell, 0).rgb - 0.5) * 2.0;
    return middle_of(cell) + side / max(length(side), 1.0) * place.low.w;
}

struct Walk {
    // How much light gets through.
    left: f32,
    // Where most of the rest was stopped, and the version of the pictures there.
    stopped: f32,
    level: f32,
}

// `wide`: width of the ray at a distance of 1.
fn walk(origin: vec3<f32>, direction: vec3<f32>, wide: f32, reach: f32) -> Walk {
    let cell = place.low.w;
    let top = place.low.y + f32(place.cells.z) * cell;
    let along = abs(direction);
    var out = Walk(1.0, reach, 0.0);
    var found = false;
    var t = cell * 0.9;
    while t < reach {
        let at = origin + direction * t;
        if at.y > top || at.y < place.low.y {
            break;
        }
        let width = max(cell, t * wide);
        let level = min(log2(width / cell), LAST_LEVEL);
        let side = cell * exp2(level);
        let length = side * 0.8;
        let density = textureSampleLevel(dense, smooth_sampler, at_in(at), level).rgb * DENSEST;
        out.left *= exp(-dot(density, along) * length / side);
        if !found && out.left < 0.5 {
            found = true;
            out.stopped = t;
            out.level = level;
        }
        if out.left < 0.02 {
            out.left = 0.0;
            break;
        }
        t += length;
    }
    return out;
}

// Evenly over the upper half, or with twice the number of rays all around.
fn ray(index: u32, count: u32) -> vec3<f32> {
    let height = 1.0 - (f32(index) + 0.5) / f32(count);
    let angle = f32(index) * 2.3999632;
    let level = sqrt(max(1.0 - height * height, 0.0));
    return vec3<f32>(level * cos(angle), height, level * sin(angle));
}

struct Found {
    // How much of what is seen there faces us and not away.
    front: f32,
    // Of the front, in the sun.
    lit: f32,
    color: vec3<f32>,
}

fn look(at: vec3<f32>, direction: vec3<f32>, level: f32) -> Found {
    let uv = at_in(at);
    let density = textureSampleLevel(dense, smooth_sampler, uv, level).rgb;
    let side = textureSampleLevel(sides, smooth_sampler, uv, level);
    let color = textureSampleLevel(colors, smooth_sampler, uv, level);
    let up = clamp((side.rgb - 0.5) * 2.0 / max(side.a, 1e-3), vec3<f32>(-1.0), vec3<f32>(1.0));
    let seen_from = sign(direction);
    let share = abs(direction) * density + 1e-5;
    let front = share * (0.5 - 0.5 * seen_from * up);
    let sun = max(-seen_from * place.to_sun.xyz, vec3<f32>(0.0));
    let total = dot(front, vec3<f32>(1.0));
    return Found(
        total / dot(share, vec3<f32>(1.0)),
        dot(front, sun) / max(total, 1e-6),
        color.rgb / max(color.a, 1e-3),
    );
}

// --- The sky -------------------------------------------------------------------

// Rays at least this high tell what is inside of something.
const STEEP: f32 = 0.4;

@compute @workgroup_size(4, 4, 4)
fn cs_see(@builtin(global_invocation_id) id: vec3<u32>) {
    let cell = id + vec3<u32>(0u, 0u, place.rays.z);
    if any(cell >= place.cells.xyz) {
        return;
    }
    let origin = before(cell);
    let count = place.rays.x;
    let wide = sqrt(8.0 / f32(count));
    var open = 0.0;
    var from_where = vec3<f32>(0.0);
    var behind = 0.0;
    for (var i = 0u; i < count; i++) {
        let direction = ray(i, count);
        let path = walk(origin, direction, wide, place.to_sun.w);
        open += path.left;
        from_where += direction * path.left;
        if path.left < 0.5 {
            let hit = look(origin + direction * path.stopped, direction, path.level);
            // Low rays graze the ground that the cell is on and say nothing.
            behind += f32(hit.front < 0.3 && direction.y > STEEP);
        }
    }
    // Who sees the back of things is inside of them. Nobody asks for the light
    // there, but the cells beside it would mix it into theirs.
    if behind > 0.35 * (1.0 - STEEP) * f32(count) {
        textureStore(out_a, cell, vec4<f32>(0.0));
        return;
    }
    let part = 1.0 / f32(count);
    textureStore(out_a, cell, vec4<f32>(0.5 + 0.5 * from_where * part, max(open * part, 0.004)));
}

// Copies that to where the scene reads it. Cells inside of something get what
// those around them have.
@compute @workgroup_size(4, 4, 4)
fn cs_spread(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= place.cells.xyz) {
        return;
    }
    let own = textureLoad(seen, id, 0);
    if own.a > 0.0 {
        textureStore(out_a, id, own);
        return;
    }
    var sum = vec4<f32>(0.0);
    var weights = 0.0;
    let last = vec3<i32>(place.cells.xyz) - 1;
    for (var i = 0; i < 27; i++) {
        let step = vec3<i32>(i % 3, (i / 3) % 3, i / 9) - 1;
        let other = textureLoad(seen, clamp(vec3<i32>(id) + step, vec3<i32>(0), last), 0);
        if other.a > 0.0 {
            let weight = 1.0 / f32(dot(step, step));
            sum += other * weight;
            weights += weight;
        }
    }
    if weights == 0.0 {
        textureStore(out_a, id, vec4<f32>(0.5, 0.5, 0.5, 0.0));
        return;
    }
    textureStore(out_a, id, sum / weights);
}

// --- The sun ---------------------------------------------------------------------

// Whether the sun gets to each cell; how much of the sky does; 1 if it is not
// inside of something.
@compute @workgroup_size(4, 4, 4)
fn cs_shine(@builtin(global_invocation_id) id: vec3<u32>) {
    let cell = id + vec3<u32>(0u, 0u, place.rays.z);
    if any(cell >= place.cells.xyz) {
        return;
    }
    let sky = textureLoad(seen, cell, 0);
    if sky.a == 0.0 || place.to_sun.y <= 0.0 {
        textureStore(out_a, cell, vec4<f32>(0.0, sky.a, f32(sky.a > 0.0), 1.0));
        return;
    }
    let path = walk(before(cell), place.to_sun.xyz, 0.05, place.to_sun.w * 1.5);
    textureStore(out_a, cell, vec4<f32>(path.left, sky.a, 1.0, 1.0));
}

// Where in a block of cells, `side` along each side, there is air.
fn air_in(first: vec3<i32>, side: i32) -> vec4<f32> {
    var sum = vec4<f32>(0.0);
    let last = vec3<i32>(place.cells.xyz) - 1;
    for (var i = 0; i < side * side * side; i++) {
        let step = vec3<i32>(i % side, (i / side) % side, i / (side * side));
        let cell = first + step;
        if any(cell < vec3<i32>(0)) || any(cell > last) {
            continue;
        }
        if textureLoad(seen, cell, 0).a > 0.0 {
            sum += vec4<f32>(middle_of(vec3<u32>(cell)), 1.0);
        }
    }
    return sum;
}

// What arrives of the light of the sun by way of one surface, for a sun of
// strength 1. Two pictures lie side by side behind that of the sky, both with half
// as many cells: the square root of the light, and the direction that it comes
// from with, last, the square root of what surfaces throw back of the sky.
@compute @workgroup_size(4, 4, 4)
fn cs_gather(@builtin(global_invocation_id) id: vec3<u32>) {
    let half = place.cells.xyz / 2u;
    let cell = id + vec3<u32>(0u, 0u, place.rays.z);
    if any(cell >= half) {
        return;
    }
    let to_a = cell + vec3<u32>(0u, 0u, place.cells.z);
    let to_b = to_a + vec3<u32>(half.x, 0u, 0u);
    let corner = vec3<i32>(cell * 2u);
    var air = air_in(corner, 2);
    if air.w == 0.0 {
        air = air_in(corner - 1, 4);
    }
    if air.w == 0.0 {
        textureStore(out_a, to_a, vec4<f32>(0.0));
        textureStore(out_a, to_b, vec4<f32>(0.5, 0.5, 0.5, 0.0));
        return;
    }
    let origin = air.xyz / air.w;
    let count = place.rays.y;
    let wide = sqrt(16.0 / f32(count));
    var light = vec3<f32>(0.0);
    var from_where = vec3<f32>(0.0);
    var brightness = 0.0;
    var by_sky = 0.0;
    let eye = vec3<f32>(0.2126, 0.7152, 0.0722);
    for (var i = 0u; i < count; i++) {
        var direction = ray(i / 2u, count / 2u);
        if (i & 1u) == 1u {
            direction = -direction;
        }
        let path = walk(origin, direction, wide, place.to_sun.w);
        if path.left > 0.95 {
            // Below the edge of the ground there is the sea.
            if direction.y < 0.0 {
                let back = SEA * max(place.to_sun.y, 0.0);
                light += back;
                from_where += direction * dot(back, eye);
                brightness += dot(back, eye);
                by_sky += dot(SEA, eye);
            }
            continue;
        }
        let at = origin + direction * path.stopped;
        let hit = look(at, direction, path.level);
        // The cell in front of it, not the one that it is in.
        let in_front = at - direction * place.low.w * 1.2 * exp2(path.level * 0.5);
        let there = textureSampleLevel(shone, smooth_sampler, at_in(in_front), 0.0);
        let valid = max(there.b, 0.05);
        let share = (1.0 - path.left) * step(0.3, hit.front);
        let back = hit.color * (hit.lit * there.r / valid * share);
        let much = dot(back, eye);
        light += back;
        from_where += direction * much;
        brightness += much;
        by_sky += dot(hit.color, eye) * min(there.g / valid, 1.0) * share;
    }
    let part = 1.0 / f32(count);
    let turned = from_where / max(brightness, 1e-5);
    textureStore(out_a, to_a, vec4<f32>(sqrt(saturate(light * part)), 1.0));
    textureStore(out_a, to_b, vec4<f32>(0.5 + 0.5 * turned, sqrt(saturate(by_sky * part))));
}
