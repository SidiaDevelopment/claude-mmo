//! Four-legged animals. They share the kind of skeleton and most motions.

use engine::{Mat4, MeshData, Vec3};

use crate::rig::Bind::{One, Two};
use crate::rig::{between, ring, wave, Figure, Pose, Ring};
use crate::shape::{at, cuboid, glow, loft, section, Plane};

const BLACK: u32 = 0x1c1c20;
const SIDES: [(usize, f32); 2] = [(0, 1.0), (1, -1.0)];

/// Joint numbers; `[left, right]`.
#[derive(Clone, Copy)]
struct Joints {
    hips: usize,
    chest: usize,
    neck: usize,
    head: usize,
    jaw: usize,
    tail: usize,
    tail_tip: usize,
    /// `[front, back][side]`
    upper: [[usize; 2]; 2],
    lower: [[usize; 2]; 2],
    paw: [[usize; 2]; 2],
}

/// Where the joints are: (height, z), legs also with x.
struct Build {
    hips: (f32, f32),
    chest: (f32, f32),
    neck: (f32, f32),
    head: (f32, f32),
    jaw: (f32, f32),
    tail: (f32, f32),
    tail_tip: (f32, f32),
    /// Half the distance between left and right legs.
    legs_x: f32,
    /// `[front, back]`
    upper: [(f32, f32); 2],
    lower: [(f32, f32); 2],
    paw: [(f32, f32); 2],
}

fn skeleton(f: &mut Figure, b: &Build) -> Joints {
    let mut joint = |name: &str, parent, (y, z): (f32, f32)| f.joint(name, parent, [0.0, y, z]);
    let hips = joint("hips", None, b.hips);
    let chest = joint("chest", Some(hips), b.chest);
    let neck = joint("neck", Some(chest), b.neck);
    let head = joint("head", Some(neck), b.head);
    let jaw = joint("jaw", Some(head), b.jaw);
    let tail = joint("tail", Some(hips), b.tail);
    let tail_tip = joint("tail_tip", Some(tail), b.tail_tip);
    let mut j = Joints {
        hips,
        chest,
        neck,
        head,
        jaw,
        tail,
        tail_tip,
        upper: [[0; 2]; 2],
        lower: [[0; 2]; 2],
        paw: [[0; 2]; 2],
    };
    for (end, (name, body)) in [("front", chest), ("back", hips)].into_iter().enumerate() {
        for (s, side) in SIDES {
            let letter = ["l", "r"][s];
            let x = b.legs_x * side;
            let mut leg = |part: &str, parent, (y, z): (f32, f32)| {
                f.joint(format!("{name}_{part}_{letter}"), Some(parent), [x, y, z])
            };
            j.upper[end][s] = leg("upper", body, b.upper[end]);
            j.lower[end][s] = leg("lower", j.upper[end][s], b.lower[end]);
            j.paw[end][s] = leg("paw", j.lower[end][s], b.paw[end]);
        }
    }
    j
}

struct Leg {
    /// Half sizes (x, z) at the shoulder, above the knee and above the paw.
    top: (f32, f32),
    knee: (f32, f32),
    ankle: (f32, f32),
    color: u32,
    lower_color: u32,
    paw_color: u32,
    paw: Vec3,
}

fn leg(f: &mut Figure, b: &Build, j: &Joints, end: usize, leg: &Leg) {
    let body = [j.chest, j.hips][end];
    for (s, side) in SIDES {
        let x = b.legs_x * side;
        let (upper, lower, paw) = (j.upper[end][s], j.lower[end][s], j.paw[end][s]);
        let (top, knee, ankle) = (b.upper[end], b.lower[end], b.paw[end]);
        let mix =
            |a: (f32, f32), b: (f32, f32), t: f32| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        let step = |from: (f32, f32), to: (f32, f32), t| {
            let (y, z) = mix(from, to, t);
            [x, y, z]
        };
        let small = (leg.top.0 * 0.6, leg.top.1 * 0.7);
        let rings: [Ring; 8] = [
            ring(
                [x * 0.85, top.0 + 0.09, top.1],
                small,
                Two(body, upper, 0.4),
                leg.color,
            ),
            ring(
                step(top, knee, 0.0),
                leg.top,
                Two(body, upper, 0.75),
                leg.color,
            ),
            ring(
                step(top, knee, 0.45),
                mix(leg.top, leg.knee, 0.6),
                One(upper),
                leg.color,
            ),
            ring(
                step(top, knee, 0.85),
                leg.knee,
                Two(upper, lower, 0.2),
                leg.color,
            ),
            ring(
                step(top, knee, 1.0),
                leg.knee,
                Two(upper, lower, 0.5),
                leg.lower_color,
            ),
            ring(
                step(knee, ankle, 0.2),
                leg.knee,
                Two(upper, lower, 0.85),
                leg.lower_color,
            ),
            ring(
                step(knee, ankle, 0.75),
                leg.ankle,
                One(lower),
                leg.lower_color,
            ),
            ring(
                step(knee, ankle, 1.0),
                leg.ankle,
                Two(lower, paw, 0.6),
                leg.lower_color,
            ),
        ];
        f.limb(Plane::Level, &rings);
        let (z, p) = (ankle.1, leg.paw);
        let foot = [
            ring(
                [x, p.y * 0.5, z - p.z * 0.35],
                (p.x * 0.8, p.y * 0.5),
                One(paw),
                leg.paw_color,
            ),
            ring(
                [x, p.y * 0.5, z + p.z * 0.35],
                (p.x, p.y * 0.5),
                One(paw),
                leg.paw_color,
            ),
            ring(
                [x, p.y * 0.3, z + p.z * 0.65],
                (p.x * 0.7, p.y * 0.3),
                One(paw),
                leg.paw_color,
            ),
        ];
        f.limb(Plane::Upright, &foot);
    }
}

/// A grey wolf, about 0.95 m to the ear tips and 1.6 m long.
pub fn wolf() -> Figure {
    const FUR: u32 = 0x7b7f88;
    const DARK_FUR: u32 = 0x4b4e57;
    const LIGHT_FUR: u32 = 0xc4c2ba;
    let build = Build {
        hips: (0.58, -0.34),
        chest: (0.58, 0.02),
        neck: (0.64, 0.28),
        head: (0.78, 0.46),
        jaw: (0.72, 0.52),
        tail: (0.62, -0.50),
        tail_tip: (0.46, -0.66),
        legs_x: 0.105,
        upper: [(0.50, 0.22), (0.52, -0.36)],
        lower: [(0.27, 0.20), (0.27, -0.42)],
        paw: [(0.055, 0.22), (0.055, -0.40)],
    };
    let mut f = Figure::default();
    let j = skeleton(&mut f, &build);
    let trunk = |y: f32, z: f32, half: (f32, f32), bind| ring([0.0, y, z], half, bind, FUR);
    f.limb(
        Plane::Upright,
        &[
            trunk(0.58, -0.53, (0.070, 0.085), One(j.hips)),
            trunk(0.585, -0.46, (0.118, 0.130), One(j.hips)),
            trunk(0.585, -0.30, (0.130, 0.140), One(j.hips)),
            trunk(0.595, -0.12, (0.118, 0.118), Two(j.hips, j.chest, 0.4)),
            trunk(0.580, 0.06, (0.140, 0.155), One(j.chest)),
            trunk(0.565, 0.22, (0.150, 0.178), One(j.chest)),
            trunk(0.580, 0.33, (0.110, 0.140), One(j.chest)),
            trunk(0.600, 0.38, (0.060, 0.080), One(j.chest)),
        ],
    );
    // Dark saddle along the back.
    let saddle = |y: f32, z: f32, half: (f32, f32), bind| ring([0.0, y, z], half, bind, DARK_FUR);
    f.limb(
        Plane::Upright,
        &[
            saddle(0.670, -0.50, (0.050, 0.020), One(j.hips)),
            saddle(0.700, -0.30, (0.085, 0.038), One(j.hips)),
            saddle(0.688, -0.12, (0.080, 0.038), Two(j.hips, j.chest, 0.4)),
            saddle(0.710, 0.06, (0.090, 0.040), One(j.chest)),
            saddle(0.725, 0.22, (0.098, 0.045), One(j.chest)),
            saddle(0.715, 0.30, (0.070, 0.035), One(j.chest)),
        ],
    );
    // Neck: a mane, sloping up to the head.
    let mane =
        |y: f32, z: f32, half: (f32, f32), bind, color: u32| ring([0.0, y, z], half, bind, color);
    f.limb(
        Plane::Upright,
        &[
            mane(0.625, 0.20, (0.120, 0.145), One(j.chest), DARK_FUR),
            mane(
                0.680,
                0.32,
                (0.122, 0.140),
                Two(j.chest, j.neck, 0.6),
                DARK_FUR,
            ),
            mane(
                0.750,
                0.42,
                (0.108, 0.115),
                Two(j.neck, j.head, 0.3),
                DARK_FUR,
            ),
            mane(0.775, 0.50, (0.085, 0.085), One(j.head), DARK_FUR),
        ],
    );
    f.add(
        j.head,
        FUR,
        Mat4::IDENTITY,
        loft(
            Plane::Upright,
            &[
                section([0.0, 0.790, 0.42], (0.080, 0.075)),
                section([0.0, 0.795, 0.50], (0.098, 0.088)),
                section([0.0, 0.785, 0.58], (0.080, 0.070)),
                section([0.0, 0.770, 0.64], (0.048, 0.042)),
            ],
        ),
    );
    f.add(
        j.head,
        LIGHT_FUR,
        Mat4::IDENTITY,
        loft(
            Plane::Upright,
            &[
                section([0.0, 0.765, 0.60], (0.056, 0.036)),
                section([0.0, 0.762, 0.74], (0.040, 0.028)),
                section([0.0, 0.762, 0.79], (0.030, 0.022)),
            ],
        ),
    );
    f.add(
        j.head,
        BLACK,
        at(0.0, 0.762, 0.790),
        cuboid(0.036, 0.026, 0.024),
    );
    f.add(
        j.jaw,
        LIGHT_FUR,
        Mat4::IDENTITY,
        loft(
            Plane::Upright,
            &[
                section([0.0, 0.725, 0.54], (0.058, 0.026)),
                section([0.0, 0.722, 0.70], (0.036, 0.016)),
                section([0.0, 0.724, 0.75], (0.024, 0.012)),
            ],
        ),
    );
    f.add(
        j.jaw,
        0x8c2f33,
        at(0.0, 0.732, 0.64),
        cuboid(0.050, 0.010, 0.17),
    );
    for (z, x) in [(0.765, 0.022), (0.70, 0.032)] {
        let tooth = at(x, 0.736, z) * Mat4::from_scale(Vec3::new(1.0, -1.0, 1.0));
        f.add_pair(j.head, 0xf5f0e0, tooth, MeshData::cone(0.008, 0.026, 4));
    }
    let eye = at(0.066, 0.800, 0.590) * Mat4::from_rotation_z(0.35);
    f.add_pair(j.head, glow(0xf2c230), eye, cuboid(0.022, 0.018, 0.026));
    f.add_pair(
        j.head,
        DARK_FUR,
        at(0.060, 0.850, 0.475) * Mat4::from_rotation_z(-0.15),
        MeshData::tapered_box((0.062, 0.040), (0.010, 0.010), 0.105),
    );
    let front = Leg {
        top: (0.056, 0.075),
        knee: (0.040, 0.046),
        ankle: (0.030, 0.034),
        color: FUR,
        lower_color: DARK_FUR,
        paw_color: LIGHT_FUR,
        paw: Vec3::new(0.044, 0.060, 0.125),
    };
    leg(&mut f, &build, &j, 0, &front);
    let back = Leg {
        top: (0.064, 0.100),
        ..front
    };
    leg(&mut f, &build, &j, 1, &back);
    // Tail: hangs down and back, thick in the middle, light at the tip.
    let hair =
        |y: f32, z: f32, half: f32, bind, color: u32| ring([0.0, y, z], (half, half), bind, color);
    f.limb(
        Plane::Upright,
        &[
            hair(0.625, -0.47, 0.034, One(j.tail), DARK_FUR),
            hair(0.570, -0.56, 0.052, One(j.tail), DARK_FUR),
            hair(0.480, -0.65, 0.066, Two(j.tail, j.tail_tip, 0.5), DARK_FUR),
            hair(0.390, -0.72, 0.052, One(j.tail_tip), LIGHT_FUR),
            hair(0.310, -0.77, 0.014, One(j.tail_tip), LIGHT_FUR),
        ],
    );

    // Crouches, then snaps forward and up with open jaws.
    let bite = move |f: &Figure| {
        let mut crouch = f.rest();
        crouch
            .turn(j.hips, 5.0, 0.0, 0.0)
            .turn(j.neck, 16.0, 0.0, 0.0)
            .turn(j.head, -14.0, 0.0, 0.0)
            .turn(j.jaw, 10.0, 0.0, 0.0)
            .turn(j.tail, -20.0, 0.0, 0.0);
        crouch.shift.z = -0.12;
        bend_legs(&mut crouch, &j, 26.0, -52.0);
        let mut leap = f.rest();
        leap.turn(j.hips, -13.0, 0.0, 0.0)
            .turn(j.neck, -8.0, 0.0, 0.0)
            .turn(j.head, 2.0, 0.0, 0.0)
            .turn(j.jaw, 40.0, 0.0, 0.0)
            .turn(j.tail, 30.0, 0.0, 0.0);
        leap.shift = Vec3::new(0.0, 0.03, 0.32);
        for s in 0..2 {
            leap.turn(j.upper[0][s], -46.0, 0.0, 0.0)
                .turn(j.lower[0][s], 34.0, 0.0, 0.0)
                .turn(j.upper[1][s], 34.0, 0.0, 0.0)
                .turn(j.lower[1][s], -8.0, 0.0, 0.0)
                .turn(j.paw[1][s], -12.0, 0.0, 0.0);
        }
        let mut shut = leap.clone();
        shut.turn(j.jaw, 0.0, 0.0, 0.0)
            .turn(j.head, 20.0, 12.0, 0.0)
            .turn(j.neck, 6.0, 0.0, 0.0);
        [crouch, leap, shut]
    };
    animal_clips(&mut f, &j, 0.52, 34.0, bite);
    f
}

/// A wild boar: heavy front, bristles along the back, tusks. 0.95 m high.
pub fn boar() -> Figure {
    const HIDE: u32 = 0x5d4334;
    const BRISTLE: u32 = 0x2f221c;
    const SNOUT: u32 = 0x9b6f5c;
    const TUSK: u32 = 0xf0e6cd;
    let build = Build {
        hips: (0.50, -0.38),
        chest: (0.52, -0.02),
        neck: (0.52, 0.32),
        head: (0.50, 0.46),
        jaw: (0.40, 0.56),
        tail: (0.60, -0.62),
        tail_tip: (0.52, -0.68),
        legs_x: 0.150,
        upper: [(0.38, 0.22), (0.38, -0.40)],
        lower: [(0.20, 0.20), (0.20, -0.43)],
        paw: [(0.05, 0.22), (0.05, -0.41)],
    };
    let mut f = Figure::default();
    let j = skeleton(&mut f, &build);
    let trunk = |y: f32, z: f32, half: (f32, f32), bind| ring([0.0, y, z], half, bind, HIDE);
    f.limb(
        Plane::Upright,
        &[
            trunk(0.52, -0.65, (0.090, 0.110), One(j.hips)),
            trunk(0.51, -0.56, (0.165, 0.180), One(j.hips)),
            trunk(0.51, -0.36, (0.195, 0.215), One(j.hips)),
            trunk(0.52, -0.12, (0.205, 0.232), Two(j.hips, j.chest, 0.45)),
            trunk(0.55, 0.10, (0.215, 0.255), One(j.chest)),
            trunk(0.56, 0.26, (0.195, 0.245), One(j.chest)),
            trunk(0.53, 0.40, (0.150, 0.190), Two(j.chest, j.neck, 0.7)),
            trunk(0.50, 0.48, (0.110, 0.130), Two(j.neck, j.head, 0.6)),
        ],
    );
    let mane = |y: f32, z: f32, half: (f32, f32), bind| ring([0.0, y, z], half, bind, BRISTLE);
    f.limb(
        Plane::Upright,
        &[
            mane(0.700, -0.45, (0.035, 0.025), One(j.hips)),
            mane(0.750, -0.12, (0.055, 0.045), Two(j.hips, j.chest, 0.45)),
            mane(0.830, 0.10, (0.065, 0.065), One(j.chest)),
            mane(0.835, 0.26, (0.060, 0.065), One(j.chest)),
            mane(0.735, 0.42, (0.050, 0.050), Two(j.chest, j.neck, 0.8)),
            mane(0.655, 0.52, (0.035, 0.030), One(j.head)),
        ],
    );
    // Standing bristles.
    for (y, z, joint) in [
        (0.755, -0.16, j.hips),
        (0.830, 0.00, j.chest),
        (0.870, 0.12, j.chest),
        (0.875, 0.24, j.chest),
    ] {
        f.add(
            joint,
            BRISTLE,
            at(0.0, y, z) * Mat4::from_rotation_x(-0.5),
            MeshData::tapered_box((0.045, 0.10), (0.010, 0.03), 0.09),
        );
    }
    f.add(
        j.head,
        HIDE,
        Mat4::IDENTITY,
        loft(
            Plane::Upright,
            &[
                section([0.0, 0.515, 0.40], (0.120, 0.135)),
                section([0.0, 0.510, 0.52], (0.128, 0.132)),
                section([0.0, 0.475, 0.66], (0.088, 0.090)),
                section([0.0, 0.445, 0.80], (0.060, 0.058)),
            ],
        ),
    );
    f.add(
        j.head,
        SNOUT,
        Mat4::IDENTITY,
        loft(
            Plane::Upright,
            &[
                section([0.0, 0.443, 0.79], (0.066, 0.062)),
                section([0.0, 0.443, 0.83], (0.068, 0.064)),
            ],
        ),
    );
    f.add_pair(
        j.head,
        BLACK,
        at(0.026, 0.430, 0.826),
        cuboid(0.020, 0.028, 0.014),
    );
    f.add(
        j.jaw,
        0x4a3529,
        Mat4::IDENTITY,
        loft(
            Plane::Upright,
            &[
                section([0.0, 0.385, 0.52], (0.085, 0.040)),
                section([0.0, 0.378, 0.70], (0.058, 0.026)),
                section([0.0, 0.380, 0.77], (0.040, 0.018)),
            ],
        ),
    );
    // Tusks curve out and up from the lower jaw.
    let tusk = at(0.052, 0.385, 0.735) * Mat4::from_rotation_z(-0.65);
    f.add_pair(
        j.jaw,
        TUSK,
        tusk,
        MeshData::tapered_box((0.034, 0.034), (0.026, 0.026), 0.075),
    );
    let tip =
        tusk * at(0.0, 0.070, 0.0) * Mat4::from_rotation_z(0.75) * Mat4::from_rotation_x(-0.3);
    f.add_pair(
        j.jaw,
        TUSK,
        tip,
        MeshData::tapered_box((0.026, 0.026), (0.004, 0.004), 0.085),
    );
    let eye = at(0.106, 0.535, 0.600);
    f.add_pair(j.head, glow(0xe2502c), eye, cuboid(0.020, 0.022, 0.026));
    f.add_pair(
        j.head,
        BRISTLE,
        at(0.100, 0.615, 0.455) * Mat4::from_rotation_z(-0.55) * Mat4::from_rotation_x(0.25),
        MeshData::tapered_box((0.080, 0.035), (0.016, 0.012), 0.115),
    );
    let front = Leg {
        top: (0.080, 0.105),
        knee: (0.048, 0.055),
        ankle: (0.036, 0.040),
        color: HIDE,
        lower_color: BRISTLE,
        paw_color: BLACK,
        paw: Vec3::new(0.044, 0.060, 0.105),
    };
    leg(&mut f, &build, &j, 0, &front);
    let back = Leg {
        top: (0.085, 0.120),
        ..front
    };
    leg(&mut f, &build, &j, 1, &back);
    let cord = |y: f32, z: f32, half: f32, bind| ring([0.0, y, z], (half, half), bind, BRISTLE);
    f.limb(
        Plane::Upright,
        &[
            cord(0.600, -0.62, 0.018, One(j.tail)),
            cord(0.530, -0.675, 0.014, Two(j.tail, j.tail_tip, 0.5)),
            cord(0.440, -0.700, 0.024, One(j.tail_tip)),
            cord(0.390, -0.710, 0.008, One(j.tail_tip)),
        ],
    );

    // Lowers the head, charges, and throws the tusks up.
    let gore = move |f: &Figure| {
        let mut low = f.rest();
        low.turn(j.hips, 5.0, 0.0, 0.0)
            .turn(j.neck, 14.0, 0.0, 0.0)
            .turn(j.head, 12.0, 0.0, 0.0);
        low.shift.z = -0.10;
        bend_legs(&mut low, &j, 18.0, -36.0);
        let mut charge = f.rest();
        charge
            .turn(j.hips, 3.0, 0.0, 0.0)
            .turn(j.neck, 12.0, 0.0, 0.0)
            .turn(j.head, 8.0, 0.0, 0.0);
        charge.shift.z = 0.24;
        for s in 0..2 {
            charge
                .turn(j.upper[0][s], -24.0, 0.0, 0.0)
                .turn(j.upper[1][s], 28.0, 0.0, 0.0)
                .turn(j.paw[1][s], -18.0, 0.0, 0.0);
        }
        let mut toss = charge.clone();
        toss.turn(j.hips, -8.0, 0.0, 0.0)
            .turn(j.neck, -24.0, 0.0, 6.0)
            .turn(j.head, -22.0, 10.0, 8.0)
            .turn(j.jaw, 10.0, 0.0, 0.0);
        [low, charge, toss]
    };
    animal_clips(&mut f, &j, 0.42, 36.0, gore);
    f
}

/// Bends all legs: the upper part by `upper`, the lower one by `lower`; the
/// paws stay level.
fn bend_legs(pose: &mut Pose, j: &Joints, upper: f32, lower: f32) {
    for end in 0..2 {
        for s in 0..2 {
            pose.turn(j.upper[end][s], upper, 0.0, 0.0)
                .turn(j.lower[end][s], lower, 0.0, 0.0)
                .turn(j.paw[end][s], -upper - lower, 0.0, 0.0);
        }
    }
}

/// `stride`: seconds per cycle of the trot; `reach`: how far the legs swing,
/// degrees; `attack`: the three poses of the attack.
fn animal_clips(
    f: &mut Figure,
    joints: &Joints,
    stride: f32,
    reach: f32,
    attack: impl Fn(&Figure) -> [Pose; 3],
) {
    let j = *joints;
    let stand = move |f: &Figure, t: f32| {
        let mut pose = f.rest();
        let breath = wave(t, 2.0, 0.0);
        let look = wave(t, 1.0, 0.0);
        pose.turn(j.chest, 0.9 * breath, 0.0, 0.0)
            .turn(j.neck, 2.5 * breath, 7.0 * look, 0.0)
            .turn(j.head, -2.0 * breath, 9.0 * look, 0.0)
            .turn(j.tail, 4.0 * breath, 13.0 * wave(t, 2.0, 0.1), 0.0)
            .turn(j.tail_tip, 0.0, 15.0 * wave(t, 2.0, -0.05), 0.0);
        bend_legs(&mut pose, &j, 3.0 - 2.0 * breath, -6.0 + 4.0 * breath);
        pose
    };
    f.clip("idle", 3.2, stand);

    // A trot: diagonal legs move together.
    f.clip("walk", stride, move |f, t| {
        let mut pose = f.rest();
        let bob = wave(t, 2.0, 0.1);
        pose.turn(j.hips, 1.5 * bob, 0.0, 0.0)
            .turn(j.chest, -2.0 * bob, 0.0, 0.0)
            .turn(j.neck, 5.0 + 3.0 * bob, 0.0, 0.0)
            .turn(j.head, -4.0 - 3.0 * bob, 0.0, 0.0)
            .turn(j.tail, 28.0 + 4.0 * bob, 0.0, 0.0)
            .turn(j.tail_tip, 14.0, 8.0 * wave(t, 1.0, 0.0), 0.0);
        for end in 0..2 {
            for s in 0..2 {
                let phase = if end == s { 0.25 } else { 0.75 };
                let forward = wave(t, 1.0, phase);
                let lift = wave(t, 1.0, phase + 0.30).max(0.0);
                pose.turn(j.upper[end][s], -reach * forward - 6.0 * lift, 0.0, 0.0)
                    .turn(j.lower[end][s], 4.0 + 58.0 * lift, 0.0, 0.0)
                    .turn(j.paw[end][s], 14.0 * lift, 0.0, 0.0);
            }
        }
        pose.shift.y = 0.05 * (0.5 + 0.5 * wave(t, 2.0, 0.25));
        pose
    });

    f.clip("attack", 0.70, move |f, t| {
        let start = stand(f, 0.0);
        let [wind_up, strike, finish] = attack(f);
        between(
            t,
            &[
                (0.0, start.clone()),
                (0.28, wind_up),
                (0.48, strike),
                (0.60, finish),
                (1.0, start),
            ],
        )
    });

    // The legs give way, then it rolls onto its right side.
    f.clip("death", 1.20, move |f, t| {
        let start = stand(f, 0.0);
        let mut stagger = f.rest();
        stagger
            .turn(j.hips, 4.0, 0.0, 10.0)
            .turn(j.neck, 22.0, 0.0, 0.0)
            .turn(j.head, 10.0, 0.0, 8.0)
            .turn(j.jaw, 14.0, 0.0, 0.0);
        bend_legs(&mut stagger, &j, 28.0, -58.0);
        let mut lying = f.rest();
        lying
            .turn(j.hips, 0.0, 0.0, 88.0)
            .turn(j.neck, 14.0, 0.0, 4.0)
            .turn(j.head, -8.0, 0.0, 4.0)
            .turn(j.jaw, 14.0, 0.0, 0.0)
            .turn(j.tail, 24.0, 0.0, 0.0);
        for (s, spread) in [(0, 1.0), (1, 0.4)] {
            lying
                .turn(j.upper[0][s], -30.0 * spread, 0.0, 6.0)
                .turn(j.lower[0][s], 28.0, 0.0, 0.0)
                .turn(j.upper[1][s], 24.0 * spread, 0.0, 6.0)
                .turn(j.lower[1][s], 18.0, 0.0, 0.0);
        }
        let mut bounce = lying.clone();
        bounce
            .turn(j.hips, 0.0, 0.0, 81.0)
            .turn(j.neck, 4.0, 0.0, 6.0);
        between(
            t,
            &[
                (0.0, start),
                (0.30, stagger),
                (0.62, lying.clone()),
                (0.73, bounce),
                (0.85, lying.clone()),
                (1.0, lying),
            ],
        )
    });
}
