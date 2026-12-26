// The waves, the same as in `water/waves.rs`: whoever changes one of them changes
// the other, and a test in `water.rs` compares them. Behind `sky.wgsl`; the water
// itself needs it, and everything that gets wet at the shore.

struct WaterModel {
    // Height of the calm surface; 1 if there is water; how high waves run up the
    // beach; height of the waves in front of it.
    place: vec4<f32>,
    // Corner of the map of the shore, 1 / its size.
    shore: vec4<f32>,
    // Part of the time between two waves at the shore that has passed; number of
    // the wave that arrives; 1 if there is a shore.
    clock: vec4<f32>,
    // Direction times 2 pi / length, height, angle at this moment.
    waves: array<vec4<f32>, 8>,
    // Of high and low waves: direction times 2 pi / length, angle at this moment.
    groups: array<vec4<f32>, 4>,
    // Of boats: middle and half of the line through it; then how wide it is beside that.
    hulls: array<vec4<f32>, 8>,
    // Of the squares in which `water_light.wgsl` gathers light, a small and a large one:
    // corner, size of a texel.
    light_areas: array<vec4<f32>, 2>,
    // Their middles, without steps: they fade out around these.
    light_middles: vec4<f32>,
    // Metres towards the sun, along x and z, from a place to where on the water light is
    // thrown up to it, for each metre that it is higher; 1 if light was gathered.
    glints: vec4<f32>,
}

@group(3) @binding(7) var<uniform> water: WaterModel;
// Depth of the water, seconds until a wave from there is at the beach, and by how
// much those grow for each metre along x and z. See `Coast`.
@group(3) @binding(8) var shore_map: texture_2d<f32>;
// Sunlight that the waves have gathered, 1 is as much as a flat surface gives: below the
// water in the small square and in the large one, and above it in both.
@group(3) @binding(9) var light_map: texture_2d<f32>;

const WATER_CHOP: f32 = 0.9;
const SURF_PERIOD: f32 = 6.0;
const SURF_CRESTS: i32 = 1023;
const SURF_SHALLOW: f32 = 2.0;
const SURF_DEEP: f32 = 6.0;
// Part of its time in which a wave runs up the beach.
const SURF_UP: f32 = 0.3;
const HALF_TURN: f32 = 1.5707964;

struct Coast {
    depth: f32,
    arrival: f32,
    // Along x more than 2 in a pool on the beach, where no wave comes.
    slowness: vec2<f32>,
}

fn coast_at(rest: vec2<f32>) -> Coast {
    if water.clock.z == 0.0 {
        return Coast(1000.0, 0.0, vec2<f32>(0.0));
    }
    let uv = (rest - water.shore.xy) * water.shore.zw;
    let texel = textureSampleLevel(shore_map, sky_sampler, uv, 0.0);
    return Coast(texel.x, texel.y, texel.zw);
}

fn water_random(x: i32, y: i32, n: u32) -> f32 {
    var h = (bitcast<u32>(x) * 0x9E3779B1u) ^ (bitcast<u32>(y) * 0x85EBCA77u) ^ (n * 0xC2B2AE3Du);
    h = (h ^ (h >> 15u)) * 0x2C1B3C6Du;
    h = (h ^ (h >> 12u)) * 0x297A2D39u;
    h ^= h >> 15u;
    return f32(h >> 8u) / 16777216.0;
}

fn water_noise(at: vec2<f32>, n: u32) -> f32 {
    let whole = floor(at);
    let part = at - whole;
    let s = part * part * (3.0 - 2.0 * part);
    let i = vec2<i32>(whole);
    return mix(
        mix(water_random(i.x, i.y, n), water_random(i.x + 1, i.y, n), s.x),
        mix(water_random(i.x, i.y + 1, n), water_random(i.x + 1, i.y + 1, n), s.x),
        s.y,
    );
}

struct Swell {
    offset: vec2<f32>,
    height: f32,
    slope: vec2<f32>,
    // Along x, z and both.
    squeeze: vec3<f32>,
    // Of the slopes of waves that are too small to be seen here: the mean of
    // their squares.
    lost: f32,
}

// How high the four groups of higher and lower waves are, `GROUPING` in `waves.rs`;
// 0 in shallow water. The last number says how deep it is, 0 to 1.
struct Groups {
    high: vec4<f32>,
    deep: f32,
}

fn groups_at(rest: vec2<f32>, depth: f32) -> Groups {
    let deep = smoothstep(2.5, 5.5, depth);
    let angles = vec4<f32>(
        dot(water.groups[0].xy, rest) + water.groups[0].z,
        dot(water.groups[1].xy, rest) + water.groups[1].z,
        dot(water.groups[2].xy, rest) + water.groups[2].z,
        dot(water.groups[3].xy, rest) + water.groups[3].z,
    );
    return Groups(sin(angles) * deep, deep);
}

// The waves of open water. `footprint`: metres between two places that are asked
// for; waves that are too short for it are left out. `chop`: how steep waves of 16
// metres and less look, 1 as they are. Only for light: they are centimetres high, and
// nothing that floats would notice. That a group itself has a slope is left out of
// the light, but not in `waves.rs`: nobody sees it.
fn swell_at(rest: vec2<f32>, depth: f32, footprint: f32, chop: f32, groups: Groups) -> Swell {
    var swell = Swell(vec2<f32>(0.0), 0.0, vec2<f32>(0.0), vec3<f32>(0.0), 0.0);
    // Turned by one for each wave: looking them up by number is slow on graphics cards.
    var high = groups.high;
    for (var i = 0; i < 8; i++) {
        let wave = water.waves[i];
        let k = length(wave.xy);
        let full = wave.z * smoothstep(0.05, 1.0, k * depth);
        let seen = 1.0 - smoothstep(0.125, 0.33, footprint * k * 0.15915494);
        let steep = full * k;
        let looks = select(1.0, chop, i >= 3);
        let group = 1.0 - 0.07 * groups.deep + 0.465 * high.x + 0.3255 * select(high.y, high.z, i >= 4);
        high = high.yzwx;
        swell.lost += 0.5 * steep * steep * group * group * looks * looks * (1.0 - seen * seen);
        let amplitude = full * seen;
        if amplitude <= 0.0 {
            continue;
        }
        let angle = dot(wave.xy, rest) + wave.w;
        let s = sin(angle);
        let c = cos(angle);
        let along = wave.xy / k;
        swell.height += amplitude * group * s;
        swell.slope += wave.xy * (amplitude * group * c * looks);
        // High waves are not more pointed: in a storm they would fold over.
        let pointed = WATER_CHOP * amplitude * min(group, 1.0);
        swell.offset += along * (pointed * c);
        swell.squeeze += vec3<f32>(along * along, along.x * along.y) * (pointed * k * s);
    }
    return swell;
}

// What a wave is like around one place, `Stretch` in `waves.rs`: high and low
// stretches of ten metres and more, and waves that are higher or lower as a whole.
struct Stretch {
    size: f32,
    late: f32,
}

fn stretch_at(rest: vec2<f32>, crest: u32) -> Stretch {
    let high = smoothstep(0.12, 0.88, water_noise(rest / 17.0, crest));
    let turn = 1.0 + 0.18 * sin(f32(crest) * 0.92038816);
    return Stretch((0.25 + 0.95 * high) * turn, 1.45 - 0.45 * high);
}

// How far it runs up the beach, 0 to 1, in tongues of a few metres.
fn runs_up(size: f32, rest: vec2<f32>, crest: u32) -> f32 {
    let far = size * (0.6 + 0.95 * water_noise(rest / 4.3, crest + 1024u));
    let squared = far * far;
    return 0.9 * far / sqrt(sqrt(1.0 + squared * squared));
}

fn stillness(coast: Coast) -> f32 {
    return saturate((coast.slowness.x - 2.0) * 0.25);
}

// `Coast::slowness_of_waves` in `shore.rs`.
fn slowness_of_waves(coast: Coast) -> vec2<f32> {
    return coast.slowness * (1.0 - smoothstep(1.0, 1.6, coast.slowness.x));
}

// 1 where a wave of this size has broken. It is as high as the water lets it be.
fn breaking_at(size: f32, depth: f32) -> f32 {
    let tall = water.place.w * size * pow(3.0 / max(depth, 0.3), 0.25);
    return (1.0 - smoothstep(0.7, 1.3, 0.55 * max(depth, 0.0) / max(tall, 1e-4)))
        * min(water.place.w * 8.0, 1.0);
}

// How far the water runs up at this part of a wave's time: 0 to 1.
fn run_up_at(part: f32) -> f32 {
    if part < SURF_UP {
        return sin(HALF_TURN * part / SURF_UP);
    }
    let c = cos(HALF_TURN * (part - SURF_UP) / (1.0 - SURF_UP));
    return c * c;
}

struct Incoming {
    height: f32,
    slope: vec2<f32>,
    // Of the time of this wave that has passed here.
    part: f32,
    // Where in that its crest is.
    rise: f32,
    size: f32,
    // 1 where it has broken.
    breaking: f32,
    // Its number.
    crest: u32,
}

// The wave that is on its way to the beach. BREAKERS: shapes that curl over would
// go here, drawn as meshes of their own along the line where `part` is `rise` and
// `breaking` is about 0.3; `Sea::surf` tells the main thread the same. This wave
// then has to be lower there. See `WATER.md`.
fn incoming_wave(coast: Coast, rest: vec2<f32>) -> Incoming {
    if water.clock.z == 0.0 || coast.depth >= SURF_DEEP {
        return Incoming(0.0, vec2<f32>(0.0), 0.0, 1.0, 0.0, 0.0, 0u);
    }
    let phase = water.clock.x + coast.arrival / SURF_PERIOD;
    let whole = floor(phase);
    let crest = u32((i32(water.clock.y) + i32(whole)) & SURF_CRESTS);
    let stretch = stretch_at(rest, crest);
    let time = max(phase - whole, 1e-6);
    let part = pow(time, stretch.late);
    let hurry = stretch.late * part / time;
    let size = stretch.size;
    let moves = 1.0 - stillness(coast);

    let depth = max(coast.depth, 0.0);
    let tall = water.place.w * size * pow(3.0 / max(depth, 0.3), 0.25);
    let limit = 0.55 * depth;
    let left = limit / max(tall, 1e-4);
    let squared = left * left;
    let amplitude = limit / sqrt(sqrt(1.0 + squared * squared));
    let weight = 1.0 - smoothstep(SURF_SHALLOW, SURF_DEEP, coast.depth);

    let rise = 0.10 + 0.28 * smoothstep(0.3, 3.0, coast.depth);
    var shape: f32;
    var change: f32;
    if part < rise {
        let x = part / rise;
        shape = x * x * (3.0 - 2.0 * x);
        change = 6.0 * x * (1.0 - x) / rise;
    } else {
        let x = 1.0 - (part - rise) / (1.0 - rise);
        let y = x * x;
        shape = y * y * (3.0 - 2.0 * y);
        change = -12.0 * x * y * (1.0 - y) / (1.0 - rise);
    }
    var up_change: f32;
    if part < SURF_UP {
        up_change = cos(HALF_TURN * part / SURF_UP) * HALF_TURN / SURF_UP;
    } else {
        up_change = -sin(2.0 * HALF_TURN * (part - SURF_UP) / (1.0 - SURF_UP))
            * HALF_TURN / (1.0 - SURF_UP);
    }
    let near = (1.0 - smoothstep(0.0, 3.0 * water.place.z + 1e-3, coast.depth)) * water.place.z * moves;
    let high = weight * amplitude * moves;
    var runs = 0.0;
    if near > 0.0 {
        runs = 1.25 * runs_up(size, rest, crest);
    }
    var height = high * shape + near * (runs * run_up_at(part) - 0.25);
    // Where it does not reach the ground it sinks: the ground behind a dune can be
    // lower than the dune.
    if coast.depth < 0.0 {
        height += min(height + coast.depth + 0.15, 0.0) * 20.0 * moves;
    }
    return Incoming(
        height,
        slowness_of_waves(coast) * (moves * (high * change + near * runs * up_change) * hurry / SURF_PERIOD),
        part,
        rise,
        size,
        breaking_at(size, coast.depth) * moves,
        crest,
    );
}

// How wet a place is: 1 while water is over it, and then for some seconds less and
// less. The second number is 1 only right after that, while there is still a film of
// water on it, and 0 again below the water, which has a surface of its own.
fn wetness_at(world: vec3<f32>) -> vec2<f32> {
    let coast = coast_at(world.xz);
    // What stands in deeper water has a tide line in its own colours.
    let beach = 1.0 - smoothstep(0.3, 0.8, coast.depth);
    // Behind a dune the ground is dry, however low it is.
    let ground = max(world.y - water.place.x, -coast.depth - 0.04);
    // Water creeps further into the sand here than there: no sharp line.
    let creeps = water_noise(world.xz * 1.3, 21u) * 0.6 + water_noise(world.xz * 5.1, 22u) * 0.4;
    let above = ground + (creeps - 0.35) * 0.09 * water.place.z;
    let phase = water.clock.x + coast.arrival / SURF_PERIOD;
    let whole = floor(phase);
    let time = phase - whole;
    // The sand around a pool is always damp.
    var wet = stillness(coast) * (1.0 - smoothstep(0.0, 0.06, world.y - water.place.x + creeps * 0.03));
    var fresh = 0.0;
    // Of the water that is here now.
    var over = 0.0;
    // This wave and those before it, for 24 seconds.
    for (var i = 0; i < 5; i++) {
        let crest = u32((i32(water.clock.y) + i32(whole) - i) & SURF_CRESTS);
        let stretch = stretch_at(world.xz, crest);
        let size = 1.25 * runs_up(stretch.size, world.xz, crest);
        var part = time + f32(i);
        if i == 0 {
            part = pow(max(time, 1e-6), stretch.late);
        }
        var highest = 1.0;
        var left_at = 1.0;
        // As a part of how far this one gets.
        let place = (above / water.place.z + 0.25) / size;
        if i == 0 && part < SURF_UP {
            highest = run_up_at(part);
        } else {
            let angle = acos(sqrt(saturate(place)));
            left_at = SURF_UP + (1.0 - SURF_UP) * angle / HALF_TURN;
        }
        // Far up there was only little water, and it was there only shortly.
        let reached = 1.0 - smoothstep(highest - 0.30, highest + 0.03, place);
        let age = max(part - left_at, 0.0);
        wet = max(wet, reached * saturate(1.0 - age * 0.25));
        // The film is gone after 3 seconds.
        fresh = max(fresh, reached * reached * (1.0 - smoothstep(0.0, 0.5, age)));
        if i == 0 {
            over = water.place.z * (size * run_up_at(part) - 0.25) - ground;
        }
    }
    fresh *= 1.0 - smoothstep(0.0, 0.03, over);
    return vec2<f32>(wet * (2.0 - wet), fresh) * beach;
}

// Posts, rocks and hulls in deeper water: a dark band as high as the waves get. 0 to 1.
fn tide_line_at(world: vec3<f32>) -> f32 {
    let above = world.y - water.place.x;
    // Always a little, and more in a rough sea.
    let high = 0.10 + 0.30 * water.place.w;
    if above > high * 1.25 || above < -1.0 {
        return 0.0;
    }
    let depth = coast_at(world.xz).depth;
    if depth < 0.3 {
        return 0.0;
    }
    // The inside of a boat stays dry.
    for (var i = 0; i < 8; i += 2) {
        let hull = water.hulls[i];
        let away = world.xz - hull.xy;
        let along = clamp(dot(away, hull.zw) / max(dot(hull.zw, hull.zw), 1e-4), -1.0, 1.0);
        if length(away - hull.zw * along) < water.hulls[i + 1].x - 0.09 {
            return 0.0;
        }
    }
    let ragged = water_noise(vec2<f32>(world.x + world.z, world.y * 0.4) * 9.0, 23u);
    // The ground of the sea is seen through water, and has no such line.
    return (1.0 - smoothstep(high * 0.75, high, above + (ragged - 0.5) * high * 0.4))
        * smoothstep(0.3, 0.8, depth) * smoothstep(-1.0, -0.5, above);
}

// Sand that a wave has left is darker, and shines as long as there is water on it.
// `color`: the light that comes from the dry surface.
fn with_wetness(color: vec3<f32>, world: vec3<f32>, smooth_normal: vec3<f32>) -> vec3<f32> {
    if water.clock.z == 0.0 || water.place.z <= 0.0 {
        return color;
    }
    let above = world.y - water.place.x;
    if above > max(water.place.z + 0.05, 0.13 + 0.38 * water.place.w) {
        return color;
    }
    var wet = vec2<f32>(0.0);
    if above <= water.place.z + 0.05 {
        wet = wetness_at(world);
    }
    wet.x = max(wet.x, tide_line_at(world));
    if wet.x <= 0.0 {
        return color;
    }
    let grey = sky_brightness(color);
    let dark = (color + (color - grey) * 0.15) * 0.55;
    var seen = mix(color, dark, wet.x);
    if has_sky() && wet.y > 0.0 {
        let normal = normalize(smooth_normal);
        let view = normalize(world - globals.camera_position.xyz);
        let grazing = 1.0 - saturate(-dot(view, normal));
        let square = grazing * grazing;
        // Sand is rough also with water between its grains.
        let mirror = 0.02 + 0.45 * square * square * grazing;
        let above_ground = reflect(view, normal);
        let there = textureSampleLevel(sky_cube, sky_sampler, above_ground, 1.0).rgb * scene_light();
        seen = mix(seen, there, mirror * wet.y * saturate(normal.y));
    }
    return seen;
}
