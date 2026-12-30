//! What lies where: the design of the world. All numbers are metres on the map; z grows
//! towards the sea. The lines between the areas are x or z = 512 and 1024.

use crate::maths::{curve, far, P};

/// The playable side of the map.
pub const SIDE: f64 = 1536.0;
/// The road leaves the town here.
pub const GATE: P = [146.0, 1345.0];
/// Where the origin of the old town lies now.
pub const TOWN: P = [140.0, 1464.0];
/// The land ends here.
pub const COAST: f64 = TOWN[1] + 40.0;
/// The rectangle of the pictures of the town.
pub const TOWN_MIN: P = [TOWN[0] - 72.0, TOWN[1] - 120.0];
pub const TOWN_MAX: P = [TOWN[0] + 72.0, TOWN[1] + 116.0];

/// Metres from the pictures of the town, 0 in them.
pub fn from_town(at: P) -> f64 {
    let out = [0, 1].map(|i| (TOWN_MIN[i] - at[i]).max(at[i] - TOWN_MAX[i]).max(0.0));
    out[0].hypot(out[1])
}

/// Ridges: a line, how high, and how wide it falls off.
pub const RIDGES: &[(&[P], f64, f64)] = &[
    (
        &[[590.0, 410.0], [670.0, 430.0], [715.0, 570.0]],
        26.0,
        58.0,
    ),
    (
        &[
            [1130.0, 860.0],
            [1230.0, 900.0],
            [1420.0, 880.0],
            [1600.0, 930.0],
        ],
        27.0,
        62.0,
    ),
    (
        &[
            [30.0, 560.0],
            [100.0, 760.0],
            [70.0, 960.0],
            [-30.0, 1080.0],
        ],
        20.0,
        60.0,
    ),
    (
        &[
            [1010.0, -30.0],
            [1000.0, 90.0],
            [1180.0, 60.0],
            [1300.0, 40.0],
        ],
        26.0,
        60.0,
    ),
    (&[[330.0, 30.0], [420.0, 60.0], [560.0, 40.0]], 18.0, 55.0),
    (&[[1180.0, 1190.0], [1210.0, 1270.0]], 15.0, 50.0),
    (&[[560.0, 1130.0], [660.0, 1200.0]], 16.0, 55.0),
];

/// Rivers from the spring on, and their width. Each ends in one of [`LAKES`].
pub const RIVERS: &[(&[P], f64, usize)] = &[
    (
        &[
            [900.0, 90.0],
            [885.0, 170.0],
            [880.0, 240.0],
            [880.0, 262.0],
            [880.0, 284.0],
            [850.0, 380.0],
            [900.0, 520.0],
            [890.0, 660.0],
            [915.0, 780.0],
            [920.0, 838.0],
            [920.0, 860.0],
            [920.0, 882.0],
            [950.0, 1000.0],
            [900.0, 1130.0],
            [880.0, 1238.0],
            [880.0, 1260.0],
            [880.0, 1282.0],
            [870.0, 1340.0],
            [860.0, 1390.0],
        ],
        5.0,
        0,
    ),
    (
        &[
            [380.0, 250.0],
            [410.0, 350.0],
            [385.0, 470.0],
            [400.0, 600.0],
            [430.0, 700.0],
            [430.0, 768.0],
            [430.0, 790.0],
            [430.0, 812.0],
            [450.0, 850.0],
            [465.0, 890.0],
        ],
        3.0,
        1,
    ),
];

/// Where one wades through a river: about where it is, the river, and the paths that lead to
/// it from both sides, each from a road or a place on.
pub const FORDS: &[(P, usize, &[P], &[P])] = &[
    // From the road through the middle to the shepherds.
    (
        [898.0, 575.0],
        0,
        &[[843.0, 590.0], [868.0, 580.0]],
        &[[925.0, 578.0], [955.0, 588.0]],
    ),
    // From there to the bandits' fort.
    (
        [925.0, 1070.0],
        0,
        &[[755.0, 1070.0], [820.0, 1090.0], [880.0, 1078.0]],
        &[[965.0, 1062.0], [1005.0, 1040.0]],
    ),
    // Past the chapel from the western road to the one to the four stones.
    (
        [386.0, 466.0],
        1,
        &[[270.0, 462.0], [310.0, 452.0], [355.0, 460.0]],
        &[[420.0, 466.0], [494.0, 456.0]],
    ),
];

/// A ford as it lies on its river.
pub struct Ford {
    pub at: P,
    /// The way of the water there, with length 1.
    pub way: P,
    pub river: usize,
    /// Where one walks: the path from end to end.
    pub path: Vec<P>,
}

pub fn fords() -> Vec<Ford> {
    let of = |(about, river, from, to): &(P, usize, &[P], &[P])| {
        let line = curve(RIVERS[*river].0);
        let near = |i: &usize| far(line[*i], *about);
        let i = (3..line.len() - 3).min_by(|a, b| near(a).total_cmp(&near(b)));
        let i = i.expect("a river has a length");
        let way = [0, 1].map(|k| line[i + 3][k] - line[i - 3][k]);
        let length = way[0].hypot(way[1]);
        let (at, way) = (line[i], way.map(|v| v / length));
        // Straight through the water, towards the side where the path goes on.
        let mut across = [way[1], -way[0]];
        let on = [0, 1].map(|k| to[0][k] - at[k]);
        if across[0] * on[0] + across[1] * on[1] < 0.0 {
            across = across.map(|v| -v);
        }
        let beside = |by: f64| [0, 1].map(|k| at[k] + across[k] * by);
        let through = [-12.0, -6.0, 0.0, 6.0, 12.0].map(beside);
        let path = from
            .iter()
            .copied()
            .chain(through)
            .chain(to.iter().copied());
        Ford {
            at,
            way,
            river: *river,
            path: path.collect(),
        }
    };
    FORDS.iter().map(of).collect()
}

/// All roads and the paths to the fords, as soft lines.
pub fn roads() -> Vec<Vec<P>> {
    let fords = fords().into_iter().map(|ford| ford.path);
    let roads = ROADS.iter().map(|road| road.to_vec());
    roads.chain(fords).map(|road| curve(&road)).collect()
}

/// Lakes: middle, and half the size.
pub const LAKES: &[(P, P)] = &[
    ([858.0, 1408.0], [62.0, 34.0]),
    ([468.0, 905.0], [26.0, 19.0]),
    ([1335.0, 420.0], [44.0, 32.0]),
    ([120.0, 330.0], [32.0, 22.0]),
];

/// Bridges: the middle, and whether of stone. They lie along x, and so do road and river
/// around them: see the points of both.
pub const BRIDGES: &[(P, bool)] = &[
    ([880.0, 262.0], false),
    ([920.0, 860.0], true),
    ([880.0, 1260.0], true),
    ([430.0, 790.0], false),
];

pub const ROADS: &[&[P]] = &[
    // The road of the kings: from the gate over the four corners into the hills of the east.
    &[
        [146.0, 1350.0],
        [148.0, 1322.0],
        [190.0, 1240.0],
        [300.0, 1160.0],
        [420.0, 1090.0],
        [512.0, 1024.0],
        [620.0, 960.0],
        [760.0, 890.0],
        [890.0, 860.0],
        [906.0, 860.0],
        [920.0, 860.0],
        [934.0, 860.0],
        [950.0, 860.0],
        [1024.0, 815.0],
        [1120.0, 745.0],
        [1250.0, 720.0],
        [1400.0, 640.0],
    ],
    // North along the western edge.
    &[
        [148.0, 1322.0],
        [165.0, 1180.0],
        [240.0, 1024.0],
        [262.0, 880.0],
        [215.0, 720.0],
        [262.0, 512.0],
        [290.0, 350.0],
        [250.0, 200.0],
    ],
    // Along the coast.
    &[
        [148.0, 1322.0],
        [300.0, 1310.0],
        [420.0, 1250.0],
        [512.0, 1262.0],
        [640.0, 1310.0],
        [760.0, 1290.0],
        [850.0, 1260.0],
        [866.0, 1260.0],
        [880.0, 1260.0],
        [894.0, 1260.0],
        [910.0, 1260.0],
        [1024.0, 1300.0],
        [1160.0, 1370.0],
        [1330.0, 1360.0],
    ],
    // From the fishers back north, all along the east.
    &[
        [1330.0, 1360.0],
        [1390.0, 1200.0],
        [1300.0, 1024.0],
        [1330.0, 880.0],
        [1250.0, 720.0],
        [1290.0, 512.0],
        [1230.0, 330.0],
        [1120.0, 210.0],
    ],
    // The northern road.
    &[
        [250.0, 200.0],
        [380.0, 170.0],
        [512.0, 215.0],
        [640.0, 270.0],
        [740.0, 290.0],
        [850.0, 262.0],
        [866.0, 262.0],
        [880.0, 262.0],
        [894.0, 262.0],
        [910.0, 262.0],
        [1024.0, 230.0],
        [1120.0, 210.0],
        [1260.0, 160.0],
        [1390.0, 130.0],
    ],
    // Through the middle from north to south.
    &[
        [740.0, 290.0],
        [820.0, 420.0],
        [835.0, 512.0],
        [845.0, 610.0],
        [790.0, 710.0],
        [700.0, 760.0],
        [735.0, 900.0],
        [760.0, 1024.0],
        [740.0, 1150.0],
        [760.0, 1290.0],
    ],
    // From the western road to the middle.
    &[
        [262.0, 880.0],
        [330.0, 810.0],
        [400.0, 790.0],
        [416.0, 790.0],
        [430.0, 790.0],
        [444.0, 790.0],
        [460.0, 790.0],
        [512.0, 770.0],
        [600.0, 740.0],
        [700.0, 760.0],
    ],
    // To the four stones and on to the north.
    &[
        [600.0, 740.0],
        [570.0, 620.0],
        [512.0, 524.0],
        [470.0, 380.0],
        [512.0, 215.0],
    ],
    // To the bandits' fort.
    &[[1024.0, 815.0], [1060.0, 930.0], [1024.0, 1008.0]],
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Farm,
    Hamlet,
    Fishers,
    Ruins,
    Chapel,
    Camp,
    Fort,
    Stones,
    Den,
    Inn,
    Quarry,
    Mill,
}

impl Kind {
    /// Where people live, and monsters keep away.
    pub fn is_lived_in(self) -> bool {
        use Kind::*;
        matches!(self, Farm | Hamlet | Fishers | Inn | Mill)
    }
}

pub struct Place {
    pub name: &'static str,
    pub kind: Kind,
    pub at: P,
    /// Level ground around it.
    pub radius: f64,
    pub yaw: f64,
}

const fn place(name: &'static str, kind: Kind, at: P, radius: f64, yaw: f64) -> Place {
    Place {
        name,
        kind,
        at,
        radius,
        yaw,
    }
}

pub const PLACES: &[Place] = &[
    // Area 0
    place("Highfield Farm", Kind::Farm, [215.0, 165.0], 30.0, 20.0),
    place("Forgotten Hall", Kind::Ruins, [95.0, 110.0], 20.0, 40.0),
    place("Brushwood Camp", Kind::Camp, [410.0, 215.0], 13.0, 0.0),
    place("Sunken Chapel", Kind::Chapel, [330.0, 420.0], 20.0, -20.0),
    // Where areas 0, 1, 3 and 4 meet
    place("The Four Stones", Kind::Stones, [512.0, 512.0], 20.0, 0.0),
    // Area 1
    place("Millbrook", Kind::Hamlet, [715.0, 325.0], 28.0, 0.0),
    place("Millbrook Mill", Kind::Mill, [790.0, 235.0], 14.0, 0.0),
    place("Hill Chapel", Kind::Chapel, [600.0, 120.0], 20.0, 70.0),
    // On the line between areas 1 and 2
    place("Roadblock", Kind::Camp, [1024.0, 246.0], 14.0, 90.0),
    // Area 2
    place("Eastwatch", Kind::Hamlet, [1140.0, 240.0], 28.0, 30.0),
    place("Broken Tower", Kind::Ruins, [1410.0, 125.0], 22.0, 10.0),
    place("Tarn Camp", Kind::Camp, [1415.0, 460.0], 13.0, 60.0),
    // Where areas 1, 2, 4 and 5 meet
    place("Wolf Hollow", Kind::Den, [1024.0, 512.0], 16.0, 0.0),
    // Area 3
    place("Camp of the Crew", Kind::Camp, [330.0, 950.0], 15.0, 0.0),
    place("Westridge Farm", Kind::Farm, [165.0, 690.0], 30.0, -10.0),
    place("Old Garrison", Kind::Ruins, [110.0, 930.0], 22.0, 25.0),
    // On the line between areas 3 and 6
    place("Halfway Inn", Kind::Inn, [262.0, 1024.0], 20.0, 90.0),
    // Where areas 3, 4, 6 and 7 meet
    place("Old Crossing", Kind::Ruins, [512.0, 1024.0], 26.0, 0.0),
    // Area 4
    place("Greyfang's Den", Kind::Den, [605.0, 895.0], 14.0, 0.0),
    place("Middleham", Kind::Hamlet, [675.0, 795.0], 28.0, 60.0),
    place("Shepherd's Rest", Kind::Farm, [955.0, 600.0], 30.0, 0.0),
    // On the line between areas 4 and 5
    place("Toll House", Kind::Ruins, [1024.0, 775.0], 18.0, -30.0),
    // Area 5
    place("Quarry", Kind::Quarry, [1420.0, 620.0], 20.0, 0.0),
    place("Greenhollow", Kind::Hamlet, [1215.0, 685.0], 28.0, 15.0),
    // Where areas 4, 5, 7 and 8 meet
    place("Bandits' Fort", Kind::Fort, [1024.0, 1024.0], 24.0, 0.0),
    // Area 6
    place("Gatefield Farm", Kind::Farm, [265.0, 1255.0], 30.0, 10.0),
    place("Orchard Farm", Kind::Farm, [90.0, 1215.0], 30.0, 80.0),
    // On the line between areas 6 and 7, by the sea and well away from the coast road: it is
    // the first camp that somebody from the town could walk into.
    place("Smugglers", Kind::Camp, [512.0, 1405.0], 14.0, 180.0),
    // Area 7
    place("Lakeside", Kind::Farm, [755.0, 1345.0], 30.0, 0.0),
    place("Barrow Ruins", Kind::Ruins, [620.0, 1420.0], 18.0, 50.0),
    // On the line between areas 7 and 8
    place(
        "Eastern Roadblock",
        Kind::Camp,
        [1024.0, 1318.0],
        14.0,
        180.0,
    ),
    // Area 8
    place("Farshore", Kind::Fishers, [1330.0, 1395.0], 28.0, 0.0),
    place("Ridge Chapel", Kind::Chapel, [1230.0, 1130.0], 20.0, -40.0),
    place("Hunters' Camp", Kind::Camp, [1450.0, 1110.0], 13.0, 0.0),
];
