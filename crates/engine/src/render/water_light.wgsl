// Sunlight on the ground below the waves, calculated anew in every frame. Behind
// `water_model.wgsl` and `water_ripples.wgsl`.
//
// Rays start at an even grid on the surface, are bent where it is not level, and are
// counted where they arrive: many in one place are a bright line. Two squares around the
// camera, a small one with much detail and a large one. `light_map` in `water.wgsl` reads
// the result.
//
// A place in the squares is not the one where a ray hits the ground but the one above it
// where a ray through flat water would have come in, so it is the same in any depth.
//
// The same rays are also thrown back up by the surface, onto hulls and the underside of
// piers. Those are counted by themselves, in the same way: at the place on flat water that
// would have thrown the ray there.

// Texels and rays along each side of a square.
const SIDE: i32 = 1024;
// What one ray adds up to.
const WHOLE: f32 = 1024.0;

// For each texel of the small square and then of the large one: below the water, and then
// the same above it.
@group(1) @binding(10) var<storage, read_write> arrived: array<atomic<u32>>;
@group(1) @binding(11) var smaller: texture_storage_2d<rgba16float, write>;
@group(1) @binding(12) var larger: texture_2d<f32>;

// Metres that a slope of 1 moves light aside that the surface throws back up, as it is
// about a metre above the water.
const THROWS: f32 = 1.5;

// Along x and z, for ripples of a strength of 1.
fn ripple_slope(rest: vec2<f32>, texel: f32) -> vec2<f32> {
    // Those that are drawn. They only slide, each layer in one piece.
    let level = log2(texel * f32(textureDimensions(pattern).x));
    let a = textureSampleLevel(pattern, pattern_sampler, rest / 7.3 + settings.drift[0].xy,
        max(level - log2(7.3), 0.0)).xy * 8.0 - 4.0;
    let b = textureSampleLevel(pattern, pattern_sampler,
        turned(rest, 0.7986, 0.6018) / 2.9 + settings.drift[0].zw, max(level - log2(2.9), 0.0)).xy * 8.0 - 4.0;
    var slope = a * 0.55 + turned(b, 0.7986, -0.6018) * 0.30;
    // Waves that go all ways, each as fast as its length lets it: these make the lines
    // merge and part.
    for (var i = 0; i < 12; i++) {
        let wave = settings.crossing[i];
        slope += wave.xy * (wave.z * cos(dot(wave.xy, rest) + wave.w));
    }
    return slope;
}

@compute @workgroup_size(8, 8)
fn cs_rays(@builtin(global_invocation_id) id: vec3<u32>) {
    let area = water.light_areas[id.z];
    let rest = area.xy + (vec2<f32>(id.xy) + 0.5) * area.z;
    let coast = coast_at(rest);
    // On land, where no wave gets.
    if coast.depth < -1.0 {
        return;
    }
    let open = openness(coast.depth);
    var rough = 0.0;
    if open > 0.0 {
        rough = gusts_at(rest, 0.25).rough;
    }
    let swell = swell_at(rest, coast.depth, area.z, mix(1.0, mix(0.12, 1.6, rough), open),
        groups_at(rest, coast.depth));
    let incoming = incoming_wave(coast, rest);
    // On the beach it is drawn far below the ground where it does not reach it.
    let coming = max(incoming.height, -max(coast.depth, 0.0));
    let height = swell.height + coming;
    let depth = max(lit_depth(coast.depth) + height, 0.0);

    // Long waves are weak lenses. They are made stronger, so that light runs along with them.
    let long = swell.slope + incoming.slope;
    let short = ripple_slope(rest, area.z) * ripples_at(rest, coast.depth, rough, open);
    let slope = long * 2.5 + short;
    var moved = slope * bends(depth);
    // Light that comes in at an angle has a longer way.
    moved += settings.lean.xy * dot(settings.lean.xy, moved);
    // The water goes to and fro below the waves, and takes its ripples along.
    let surge = swell.offset - slowness_of_waves(coast) * (coming * 2.0 * smoothstep(0.0, 0.5, coast.depth));
    count(rest + surge + moved - settings.lean.xy * height, area, id.z);
    // A slope that opens a ray downwards closes the one that goes up. No light comes from
    // sand that has no water on it.
    if coast.depth + height > 0.0 {
        // Long waves as they are: a mirror turns light much further than water bends it, and
        // with more the net would flash over a hull with each wave.
        count(rest + surge - (long + short) * THROWS + water.glints.xy * height, area, id.z + 2u);
    }
}

// Shares a ray among the four texels around where it arrives.
fn count(place: vec2<f32>, area: vec4<f32>, square: u32) {
    let at = (place - area.xy) / area.z - 0.5;
    let low = floor(at);
    let part = at - low;
    let first = vec2<i32>(low);
    for (var i = 0; i < 4; i++) {
        let step = vec2<i32>(i & 1, i >> 1);
        let texel = first + step;
        if any(texel < vec2<i32>(0)) || any(texel >= vec2<i32>(SIDE)) {
            continue;
        }
        let share = mix(1.0 - part, part, vec2<f32>(step));
        atomicAdd(&arrived[(i32(square) * SIDE + texel.y) * SIDE + texel.x],
            u32(share.x * share.y * WHOLE + 0.5));
    }
}

fn arrived_at(texel: vec2<i32>, square: i32) -> f32 {
    let inside = clamp(texel, vec2<i32>(0), vec2<i32>(SIDE - 1));
    return f32(atomicLoad(&arrived[(square * SIDE + inside.y) * SIDE + inside.x]));
}

// Counts become a picture. Blurred by a texel: between rays that are pulled apart there
// would be holes.
@compute @workgroup_size(8, 8)
fn cs_picture(@builtin(global_invocation_id) id: vec3<u32>) {
    let texel = vec2<i32>(id.xy);
    var light = vec4<f32>(0.0);
    for (var i = 0; i < 9; i++) {
        let step = vec2<i32>(i % 3 - 1, i / 3 - 1);
        let share = f32((2 - abs(step.x)) * (2 - abs(step.y))) / (16.0 * WHOLE);
        let at = texel + step;
        light += share * vec4<f32>(arrived_at(at, 0), arrived_at(at, 1), arrived_at(at, 2), arrived_at(at, 3));
    }
    textureStore(smaller, texel, light);
}

// The same picture with half as many texels on each side.
@compute @workgroup_size(8, 8)
fn cs_half(@builtin(global_invocation_id) id: vec3<u32>) {
    let texel = vec2<i32>(id.xy) * 2;
    let sum = textureLoad(larger, texel, 0) + textureLoad(larger, texel + vec2<i32>(1, 0), 0)
        + textureLoad(larger, texel + vec2<i32>(0, 1), 0) + textureLoad(larger, texel + vec2<i32>(1, 1), 0);
    textureStore(smaller, vec2<i32>(id.xy), sum * 0.25);
}
