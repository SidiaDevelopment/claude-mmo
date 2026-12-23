//! Height files: how they are read, sampled and refused.

use std::path::{Path, PathBuf};

use gamedata::{GameData, Heightfield, Terrain, TerrainConfig};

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

/// A copy of the repository's data in a folder that is deleted afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("mmo-terrain-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("maps")).unwrap();
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        for part in ["", "maps"] {
            for entry in std::fs::read_dir(data.join(part)).unwrap() {
                let entry = entry.unwrap();
                if entry.file_type().unwrap().is_file() {
                    let to = folder.join(part).join(entry.file_name());
                    std::fs::copy(entry.path(), to).unwrap();
                }
            }
        }
        Self(folder)
    }

    fn load(&self, section: &str) -> Result<GameData, String> {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/maps/meadow.toml");
        let text = std::fs::read_to_string(data).unwrap();
        std::fs::write(self.0.join("maps/meadow.toml"), text + section).unwrap();
        GameData::load(&self.0).map_err(|e| e.to_string())
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_map_file_names_its_heights() {
    let folder = Folder::new();
    let write = |name: &str, bytes: &[u8]| {
        std::fs::write(folder.0.join("maps").join(name), bytes).unwrap();
    };
    // White, black; a third of white, white.
    let pixels = [[255, 255], [0, 0], [0x55, 0x55], [255, 255]].concat();
    write(
        "test.height.png",
        &png([2, 2], png::BitDepth::Sixteen, &pixels),
    );
    write("eight.png", &png([2, 2], png::BitDepth::Eight, &[0; 4]));
    write("broken.png", b"no");
    let section = |file: &str, half: f32, more: &str| {
        format!(
            "\n[terrain]\nheights = {file:?}\nmin = [-{half:?}, -{half:?}]\n\
             max = [{half:?}, {half:?}]\nheight_min = -1.0\nheight_max = 2.0\n{more}\n"
        )
    };

    let water = section("test.height.png", 64.0, "water_level = -0.75");
    let data = folder.load(&water).unwrap();
    let terrain = data.maps["meadow"].terrain.as_ref().unwrap();
    assert_eq!(terrain.water_level(), Some(-0.75));
    let height = |x, z| terrain.heights().height_at(x, z);
    assert_eq!(height(-64.0, -64.0), 2.0);
    assert_eq!(height(64.0, -64.0), -1.0);
    assert!(height(-64.0, 64.0).abs() < 1e-6);
    assert_eq!(height(64.0, 64.0), 2.0);
    assert!(data.maps["town"].terrain.is_none());

    let good = "test.height.png";
    for (section, reason) in [
        (section("missing.png", 64.0, ""), "cannot read"),
        (section("../maps/test.height.png", 64.0, ""), "next to"),
        (section("eight.png", 64.0, ""), "16 bits"),
        (section("broken.png", 64.0, ""), "broken.png"),
        (section(good, 60.0, ""), "cover"),
        (section(good, 64.0, "watr_level = 1.0"), "watr_level"),
        (section(good, 64.0, "water_level = nan"), "water_level"),
        // Everything is far under water.
        (section(good, 64.0, "water_level = 9.0"), "is on ground"),
    ] {
        let error = folder.load(&section).unwrap_err();
        assert!(error.contains(reason), "{error}");
    }
}

#[test]
fn the_real_rules_are_these() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let rules = GameData::load(dir).unwrap().game.terrain;
    assert_eq!((rules.max_slope_degrees, rules.wading_depth), (40.0, 0.5));
}
