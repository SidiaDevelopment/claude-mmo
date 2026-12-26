// Smoke with a body: for every pixel the line of sight is walked through the
// cloud, and at each step it is asked how much smoke is there, how much sun
// reaches it and whether it burns. Blended over the finished scene in the pass
// of the particles, before them. Compiled after `tone.wgsl`, `common.wgsl` and
// `sky.wgsl`.

// One cloud; see `PlumeData`.
struct Plume {
    to_local: mat4x4<f32>,
    to_world: mat4x4<f32>,
    // The lowest corner of its box; 0 for a ball, 1 for a mushroom.
    low: vec4<f32>,
    // The highest corner; 1 / size of the lumps.
    high: vec4<f32>,
    // Height, radius and thickness of the cap (a ball: its radius first); stem.
    cap: vec4<f32>,
    // Foot, rough, roll as an angle, rise.
    moves: vec4<f32>,
    // The density is in the alpha.
    color: vec4<f32>,
    // The heat is in the alpha.
    fire: vec4<f32>,
    // Height and radius of the ring around the stem, how much has fizzled out,
    // half the thickness of the foot.
    collar: vec4<f32>,
}

struct PlumeSettings {
    // Of the camera, in metres; how many clouds there are.
    near: f32,
    far: f32,
    count: f32,
    unused: f32,
    // Of the frame, in pixels.
    size: vec2<f32>,
    unused_too: vec2<f32>,
    plumes: array<Plume, 8>,
}

@group(1) @binding(0) var<uniform> plume_settings: PlumeSettings;
@group(1) @binding(1) var plume_depth: texture_depth_multisampled_2d;
// Large lumps and small ones; both repeat. See `cloud_noise.wgsl`.
@group(1) @binding(2) var plume_shapes: texture_3d<f32>;
@group(1) @binding(3) var plume_details: texture_3d<f32>;
@group(1) @binding(4) var plume_sampler: sampler;

// Steps along the line of sight, and towards the sun from each of them.
const PLUME_STEPS: i32 = 72;
const SUN_STEPS: i32 = 4;
// The angle over which one pattern of lumps is turned before the next takes over.
const ROLL_PART: f32 = 1.3;
// With the light of lanterns, fires and spells. Off: nothing of them is read.
override LAMPS: bool = false;
// So many of the lights near a place light the smoke there.
const MOST_LAMPS: u32 = 8u;

// What the local lights give smoke at a place: it has no side that faces them,
// so less than a surface would get. `inside`: how deep in the cloud, 0 to 1;
// little gets there.
fn lamps_in_smoke(world: vec3<f32>, inside: f32) -> vec3<f32> {
    let near = lights_near(world);
    var sum = vec3<f32>(0.0);
    for (var i = 0u; i < min(near.y, MOST_LAMPS); i++) {
        sum += ray_to(local_cells[near.x + i], world).color;
    }
    sum *= beside_daylight() * 0.3 * mix(1.0, 0.12, inside);
    // A light that stands in the cloud is far too bright for what is next to
    // it: the more there is, the less of it counts.
    return sum / (1.0 + 1.5 * max(sum.r, max(sum.g, sum.b)));
}

struct PlumeOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) @interpolate(flat) plume: u32,
}

// One triangle over the whole picture for each cloud.
@vertex
fn vs_plume(
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) plume: u32,
) -> PlumeOutput {
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    return PlumeOutput(vec4<f32>(x, y, 0.0, 1.0), plume);
}

// The smaller of two distances, without a crease where they meet.
fn joined(a: f32, b: f32, soft: f32) -> f32 {
    let h = saturate(0.5 + 0.5 * (b - a) / max(soft, 1e-4));
    return mix(b, a, h) - soft * h * (1.0 - h);
}

// A place around a ring that lies flat at the height `high` with the radius
// `ring`, turned back around the ring by `angle`: where the smoke that is here
// now came from, if it rises inside the ring and sinks outside it.
fn rolled(p: vec3<f32>, high: f32, ring: f32, angle: f32) -> vec3<f32> {
    let far = length(p.xz);
    var out = vec2<f32>(1.0, 0.0);
    if far > 1e-4 {
        out = p.xz / far;
    }
    let q = vec2<f32>(far - ring, p.y - high);
    let c = cos(angle);
    let s = sin(angle);
    let before = vec2<f32>(q.x * c - q.y * s, q.x * s + q.y * c);
    let along = out * (ring + before.x);
    // Measured from the ring, so that the lumps rise with it.
    return vec3<f32>(along.x, before.y, along.y);
}

// How lumpy it is here, 0 to 1: round lumps of the given size with smaller
// ones on them, and slow change over several of them. `fine` adds the smallest.
fn plume_lumps(at: vec3<f32>, scale: f32, fine: bool) -> f32 {
    let round = textureSampleLevel(plume_details, plume_sampler, at * scale * 0.25, 0.0).r;
    let slow = textureSampleLevel(plume_shapes, plume_sampler, at * scale * 0.11, 0.0).r;
    let large = round * 0.78 + slow * 0.22;
    if !fine {
        return large;
    }
    let small = textureSampleLevel(plume_details, plume_sampler, at * scale * 0.9 + 0.37, 0.0).r;
    return large * 0.82 + small * 0.18;
}

struct Smoke {
    // 0 to 1.
    amount: f32,
    // How deep inside the outline this is, from 0 at the edge to 1.
    inside: f32,
    // How lumpy, 0 to 1.
    lumps: f32,
    // How much of the heat of the cloud this part has.
    burns: f32,
    // How much of it is pale mist instead of smoke.
    pale: f32,
}

// The lumps of smoke that rolls around a ring; see `rolled`. Turned far, the
// lumps would be pulled into stripes around the axis. So they are only ever
// turned a little: two patterns take turns, each fading in as it begins to
// turn and out before it has gone far, the other half a turn behind.
fn rolling_lumps(p: vec3<f32>, high: f32, ring: f32, angle: f32, scale: f32, fine: bool) -> f32 {
    let turn = angle / ROLL_PART;
    var sum = 0.0;
    var both = 0.0;
    for (var i = 0; i < 2; i++) {
        let at = turn + 0.5 * f32(i);
        let part = fract(at);
        let weight = 1.0 - abs(2.0 * part - 1.0);
        if weight > 0.01 {
            // Another pattern every time.
            let other = vec3<f32>(floor(at) * 7.31 + 3.7 * f32(i), f32(i) * 11.3, floor(at) * 2.9) / scale;
            let origin = rolled(p, high, ring, (part - 0.5) * ROLL_PART) + other;
            sum += (plume_lumps(origin, scale, fine) - 0.5) * weight;
            both += weight * weight;
        }
    }
    // Two mixed are flatter than one: as lumpy as one again.
    return saturate(0.5 + sum / sqrt(max(both, 1e-4)));
}

// One part of a cloud: `away` is the distance to its outline (negative
// inside), `lumps` how lumpy it is there, `thick` its half thickness.
fn smoke_of(plume: Plume, away: f32, lumps: f32, thick: f32, burns: f32) -> Smoke {
    var smoke: Smoke;
    let rough = min(plume.moves.y, thick * 0.9);
    smoke.lumps = lumps;
    // What fizzles out is eaten from the gaps between the lumps inwards, until
    // the lumps themselves are gone, and its edge gets softer.
    let gone = plume.collar.z;
    let eaten = rough * (1.0 - lumps) + thick * max(gone * 1.35 - lumps * 0.65, 0.0) / 0.6;
    let soft = (rough * 0.14 + thick * 0.02) * (1.0 + 3.0 * gone) + 1e-3;
    smoke.amount = saturate((-away - eaten) / soft);
    smoke.inside = saturate(-away / max(thick, 1e-3));
    smoke.burns = burns;
    return smoke;
}

// The thicker of two.
fn more(a: Smoke, b: Smoke) -> Smoke {
    if a.amount >= b.amount {
        return a;
    }
    return b;
}

// What there is at a place in the space of the cloud.
fn smoke_at(plume: Plume, p: vec3<f32>, fine: bool) -> Smoke {
    let angle = plume.moves.z;
    if plume.low.w < 0.5 {
        let radius = plume.cap.x;
        let away = length(p) - radius;
        if away > 0.0 {
            return Smoke();
        }
        let lumps = rolling_lumps(p, 0.0, radius * 0.5, angle, plume.high.w, fine);
        return smoke_of(plume, away, lumps, radius, 1.0);
    }
    let high = plume.cap.x;
    let radius = plume.cap.y;
    let thick = plume.cap.z;
    let stem = plume.cap.w;
    let foot = plume.moves.x;
    let far = length(p.xz);

    // The cap: a disc with a round edge, and a bulge on top of its middle.
    let edge = vec2<f32>(max(far - (radius - thick), 0.0), p.y - high);
    let disc = length(edge) - thick;
    let bulge_size = vec3<f32>(radius * 0.72, thick * 1.45, radius * 0.72);
    let in_bulge = (p - vec3<f32>(0.0, high + thick * 0.05, 0.0)) / bulge_size;
    let bulge = (length(in_bulge) - 1.0) * min(bulge_size.x, bulge_size.y);
    let cap_away = joined(disc, bulge, thick * 0.6);
    let ring = (radius - thick) * 0.8;
    var smoke = Smoke();
    if cap_away < 0.0 {
        let lumps = rolling_lumps(p, high, ring, angle, plume.high.w, fine);
        smoke = smoke_of(plume, cap_away, lumps, thick, 1.0);
    }

    // The stem: wider where it enters the cap and where it stands.
    if stem > 0.0 {
        let up = saturate(p.y / max(high, 1e-3));
        let wide = stem * (1.0 + 0.8 * smoothstep(0.55, 1.0, up) + 0.9 * (1.0 - smoothstep(0.0, 0.25, up)));
        let stem_away = max(far - wide, p.y - high);
        if stem_away < 0.0 {
            let risen = p - vec3<f32>(0.0, plume.moves.w, 0.0);
            let lumps = plume_lumps(risen, plume.high.w, fine);
            // It is thin: lumps that ate as deep as in the cap would cut it through.
            smoke = more(smoke, smoke_of(plume, stem_away, 0.35 + 0.65 * lumps, wide, 0.8));
        }
    }
    // The foot: a ring of dust on the ground that rolls outwards.
    if foot > 0.0 {
        let round = plume.collar.w;
        let middle = foot - round;
        let foot_away = length(vec2<f32>(far - middle, p.y - round * 0.55)) - round;
        if foot_away < 0.0 {
            let lumps = rolling_lumps(p, round * 0.55, middle, angle * 0.6, plume.high.w, fine);
            smoke = more(smoke, smoke_of(plume, foot_away, lumps, round, 0.1));
        }
    }
    // A ring of pale mist around the stem, flatter than it is wide.
    let collar = plume.collar.y;
    if collar > 0.0 {
        let round = collar * 0.24;
        let collar_away = length(vec2<f32>(far - collar, (p.y - plume.collar.x) * 1.35)) - round;
        if collar_away < 0.0 {
            let lumps = rolling_lumps(p + vec3<f32>(31.0, 0.0, 9.0), plume.collar.x, collar, angle * 0.5, plume.high.w, fine);
            // Softer than smoke: its lumps eat only half as deep.
            var mist = smoke_of(plume, collar_away, 0.5 + 0.5 * lumps, round, 0.0);
            mist.amount *= 0.7;
            mist.pale = 0.85;
            smoke = more(smoke, mist);
        }
    }
    return smoke;
}

// Where a line enters and leaves a box, as parts of its direction.
fn through_box(origin: vec3<f32>, along: vec3<f32>, low: vec3<f32>, high: vec3<f32>) -> vec2<f32> {
    let step = 1.0 / select(along, vec3<f32>(1e-6), abs(along) < vec3<f32>(1e-6));
    let a = (low - origin) * step;
    let b = (high - origin) * step;
    let near = min(a, b);
    let away = max(a, b);
    return vec2<f32>(max(max(near.x, near.y), near.z), min(min(away.x, away.y), away.z));
}

// The same for every frame, different for neighbouring pixels (Jimenez 2014).
fn scattered(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
}

@fragment
fn fs_plume(in: PlumeOutput) -> @location(0) vec4<f32> {
    let plume = plume_settings.plumes[in.plume];
    let part = in.clip_position.xy / plume_settings.size;
    // To a place one metre ahead: its length is how far that place is.
    let sight = globals.view_forward.xyz
        + globals.view_right.xyz * (part.x * 2.0 - 1.0)
        + globals.view_up.xyz * (1.0 - part.y * 2.0);
    let eye = (plume.to_local * vec4<f32>(globals.camera_position.xyz, 1.0)).xyz;
    let along = (plume.to_local * vec4<f32>(sight, 0.0)).xyz;

    let d = textureLoad(plume_depth, vec2<i32>(in.clip_position.xy), 0);
    let behind = plume_settings.near * plume_settings.far
        / (plume_settings.far - d * (plume_settings.far - plume_settings.near));
    var reach = through_box(eye, along, plume.low.xyz, plume.high.xyz);
    reach = vec2<f32>(max(reach.x, plume_settings.near), min(reach.y, behind));
    if reach.y <= reach.x {
        discard;
    }

    let size = plume.high.xyz - plume.low.xyz;
    let across = max(size.x, max(size.y, size.z));
    let step = (reach.y - reach.x) / f32(PLUME_STEPS);
    let step_long = step * length(along);
    let thickness = plume.color.a;
    let to_sun = normalize((plume.to_local * vec4<f32>(-globals.light_direction.xyz, 0.0)).xyz);
    let sun = globals.light_color.rgb;
    let from_above = ambient_from(vec3<f32>(0.0, 1.0, 0.0));
    let from_below = ambient_from(vec3<f32>(0.0, -1.0, 0.0));
    let heat = plume.fire.a;

    var light = vec3<f32>(0.0);
    var left = 1.0;
    var first = -1.0;
    var at = reach.x + step * scattered(in.clip_position.xy);
    for (var i = 0; i < PLUME_STEPS; i++) {
        let p = eye + along * at;
        let smoke = smoke_at(plume, p, true);
        if smoke.amount > 0.003 {
            if first < 0.0 {
                first = at;
            }
            // How much smoke is between here and the sun.
            var shade = 0.0;
            var far = across * 0.03;
            for (var j = 0; j < SUN_STEPS; j++) {
                shade += smoke_at(plume, p + to_sun * far, false).amount * far;
                far *= 2.0;
            }
            let sunlit = exp(-shade * thickness * 0.55);
            // Deep inside, little of the sky is seen.
            let open = 0.3 + 0.7 * (1.0 - smoke.inside) * (1.0 - smoke.inside);
            let sky_part = mix(from_below, from_above, 0.35 + 0.65 * sunlit) * open;
            let body = mix(plume.color.rgb, vec3<f32>(0.82, 0.83, 0.86), smoke.pale);
            var here = body * (sun * sunlit * 0.85 + sky_part);
            if LAMPS {
                if has_local_lights() {
                    let place = (plume.to_world * vec4<f32>(p, 1.0)).xyz;
                    here += body * lamps_in_smoke(place, smoke.inside);
                }
            }

            // It burns from the depth that the heat leaves cold, and shows in
            // the gaps between the lumps: on them lies a cold crust. Only when
            // it is at its hottest, all of it glows.
            let heat_here = heat * smoke.burns;
            let hot = saturate((smoke.inside - (1.0 - heat_here) * 0.8) / 0.2) * heat_here;
            let gaps = pow(1.0 - smoke.lumps, 2.2) * 3.2;
            let all = saturate((heat_here - 0.85) / 0.15) * 0.6;
            // How hot: dark red where it is going out, the colour of the fire
            // in between, nearly white where it is hottest.
            let warm = saturate(hot * (gaps + all));
            let ember = plume.fire.rgb * vec3<f32>(0.75, 0.16, 0.03);
            let blaze = plume.fire.rgb * vec3<f32>(1.5, 1.9, 2.6) + vec3<f32>(2.0);
            var flame = mix(ember, plume.fire.rgb, smoothstep(0.1, 0.5, warm));
            flame = mix(flame, blaze, smoothstep(0.62, 1.0, warm));
            here += flame * warm * 1.6;
            // The fire lights the smoke that lies on it from within.
            let lit_within = smoke.inside * heat_here * (0.4 + 0.6 * (1.0 - smoke.lumps));
            here += body * plume.fire.rgb * lit_within * 0.05;

            let hidden = 1.0 - exp(-smoke.amount * thickness * step_long);
            light += here * hidden * left;
            left *= 1.0 - hidden;
            if left < 0.015 {
                left = 0.0;
                break;
            }
        }
        at += step;
    }
    let alpha = 1.0 - left;
    if alpha <= 0.003 {
        discard;
    }
    // The air between the camera and the cloud.
    let world = (plume.to_world * vec4<f32>(eye + along * max(first, reach.x), 1.0)).xyz;
    var color = light / alpha;
    if has_sky() {
        color = with_sky_fog(color, world);
    } else {
        color = with_fog(color, length(world - globals.camera_position.xyz));
    }
    return vec4<f32>(color * alpha, alpha);
}
