//! Two-legged characters. They share the skeleton and the motions and differ
//! in clothes and build.

use std::f32::consts::FRAC_PI_2;

use engine::{Mat4, MeshData, Quat, Vec3};

use crate::rig::Bind::{One, Skirt, Two};
use crate::rig::{between, ring, wave, Figure, Pose};
use crate::shape::{at, cuboid, loft, section, Plane};

const DARK: u32 = 0x22222a;

/// Joint numbers. `[left, right]`; facing +Z, left is +X.
#[derive(Clone, Copy)]
struct Joints {
    hips: usize,
    chest: usize,
    head: usize,
    upper_arm: [usize; 2],
    forearm: [usize; 2],
    hand: [usize; 2],
    thigh: [usize; 2],
    shin: [usize; 2],
    foot: [usize; 2],
}

const LEFT: usize = 0;
const RIGHT: usize = 1;
const SIDES: [(usize, f32); 2] = [(LEFT, 1.0), (RIGHT, -1.0)];

fn skeleton(f: &mut Figure) -> Joints {
    let hips = f.joint("hips", None, [0.0, 0.92, 0.0]);
    let chest = f.joint("chest", Some(hips), [0.0, 1.06, 0.0]);
    let head = f.joint("head", Some(chest), [0.0, 1.47, 0.0]);
    let mut pair = |name: &str, parent: [usize; 2], [x, y, z]: [f32; 3]| {
        [("l", x), ("r", -x)]
            .iter()
            .zip(parent)
            .map(|((side, x), parent)| f.joint(format!("{name}_{side}"), Some(parent), [*x, y, z]))
            .collect::<Vec<_>>()
            .try_into()
            .unwrap_or([0; 2])
    };
    let upper_arm = pair("upper_arm", [chest; 2], [0.225, 1.38, 0.0]);
    let forearm = pair("forearm", upper_arm, [0.255, 1.12, 0.0]);
    let hand = pair("hand", forearm, [0.265, 0.81, 0.01]);
    let thigh = pair("thigh", [hips; 2], [0.10, 0.90, 0.0]);
    let shin = pair("shin", thigh, [0.105, 0.50, 0.0]);
    let foot = pair("foot", shin, [0.105, 0.09, 0.0]);
    // The hand's +Y points the way a held stick would: forwards when the arm
    // hangs down.
    for hand in hand {
        f.joints[hand].turned = Quat::from_rotation_x(FRAC_PI_2);
    }
    Joints {
        hips,
        chest,
        head,
        upper_arm,
        forearm,
        hand,
        thigh,
        shin,
        foot,
    }
}

struct Look {
    skin: u32,
    sleeve: u32,
    forearm: u32,
    shirt: u32,
    trousers: u32,
    boots: u32,
    /// Factor on the width of trunk and arms.
    build: f32,
}

fn body(f: &mut Figure, j: &Joints, look: &Look) {
    let b = look.build;
    let shirt = look.shirt;
    let trunk = [
        ring([0.0, 0.79, 0.0], (0.150, 0.105), One(j.hips), look.trousers),
        ring([0.0, 0.92, 0.0], (0.155 * b, 0.115 * b), One(j.hips), shirt),
        ring(
            [0.0, 1.00, 0.0],
            (0.142 * b, 0.108 * b),
            Two(j.hips, j.chest, 0.3),
            shirt,
        ),
        ring(
            [0.0, 1.10, 0.0],
            (0.145 * b, 0.110 * b),
            Two(j.hips, j.chest, 0.8),
            shirt,
        ),
        ring(
            [0.0, 1.27, 0.0],
            (0.182 * b, 0.128 * b),
            One(j.chest),
            shirt,
        ),
        ring(
            [0.0, 1.38, 0.0],
            (0.185 * b, 0.115 * b),
            One(j.chest),
            shirt,
        ),
        ring([0.0, 1.45, -0.005], (0.095, 0.080), One(j.chest), look.skin),
        ring(
            [0.0, 1.47, 0.0],
            (0.055, 0.060),
            Two(j.chest, j.head, 0.4),
            look.skin,
        ),
        ring([0.0, 1.55, 0.005], (0.052, 0.058), One(j.head), look.skin),
    ];
    f.limb(Plane::Level, &trunk);

    for (s, side) in SIDES {
        let x = |x: f32| x * side;
        let (chest, upper, fore) = (j.chest, j.upper_arm[s], j.forearm[s]);
        let (sleeve, cuff, skin) = (look.sleeve, look.forearm, look.skin);
        f.limb(
            Plane::Level,
            &[
                ring(
                    [x(0.190), 1.435, 0.0],
                    (0.040, 0.050),
                    Two(chest, upper, 0.5),
                    sleeve,
                ),
                ring(
                    [x(0.215), 1.40, 0.0],
                    (0.068 * b, 0.072 * b),
                    Two(chest, upper, 0.75),
                    sleeve,
                ),
                ring(
                    [x(0.232), 1.32, 0.0],
                    (0.064 * b, 0.070 * b),
                    One(upper),
                    sleeve,
                ),
                ring(
                    [x(0.247), 1.18, 0.0],
                    (0.053 * b, 0.058 * b),
                    Two(upper, fore, 0.1),
                    sleeve,
                ),
                ring(
                    [x(0.255), 1.12, 0.0],
                    (0.050 * b, 0.056 * b),
                    Two(upper, fore, 0.5),
                    sleeve,
                ),
                ring(
                    [x(0.258), 1.06, 0.0],
                    (0.051 * b, 0.056 * b),
                    Two(upper, fore, 0.9),
                    cuff,
                ),
                ring(
                    [x(0.260), 1.00, 0.0],
                    (0.052 * b, 0.057 * b),
                    One(fore),
                    cuff,
                ),
                ring(
                    [x(0.264), 0.90, 0.0],
                    (0.040 * b, 0.046 * b),
                    One(fore),
                    skin,
                ),
                ring(
                    [x(0.265), 0.865, 0.0],
                    (0.030, 0.038),
                    Two(fore, j.hand[s], 0.5),
                    skin,
                ),
            ],
        );
        // A fist around whatever is at the joint, thumb on top.
        f.limb(
            Plane::Level,
            &[
                ring(
                    [x(0.265), 0.875, 0.0],
                    (0.030, 0.038),
                    Two(fore, j.hand[s], 0.5),
                    skin,
                ),
                ring(
                    [x(0.265), 0.845, 0.008],
                    (0.040, 0.050),
                    One(j.hand[s]),
                    skin,
                ),
                ring(
                    [x(0.265), 0.775, 0.010],
                    (0.042, 0.050),
                    One(j.hand[s]),
                    skin,
                ),
                ring(
                    [x(0.262), 0.755, 0.010],
                    (0.030, 0.040),
                    One(j.hand[s]),
                    skin,
                ),
            ],
        );
        f.add(
            j.hand[s],
            skin,
            at(x(0.235), 0.815, 0.045),
            cuboid(0.032, 0.036, 0.040),
        );

        let (thigh, shin, foot) = (j.thigh[s], j.shin[s], j.foot[s]);
        let (cloth, boot) = (look.trousers, look.boots);
        f.limb(
            Plane::Level,
            &[
                ring(
                    [x(0.085), 0.93, 0.0],
                    (0.062, 0.085),
                    Two(j.hips, thigh, 0.5),
                    cloth,
                ),
                ring(
                    [x(0.095), 0.84, 0.0],
                    (0.073, 0.092),
                    Two(j.hips, thigh, 0.85),
                    cloth,
                ),
                ring([x(0.100), 0.70, 0.0], (0.078, 0.092), One(thigh), cloth),
                ring(
                    [x(0.104), 0.56, 0.0],
                    (0.066, 0.076),
                    Two(thigh, shin, 0.1),
                    cloth,
                ),
                ring(
                    [x(0.105), 0.50, 0.004],
                    (0.063, 0.074),
                    Two(thigh, shin, 0.5),
                    cloth,
                ),
                ring(
                    [x(0.105), 0.44, 0.0],
                    (0.062, 0.070),
                    Two(thigh, shin, 0.9),
                    cloth,
                ),
                ring([x(0.105), 0.36, -0.006], (0.064, 0.072), One(shin), boot),
                ring([x(0.105), 0.35, -0.006], (0.076, 0.084), One(shin), boot),
                ring([x(0.105), 0.14, 0.0], (0.054, 0.060), One(shin), boot),
                ring(
                    [x(0.105), 0.07, 0.0],
                    (0.052, 0.062),
                    Two(shin, foot, 0.6),
                    boot,
                ),
            ],
        );
        f.limb(
            Plane::Upright,
            &[
                ring([x(0.105), 0.045, -0.085], (0.040, 0.045), One(foot), boot),
                ring([x(0.105), 0.055, -0.060], (0.052, 0.055), One(foot), boot),
                ring([x(0.106), 0.060, 0.050], (0.056, 0.060), One(foot), boot),
                ring([x(0.110), 0.042, 0.140], (0.056, 0.042), One(foot), boot),
                ring([x(0.110), 0.028, 0.185], (0.038, 0.028), One(foot), boot),
            ],
        );
    }
}

/// Skull with chin, nose, ears and eyes; 1.52 to 1.79 m.
fn face(f: &mut Figure, j: &Joints, skin: u32) {
    let skull = loft(
        Plane::Level,
        &[
            section([0.0, 1.515, 0.025], (0.055, 0.070)),
            section([0.0, 1.560, 0.015], (0.088, 0.100)),
            section([0.0, 1.650, 0.005], (0.104, 0.116)),
            section([0.0, 1.735, -0.005], (0.100, 0.112)),
            section([0.0, 1.785, -0.010], (0.066, 0.078)),
        ],
    );
    f.add(j.head, skin, Mat4::IDENTITY, skull);
    f.add(
        j.head,
        skin,
        at(0.0, 1.605, 0.120),
        MeshData::tapered_box((0.040, 0.050), (0.024, 0.016), 0.060),
    );
    f.add_pair(
        j.head,
        skin,
        at(0.108, 1.615, -0.005),
        cuboid(0.018, 0.055, 0.035),
    );
    f.add_pair(
        j.head,
        0xf4f1ea,
        at(0.045, 1.655, 0.112),
        cuboid(0.036, 0.024, 0.012),
    );
    f.add_pair(
        j.head,
        DARK,
        at(0.043, 1.656, 0.116),
        cuboid(0.016, 0.022, 0.010),
    );
}

/// The tunic below the belt.
fn skirt(f: &mut Figure, j: &Joints, color: u32, hem: u32, bottom: f32, flare: f32) {
    let legs = |share| Skirt(j.hips, j.thigh[LEFT], j.thigh[RIGHT], share);
    let size = |y: f32| {
        let wide = (0.94 - y) / (0.94 - bottom) * flare;
        (0.172 + wide, 0.126 + wide)
    };
    let (w, d) = size(bottom);
    let hem_top = bottom + 0.035;
    f.limb(
        Plane::Level,
        &[
            // Dark from below.
            ring([0.0, bottom, 0.0], (w * 0.98, d * 0.98), legs(0.95), DARK),
            ring([0.0, bottom, 0.0], (w, d), legs(0.95), hem),
            ring([0.0, hem_top, 0.0], size(hem_top), legs(0.92), color),
            ring([0.0, 0.76, 0.0], size(0.76), legs(0.75), color),
            ring([0.0, 0.85, 0.0], size(0.85), legs(0.45), color),
            ring([0.0, 0.94, 0.0], size(0.94), One(j.hips), color),
        ],
    );
}

fn belt(f: &mut Figure, j: &Joints, build: f32, leather: u32, metal: u32) {
    let (w, d) = (0.176 * build, 0.130 * build);
    let strap = loft(
        Plane::Level,
        &[
            section([0.0, 0.925, 0.0], (w, d)),
            section([0.0, 0.980, 0.0], (w, d)),
        ],
    );
    f.add(j.hips, leather, Mat4::IDENTITY, strap);
    f.add(
        j.hips,
        metal,
        at(0.0, 0.922, d),
        cuboid(0.065, 0.060, 0.018),
    );
}

fn shoulder_pads(f: &mut Figure, j: &Joints, color: u32, rim: u32) {
    for (s, side) in SIDES {
        let pad = |low: f32, high: f32, size: f32| {
            loft(
                Plane::Level,
                &[
                    section([0.240 * side, low, 0.0], (0.082 * size, 0.092 * size)),
                    section([0.225 * side, high, 0.0], (0.045 * size, 0.060 * size)),
                ],
            )
        };
        f.add(
            j.upper_arm[s],
            color,
            Mat4::IDENTITY,
            pad(1.345, 1.465, 1.0),
        );
        f.add(j.upper_arm[s], rim, Mat4::IDENTITY, pad(1.325, 1.350, 1.08));
    }
}

/// The hero, 1.8 m tall, in a blue tunic.
pub fn player() -> Figure {
    const TUNIC: u32 = 0x3b6fb5;
    const LIGHT_BLUE: u32 = 0x8fb4e0;
    const LEATHER: u32 = 0x5b3d26;
    const GOLD: u32 = 0xd8b04a;
    const HAIR: u32 = 0x6b4226;
    let mut f = Figure::default();
    let j = skeleton(&mut f);
    let look = Look {
        skin: 0xe6b48a,
        sleeve: TUNIC,
        forearm: LEATHER,
        shirt: TUNIC,
        trousers: 0x6f6250,
        boots: LEATHER,
        build: 1.0,
    };
    body(&mut f, &j, &look);
    face(&mut f, &j, look.skin);
    skirt(&mut f, &j, TUNIC, GOLD, 0.62, 0.050);
    belt(&mut f, &j, 1.0, LEATHER, GOLD);
    shoulder_pads(&mut f, &j, 0xaab2bd, GOLD);
    // A light stripe down the front of the tunic.
    let stripe = [
        ring(
            [0.0, 1.00, 0.104],
            (0.036, 0.014),
            Two(j.hips, j.chest, 0.3),
            LIGHT_BLUE,
        ),
        ring(
            [0.0, 1.10, 0.106],
            (0.036, 0.014),
            Two(j.hips, j.chest, 0.8),
            LIGHT_BLUE,
        ),
        ring([0.0, 1.27, 0.124], (0.036, 0.014), One(j.chest), LIGHT_BLUE),
        ring([0.0, 1.38, 0.111], (0.036, 0.014), One(j.chest), LIGHT_BLUE),
    ];
    f.limb(Plane::Level, &stripe);

    // Hair: a cap over the skull, longer at the back, and a fringe.
    let cap = loft(
        Plane::Level,
        &[
            section([0.0, 1.700, -0.020], (0.114, 0.122)),
            section([0.0, 1.755, -0.012], (0.112, 0.124)),
            section([0.0, 1.805, -0.015], (0.070, 0.085)),
        ],
    );
    f.add(j.head, HAIR, Mat4::IDENTITY, cap);
    f.add(
        j.head,
        HAIR,
        at(0.0, 1.545, -0.105),
        cuboid(0.200, 0.180, 0.060),
    );
    f.add_pair(
        j.head,
        HAIR,
        at(0.105, 1.625, -0.045),
        cuboid(0.028, 0.100, 0.100),
    );
    f.add(
        j.head,
        HAIR,
        at(-0.025, 1.710, 0.100) * Mat4::from_rotation_z(0.12),
        cuboid(0.150, 0.045, 0.035),
    );
    f.add_pair(
        j.head,
        HAIR,
        at(0.045, 1.688, 0.114),
        cuboid(0.042, 0.010, 0.012),
    );

    fighter_clips(&mut f, &j, 0.0);
    f
}

/// A robber: hooded and masked, dark leather, heavier and slightly stooped.
pub fn bandit() -> Figure {
    const CLOTH: u32 = 0x4d3b36;
    const HOOD: u32 = 0x7a2523;
    const LEATHER: u32 = 0x33261e;
    const METAL: u32 = 0x9a9ca2;
    let mut f = Figure::default();
    let j = skeleton(&mut f);
    let look = Look {
        skin: 0xc99872,
        sleeve: CLOTH,
        forearm: LEATHER,
        shirt: 0x5a4632,
        trousers: 0x3b3a38,
        boots: 0x241c18,
        build: 1.13,
    };
    body(&mut f, &j, &look);
    face(&mut f, &j, look.skin);
    skirt(&mut f, &j, 0x5a4632, LEATHER, 0.70, 0.035);
    belt(&mut f, &j, 1.13, LEATHER, METAL);
    // Bandolier from the left shoulder to the right hip, front and back.
    for (z, lean) in [(0.142, -0.62), (-0.142, -0.62)] {
        let strap = at(0.0, 1.20, z) * Mat4::from_rotation_z(lean) * at(0.0, -0.21, 0.0);
        f.add(j.chest, LEATHER, strap, cuboid(0.060, 0.42, 0.022));
    }
    for step in [-1.0, 0.0, 1.0] {
        let knife = at(0.066 * step, 1.175 + 0.092 * step, 0.150);
        f.add(j.chest, METAL, knife, cuboid(0.022, 0.05, 0.018));
    }
    // One spiked shoulder plate.
    f.add(
        j.upper_arm[LEFT],
        METAL,
        Mat4::IDENTITY,
        loft(
            Plane::Level,
            &[
                section([0.250, 1.330, 0.0], (0.092, 0.100)),
                section([0.235, 1.465, 0.0], (0.050, 0.062)),
            ],
        ),
    );
    let spike = at(0.275, 1.435, 0.0) * Mat4::from_rotation_z(-0.6);
    f.add(
        j.upper_arm[LEFT],
        METAL,
        spike,
        MeshData::cone(0.026, 0.10, 6),
    );

    // Hood open at the front, its tip falling back; a cloth over the mouth.
    f.add(
        j.head,
        HOOD,
        Mat4::IDENTITY,
        loft(
            Plane::Level,
            &[
                section([0.0, 1.690, -0.020], (0.125, 0.128)),
                section([0.0, 1.765, -0.015], (0.120, 0.128)),
                section([0.0, 1.825, -0.035], (0.066, 0.085)),
                section([0.0, 1.835, -0.090], (0.022, 0.030)),
            ],
        ),
    );
    f.add(
        j.head,
        HOOD,
        at(0.0, 1.480, -0.095),
        cuboid(0.225, 0.240, 0.080),
    );
    f.add_pair(
        j.head,
        HOOD,
        at(0.112, 1.500, 0.0),
        MeshData::tapered_box((0.030, 0.150), (0.026, 0.190), 0.22),
    );
    f.limb(
        Plane::Level,
        &[
            ring([0.0, 1.400, -0.005], (0.150, 0.135), One(j.chest), HOOD),
            ring(
                [0.0, 1.490, -0.005],
                (0.098, 0.100),
                Two(j.chest, j.head, 0.5),
                HOOD,
            ),
        ],
    );
    f.add(
        j.head,
        0x26201f,
        Mat4::IDENTITY,
        loft(
            Plane::Level,
            &[
                section([0.0, 1.505, 0.028], (0.064, 0.080)),
                section([0.0, 1.560, 0.020], (0.095, 0.108)),
                section([0.0, 1.635, 0.012], (0.106, 0.124)),
            ],
        ),
    );
    f.add_pair(
        j.head,
        DARK,
        at(0.045, 1.684, 0.112) * Mat4::from_rotation_z(0.25),
        cuboid(0.050, 0.014, 0.014),
    );

    fighter_clips(&mut f, &j, 9.0);
    f
}

/// A stout trader with a beard, a green robe, an apron and a flat hat.
pub fn merchant() -> Figure {
    const ROBE: u32 = 0x3f7a52;
    const TRIM: u32 = 0xe0b64a;
    const APRON: u32 = 0xd9c7a0;
    const BEARD: u32 = 0xb9b4ab;
    const HAT: u32 = 0x7c3f6b;
    let mut f = Figure::default();
    let j = skeleton(&mut f);
    let look = Look {
        skin: 0xe2ac88,
        sleeve: ROBE,
        forearm: ROBE,
        shirt: ROBE,
        trousers: 0x4a4038,
        boots: 0x4a3222,
        build: 1.18,
    };
    body(&mut f, &j, &look);
    face(&mut f, &j, look.skin);
    // Belly, under the apron.
    let belly = [
        ring([0.0, 0.90, 0.020], (0.205, 0.170), One(j.hips), ROBE),
        ring(
            [0.0, 1.02, 0.035],
            (0.210, 0.185),
            Two(j.hips, j.chest, 0.4),
            ROBE,
        ),
        ring(
            [0.0, 1.14, 0.030],
            (0.200, 0.172),
            Two(j.hips, j.chest, 0.8),
            ROBE,
        ),
        ring([0.0, 1.29, 0.0], (0.190, 0.130), One(j.chest), ROBE),
    ];
    f.limb(Plane::Level, &belly);
    let legs = |share| Skirt(j.hips, j.thigh[LEFT], j.thigh[RIGHT], share);
    f.limb(
        Plane::Level,
        &[
            ring([0.0, 0.16, 0.010], (0.260, 0.220), legs(0.3), TRIM),
            ring([0.0, 0.21, 0.010], (0.256, 0.216), legs(0.3), ROBE),
            ring([0.0, 0.60, 0.015], (0.228, 0.195), legs(0.2), ROBE),
            ring([0.0, 0.92, 0.020], (0.206, 0.172), One(j.hips), ROBE),
        ],
    );
    let apron = [
        ([0.0, 0.34, 0.222], 0.140, 0.10),
        ([0.0, 0.62, 0.202], 0.132, 0.08),
        ([0.0, 0.92, 0.190], 0.125, 0.0),
    ]
    .map(|(center, half, share)| ring(center, (half, 0.014), legs(share), APRON));
    f.limb(Plane::Level, &apron);
    let bib = [
        ring([0.0, 0.92, 0.190], (0.125, 0.014), One(j.hips), APRON),
        ring(
            [0.0, 1.03, 0.219],
            (0.120, 0.014),
            Two(j.hips, j.chest, 0.4),
            APRON,
        ),
        ring(
            [0.0, 1.14, 0.200],
            (0.105, 0.014),
            Two(j.hips, j.chest, 0.8),
            APRON,
        ),
        ring([0.0, 1.27, 0.143], (0.085, 0.014), One(j.chest), APRON),
    ];
    f.limb(Plane::Level, &bib);
    // Purse at the belt.
    f.add(
        j.hips,
        0x5f3b1a,
        at(0.175, 0.80, 0.140),
        MeshData::tapered_box((0.10, 0.08), (0.06, 0.05), 0.12),
    );
    f.add(
        j.hips,
        TRIM,
        at(0.175, 0.905, 0.140),
        cuboid(0.066, 0.016, 0.056),
    );

    // Beard, moustache, eyebrows, hair around the back.
    f.add(
        j.head,
        BEARD,
        Mat4::IDENTITY,
        loft(
            Plane::Level,
            &[
                section([0.0, 1.410, 0.120], (0.022, 0.018)),
                section([0.0, 1.490, 0.095], (0.068, 0.045)),
                section([0.0, 1.575, 0.075], (0.092, 0.058)),
                section([0.0, 1.605, 0.070], (0.098, 0.052)),
            ],
        ),
    );
    f.add_pair(
        j.head,
        0xcfcac0,
        at(0.030, 1.590, 0.128) * Mat4::from_rotation_z(-0.25),
        cuboid(0.060, 0.022, 0.024),
    );
    f.add_pair(
        j.head,
        BEARD,
        at(0.045, 1.688, 0.112),
        cuboid(0.046, 0.014, 0.018),
    );
    f.add(
        j.head,
        BEARD,
        at(0.0, 1.560, -0.095),
        cuboid(0.205, 0.150, 0.055),
    );
    // Hat with a brim and a feather.
    f.add(
        j.head,
        HAT,
        Mat4::IDENTITY,
        loft(
            Plane::Level,
            &[
                section([0.0, 1.715, -0.005], (0.165, 0.172)),
                section([0.0, 1.735, -0.005], (0.165, 0.172)),
            ],
        ),
    );
    f.add(
        j.head,
        HAT,
        Mat4::IDENTITY,
        loft(
            Plane::Level,
            &[
                section([0.0, 1.730, -0.005], (0.112, 0.122)),
                section([0.0, 1.790, -0.010], (0.130, 0.138)),
                section([0.010, 1.835, -0.020], (0.105, 0.112)),
            ],
        ),
    );
    f.add(
        j.head,
        TRIM,
        at(0.120, 1.735, -0.03) * Mat4::from_rotation_x(-0.6),
        MeshData::tapered_box((0.014, 0.045), (0.008, 0.012), 0.20),
    );

    // Hands folded over the belly, looking around for customers.
    f.clip("idle", 5.0, move |f, t| {
        let mut pose = f.rest();
        let breath = wave(t, 2.0, 0.0);
        let look = wave(t, 1.0, 0.0);
        pose.turn(j.chest, 1.0 + 1.2 * breath, 3.0 * look, 0.0)
            .turn(j.hips, 0.0, 0.0, 1.2 * look)
            .turn(j.head, 3.0 + 2.0 * breath, 22.0 * look, 0.0);
        for (s, side) in SIDES {
            pose.turn(j.upper_arm[s], -22.0 - breath, 0.0, 15.0 * side)
                .turn(j.forearm[s], -72.0 + 2.0 * breath, -36.0 * side, 0.0)
                .turn(j.thigh[s], 0.0, 0.0, 2.0 * side - 1.2 * look)
                .turn(j.foot[s], 0.0, 0.0, -2.0 * side);
        }
        pose
    });
    f
}

/// `stoop`: how far the upper body always leans forward, degrees.
fn fighter_clips(f: &mut Figure, joints: &Joints, stoop: f32) {
    let j = *joints;
    f.clip("idle", 2.8, move |f, t| {
        guard(f, &j, stoop, wave(t, 1.0, 0.0))
    });

    // A run rather than a stroll: characters cover several metres per second.
    f.clip("walk", 0.70, move |f, t| {
        let mut pose = f.rest();
        let sway = wave(t, 1.0, 0.25);
        pose.turn(j.hips, 6.0, 7.0 * sway, 0.0)
            .turn(j.chest, 5.0 + stoop, -16.0 * sway, 0.0)
            .turn(j.head, -8.0 - stoop * 0.7, 8.0 * sway, 0.0);
        for (s, side) in SIDES {
            // The right leg is half a cycle behind the left one.
            let phase = if s == LEFT { 0.25 } else { 0.75 };
            let forward = wave(t, 1.0, phase);
            // The knee bends while the leg comes forward, off the ground.
            let lift = wave(t, 1.0, phase + 0.30).max(0.0);
            // It gives way a little under the weight of the body.
            let load = wave(t, 1.0, phase - 0.25).max(0.0);
            pose.turn(
                j.thigh[s],
                -9.0 - 35.0 * forward - 12.0 * (lift + load),
                0.0,
                0.0,
            )
            .turn(j.shin[s], 12.0 + 76.0 * lift + 22.0 * load, 0.0, 0.0)
            .turn(j.foot[s], 4.0 + 14.0 * lift - 10.0 * load, 0.0, 0.0);
            // Arms swing against the legs; the weapon arm less.
            let swing = if s == LEFT { 38.0 } else { 24.0 };
            pose.turn(j.upper_arm[s], 8.0 + swing * forward, 0.0, 9.0 * side)
                .turn(j.forearm[s], -62.0 + 14.0 * forward, 0.0, 0.0);
        }
        // Both feet leave the ground for a moment in every step.
        pose.shift.y = 0.10 * (0.5 + 0.5 * wave(t, 2.0, 0.25));
        pose
    });

    f.clip("attack", 0.70, move |f, t| {
        let start = guard(f, &j, stoop, 0.0);
        let mut raised = start.clone();
        raised
            .turn(j.hips, -3.0, -16.0, 0.0)
            .turn(j.chest, -6.0 + stoop, -30.0, 0.0)
            .turn(j.head, 2.0, 34.0, 0.0)
            .turn(j.upper_arm[RIGHT], -142.0, 0.0, -24.0)
            .turn(j.forearm[RIGHT], -62.0, 0.0, 0.0)
            .turn(j.hand[RIGHT], -8.0, 0.0, 0.0)
            .turn(j.upper_arm[LEFT], -38.0, 0.0, 22.0)
            .turn(j.forearm[LEFT], -50.0, 0.0, 0.0)
            .turn(j.thigh[LEFT], -20.0, 0.0, 4.0)
            .turn(j.shin[LEFT], 22.0, 0.0, 0.0)
            .turn(j.foot[LEFT], -2.0, 0.0, -4.0)
            .turn(j.thigh[RIGHT], 14.0, 0.0, -4.0)
            .turn(j.shin[RIGHT], 18.0, 0.0, 0.0)
            .turn(j.foot[RIGHT], -28.0, 0.0, 4.0);
        let mut struck = start.clone();
        struck
            .turn(j.hips, 10.0, 14.0, 0.0)
            .turn(j.chest, 18.0 + stoop, 32.0, 0.0)
            .turn(j.head, -18.0 - stoop * 0.5, -32.0, 0.0)
            .turn(j.upper_arm[RIGHT], -62.0, 0.0, 10.0)
            .turn(j.forearm[RIGHT], -12.0, 0.0, 0.0)
            .turn(j.hand[RIGHT], 62.0, 0.0, 0.0)
            .turn(j.upper_arm[LEFT], 32.0, 0.0, 20.0)
            .turn(j.forearm[LEFT], -46.0, 0.0, 0.0)
            .turn(j.thigh[LEFT], -44.0, 0.0, 4.0)
            .turn(j.shin[LEFT], 42.0, 0.0, 0.0)
            .turn(j.foot[LEFT], -8.0, 0.0, -4.0)
            .turn(j.thigh[RIGHT], 20.0, 0.0, -4.0)
            .turn(j.shin[RIGHT], 16.0, 0.0, 0.0)
            .turn(j.foot[RIGHT], -26.0, 0.0, 4.0);
        // The blade carries on down to the left before the arm comes back.
        let mut followed = struck.clone();
        followed
            .turn(j.upper_arm[RIGHT], -28.0, 0.0, 30.0)
            .turn(j.forearm[RIGHT], -22.0, 0.0, 0.0);
        between(
            t,
            &[
                (0.0, start.clone()),
                (0.32, raised),
                (0.50, struck),
                (0.64, followed),
                (1.0, start),
            ],
        )
    });

    // Hit, buckles, falls on the back, bounces a little, lies still.
    f.clip("death", 1.30, move |f, t| {
        let start = guard(f, &j, stoop, 0.0);
        let mut hit = f.rest();
        hit.turn(j.hips, -14.0, 0.0, 0.0)
            .turn(j.chest, 24.0, 12.0, 0.0)
            .turn(j.head, 18.0, 0.0, 0.0);
        let mut lying = f.rest();
        lying
            .turn(j.hips, -90.0, 0.0, 0.0)
            .turn(j.chest, 2.0, 0.0, 0.0)
            .turn(j.head, 2.0, 26.0, 0.0);
        lying.shift = Vec3::new(0.0, 0.0, -0.10);
        for (s, side) in SIDES {
            hit.turn(j.upper_arm[s], -30.0, 0.0, 26.0 * side)
                .turn(j.forearm[s], -48.0, 0.0, 0.0)
                .turn(j.thigh[s], -34.0, 0.0, 5.0 * side)
                .turn(j.shin[s], 74.0, 0.0, 0.0)
                .turn(j.foot[s], -26.0, 0.0, 0.0);
            let bent = if s == LEFT { 1.0 } else { 0.0 };
            lying
                .turn(j.upper_arm[s], 15.0, 0.0, (52.0 + 18.0 * bent) * side)
                .turn(j.forearm[s], -6.0, 0.0, (6.0 + 22.0 * bent) * side)
                .turn(j.thigh[s], -4.0 - 26.0 * bent, 0.0, 9.0 * side)
                .turn(j.shin[s], 4.0 + 46.0 * bent, 0.0, 0.0)
                .turn(j.foot[s], 26.0, 0.0, 0.0);
        }
        // The sword lies flat beside the body instead of standing upright.
        lying.turn(j.hand[RIGHT], 81.0, 0.0, 0.0);
        let mut bounce = lying.clone();
        bounce
            .turn(j.hips, -84.0, 0.0, 0.0)
            .turn(j.chest, 10.0, 0.0, 0.0);
        let mut falling = hit.clone().halfway(&lying);
        falling.turn(j.head, 22.0, 0.0, 0.0);
        between(
            t,
            &[
                (0.0, start),
                (0.28, hit),
                (0.44, falling),
                (0.62, lying.clone()),
                (0.72, bounce),
                (0.84, lying.clone()),
                (1.0, lying),
            ],
        )
    });
}

impl Pose {
    fn halfway(self, other: &Self) -> Self {
        between(0.5, &[(0.0, self), (1.0, other.clone())])
    }
}

/// Standing ready with the weapon in front. `breath` runs from -1 to 1.
fn guard(f: &Figure, j: &Joints, stoop: f32, breath: f32) -> Pose {
    let mut pose = f.rest();
    pose.turn(j.hips, 2.0, -8.0, 0.0)
        .turn(j.chest, 2.0 + stoop + 1.5 * breath, -4.0, 0.0)
        .turn(j.head, -3.0 - stoop * 0.7 - breath, 11.0, 0.0)
        .turn(j.upper_arm[LEFT], 10.0 + breath, 0.0, 11.0)
        .turn(j.forearm[LEFT], -34.0 - 2.0 * breath, 0.0, 0.0)
        .turn(j.upper_arm[RIGHT], 6.0 + breath, 0.0, -12.0)
        .turn(j.forearm[RIGHT], -46.0 - 2.0 * breath, 0.0, 0.0)
        .turn(j.hand[RIGHT], 8.0, 0.0, 0.0);
    // Knees give a little with every breath, so the figure never freezes.
    let give = 1.5 - 1.5 * breath;
    pose.turn(j.thigh[LEFT], -14.0 - give, 0.0, 4.0)
        .turn(j.shin[LEFT], 15.0 + 2.0 * give, 0.0, 0.0)
        .turn(j.foot[LEFT], -3.0 - give, 8.0, -4.0)
        .turn(j.thigh[RIGHT], 6.0 - give, 0.0, -4.0)
        .turn(j.shin[RIGHT], 12.0 + 2.0 * give, 0.0, 0.0)
        .turn(j.foot[RIGHT], -20.0 - give, -10.0, 4.0);
    pose
}
