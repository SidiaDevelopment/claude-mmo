//! Height files: how they are read, sampled and refused.

mod common;

use common::{repository_data, Folder};
use gamedata::{GameData, Heightfield, MapDef, Obstacle, Terrain, TerrainConfig};

/// Three by two samples, two metres apart.
fn small() -> Heightfield {
    let heights = vec![0.0, 1.0, 3.0, 0.5, 2.5, -1.0];
    Heightfield::new([-2.0, 10.0], [2.0, 12.0], [3, 2], heights).unwrap()
}

#[test]
fn heights_between_the_samples_are_exactly_these() {
    let field = small();
    // On the samples, in the middle, beyond the edges.
    for (x, z, height) in [
        (-2.0, 10.0, 0.0),
        (0.0, 10.0, 1.0),
        (2.0, 12.0, -1.0),
        (0.0, 12.0, 2.5),
        (-1.0, 11.0, 1.0),
        (1.0, 10.0, 2.0),
        (-50.0, 0.0, 0.0),
        (50.0, 50.0, -1.0),
        (f32::NAN, 10.0, 0.0),
        (f32::INFINITY, 10.0, 3.0),
    ] {
        assert_eq!(field.height_at(x, z), height, "{x} {z}");
    }
    // To the last bit: server and client may be built for different systems.
    // Worked out separately in Python.
    let bits = |x, z| field.height_at(x, z).to_bits();
    let found = [bits(0.3, 10.7), bits(-1.234, 11.9), bits(1.999, 11.001)];
    assert_eq!(found, EXACT, "{found:#x?}");
}

const EXACT: [u32; 3] = [0x3fc4_a3d7, 0x3f9c_6594, 0x3f7f_958c];

#[test]
fn slopes_and_normals() {
    let field = small();
    // At the first sample it rises by 1 in 2 metres along x, by 0.5 along z.
    let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-6, "{a} {b}");
    near(field.slope_at(-2.0, 10.0), 0.5f32.hypot(0.25));
    let [x, y, z] = field.normal_at(-2.0, 10.0);
    let length = (0.25f32 + 1.0 + 0.0625).sqrt();
    near(x, -0.5 / length);
    near(y, 1.0 / length);
    near(z, -0.25 / length);
    assert_eq!(field.normal_at(-90.0, 0.0), [0.0, 1.0, 0.0]);
}

#[test]
fn impossible_fields_are_refused() {
    let new = |min, max, size, count| Heightfield::new(min, max, size, vec![0.0; count]);
    assert!(new([0.0; 2], [2.0; 2], [3, 3], 9).is_ok());
    assert!(new([0.0; 2], [2.0; 2], [3, 3], 8).is_err());
    assert!(new([0.0; 2], [2.0; 2], [1, 3], 3).is_err());
    assert!(new([0.0; 2], [0.0; 2], [3, 3], 9).is_err());
    assert!(new([0.0; 2], [2.0, f32::NAN], [3, 3], 9).is_err());
    // Samples farther apart along x than along z.
    assert!(new([0.0; 2], [4.0, 2.0], [3, 3], 9).is_err());
    assert!(Heightfield::new([0.0; 2], [1.0; 2], [2, 2], vec![f32::NAN; 4]).is_err());
}

#[test]
fn walkable_up_to_the_limits() {
    let rules = TerrainConfig {
        max_slope_degrees: 45.0,
        wading_depth: 0.5,
    };
    // Rises along x: by 0.9, 1.1 and 0 per metre.
    let row = [0.0, 0.9, 2.0, 2.0];
    let heights = Heightfield::new([0.0; 2], [3.0, 1.0], [4, 2], [row, row].concat()).unwrap();
    let dry = Terrain::new(heights.clone(), None, &rules);
    let walkable = [0, 1, 2].map(|i| dry.is_cell_walkable(i, 0));
    assert_eq!(walkable, [true, false, true]);
    assert!(dry.is_walkable(0.99, 0.5) && !dry.is_walkable(1.01, 0.5));
    let level = |level| Terrain::new(heights.clone(), Some(level), &rules).is_cell_walkable(0, 0);
    assert!(level(0.5) && !level(0.51));
}

fn png(size: [u32; 2], depth: png::BitDepth, bytes: &[u8]) -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, size[0], size[1]);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(depth);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(bytes).unwrap();
    writer.finish().unwrap();
    file
}

/// Reads the meadow with other lines instead of the one about its ground.
fn load(folder: &Folder, terrain: &str) -> Result<GameData, String> {
    let file = folder.0.join("maps/meadow.map");
    let text = std::fs::read_to_string(repository_data().join("maps/meadow.map")).unwrap();
    let lines = text.lines().map(|line| {
        let is_own = line.starts_with("  \"terrain\"");
        (if is_own { terrain } else { line }).to_owned() + "\n"
    });
    std::fs::write(file, lines.collect::<String>()).unwrap();
    GameData::load(&folder.0).map_err(|e| e.to_string())
}

#[test]
fn heights_lie_next_to_the_map() {
    let folder = Folder::new("heights");
    let write = |bytes: &[u8]| {
        std::fs::write(folder.0.join("maps/meadow.height.png"), bytes).unwrap();
    };
    // White, black; a third of white, white.
    let pixels = [[255, 255], [0, 0], [0x55, 0x55], [255, 255]].concat();
    let good = png([2, 2], png::BitDepth::Sixteen, &pixels);
    let line = |half: f32, more: &str| {
        format!(
            "  \"terrain\": {{ \"min\": [-{half}, -{half}], \"max\": [{half}, {half}], \
             \"low\": -1, \"high\": 2{more} }},"
        )
    };

    write(&good);
    let data = load(&folder, &line(64.0, ", \"water\": -0.75")).unwrap();
    let terrain = data.maps["meadow"].terrain.as_ref().unwrap();
    assert_eq!(terrain.water_level(), Some(-0.75));
    let height = |x, z| terrain.heights().height_at(x, z);
    assert_eq!(height(-64.0, -64.0), 2.0);
    assert_eq!(height(64.0, -64.0), -1.0);
    assert!(height(-64.0, 64.0).abs() < 1e-6);
    assert_eq!(height(64.0, 64.0), 2.0);

    for (half, more, reason) in [
        (60.0, "", "cover"),
        (64.0, ", \"watr\": 1", "watr"),
        (64.0, ", \"water\": 1e9", "water"),
        // Everything is far under water.
        (64.0, ", \"water\": 9", "is on ground"),
    ] {
        let error = load(&folder, &line(half, more)).unwrap_err();
        assert!(error.contains(reason), "{more}: {error}");
        assert!(error.contains("meadow.map"), "{error}");
    }
    write(&png([2, 2], png::BitDepth::Eight, &[0; 4]));
    let error = load(&folder, &line(64.0, "")).unwrap_err();
    assert!(error.contains("16 bits"), "{error}");
    write(b"no");
    let error = load(&folder, &line(64.0, "")).unwrap_err();
    assert!(error.contains("meadow.height.png"), "{error}");
    std::fs::remove_file(folder.0.join("maps/meadow.height.png")).unwrap();
    let error = load(&folder, &line(64.0, "")).unwrap_err();
    assert!(error.contains("there is no meadow.height.png"), "{error}");
}

#[test]
fn the_real_rules_are_these() {
    let rules = GameData::load(repository_data()).unwrap().game.terrain;
    assert_eq!((rules.max_slope_degrees, rules.wading_depth), (40.0, 0.5));
}

fn real_data() -> GameData {
    GameData::load(repository_data()).unwrap()
}

/// The meadow has hills to walk up, and its middle and its edge are at
/// height 0.
#[test]
fn the_real_meadow_has_hills() {
    let data = real_data();
    let meadow = &data.maps["meadow"];
    let heights = meadow.terrain.as_ref().unwrap().heights();
    assert!(heights.height_at(36.0, -30.0) > 6.0);
    assert!(heights.height_at(-28.0, 31.0) < -1.0);
    let arrival = &data.maps["town"].portal[0];
    assert_eq!(arrival.target_map, meadow.id);
    let level = [meadow.spawn, meadow.portal[0].center, arrival.target_pos];
    for [x, z] in level.into_iter().chain([[64.0, 9.0], [-31.0, -64.0]]) {
        assert_eq!(heights.height_at(x, z), 0.0, "{x} {z}");
        assert!(heights.slope_at(x, z) < 1e-3, "{x} {z}");
    }
    for spawner in &meadow.spawner {
        let [x, z] = spawner.center;
        assert!(heights.slope_at(x, z) < 0.1, "{:?}", spawner.center);
    }
}

/// Whoever stands somewhere on the meadow can walk to every other place on it.
#[test]
fn everywhere_on_the_real_meadow_can_be_reached() {
    let data = real_data();
    let map = &data.maps["meadow"];
    let open = open_places(map, data.game.player.radius);
    let side = (open.len() as f32).sqrt() as usize;
    let index = |[x, z]: [f32; 2]| {
        let place = |v: f32, min: f32| ((v - min) / STEP) as usize;
        place(z, map.min[1]) * side + place(x, map.min[0])
    };

    let mut reached = vec![false; open.len()];
    let mut next = vec![index(map.spawn)];
    while let Some(i) = next.pop() {
        if !open[i] || std::mem::replace(&mut reached[i], true) {
            continue;
        }
        let (x, z) = (i % side, i / side);
        next.extend((x > 0).then(|| i - 1));
        next.extend((x + 1 < side).then(|| i + 1));
        next.extend((z > 0).then(|| i - side));
        next.extend((z + 1 < side).then(|| i + side));
    }

    for spawner in &map.spawner {
        assert!(reached[index(spawner.center)], "{:?}", spawner.center);
    }
    for portal in &map.portal {
        assert!(reached[index(portal.center)], "{:?}", portal.center);
    }
    let closed = open.iter().filter(|open| !**open).count();
    assert!(closed > 0, "the ruins and the bank are in the way");
    let pockets = (0..open.len()).filter(|i| open[*i] && !reached[*i]);
    let pockets: Vec<_> = pockets.map(|i| (i % side, i / side)).collect();
    assert!(pockets.is_empty(), "{pockets:?}");
}

/// Distance between the places looked at, in metres.
const STEP: f32 = 0.25;

/// Row by row, whether someone this wide can stand there.
fn open_places(map: &MapDef, radius: f32) -> Vec<bool> {
    let terrain = map.terrain.as_ref().unwrap();
    let side = [0, 1].map(|i| ((map.max[i] - map.min[i]) / STEP) as usize);
    let is_open = |x: f32, z: f32| {
        let around = (-2..=2).flat_map(|i| (-2..=2).map(move |j| (i as f32, j as f32)));
        let mut around = around.map(|(i, j)| (i * 0.5 * radius, j * 0.5 * radius));
        let ground = around.all(|(dx, dz)| {
            dx * dx + dz * dz > radius * radius || terrain.is_walkable(x + dx, z + dz)
        });
        let free = |o: &Obstacle| match o {
            Obstacle::Box {
                center,
                half_extents,
                ..
            } => {
                (x - center[0]).abs() > half_extents[0] + radius
                    || (z - center[1]).abs() > half_extents[1] + radius
            }
            Obstacle::Cylinder {
                center, radius: r, ..
            } => (x - center[0]).hypot(z - center[1]) > r + radius,
        };
        ground && map.obstacle.iter().all(free)
    };
    let places = (0..side[1]).flat_map(|j| (0..side[0]).map(move |i| (i as f32, j as f32)));
    places
        .map(|(i, j)| (map.min[0] + (i + 0.5) * STEP, map.min[1] + (j + 0.5) * STEP))
        .map(|(x, z)| is_open(x, z))
        .collect()
}
