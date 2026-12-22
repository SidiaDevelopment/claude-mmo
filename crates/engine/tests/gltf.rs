//! Loading the generated models and files that are broken in various ways.

use std::path::{Path, PathBuf};

use engine::{load_gltf, MeshData, ModelError, Vec3};

fn model(name: &str) -> MeshData {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/models")
        .join(name);
    load_gltf(&path).unwrap_or_else(|e| panic!("{e}"))
}

fn size(mesh: &MeshData) -> Vec3 {
    let (lo, hi) = mesh.bounds().unwrap();
    hi - lo
}

#[test]
fn generated_models_load_and_follow_the_conventions() {
    for (name, height) in [
        ("player.gltf", 1.75..1.85),
        ("wolf.gltf", 0.85..0.95),
        ("loot.gltf", 0.3..0.6),
        ("tree.gltf", 4.5..5.5),
        ("rock.gltf", 0.7..1.3),
    ] {
        let mesh = model(name);
        let (lo, hi) = mesh.bounds().unwrap();
        assert!(lo.y.abs() < 1e-3, "{name} stands at y = {}", lo.y);
        assert!(height.contains(&hi.y), "{name} is {} m tall", hi.y);
        assert!(((lo + hi) * 0.5).x.abs() < 0.1, "{name} is off centre");
        for v in &mesh.vertices {
            assert!((Vec3::from(v.normal).length() - 1.0).abs() < 1e-3);
        }
        let first = mesh.vertices[0].color;
        assert_ne!(first, [1.0; 4], "{name}: material colours are applied");
    }
}

#[test]
fn characters_face_positive_z() {
    // The wolf's long axis is Z and its narrow muzzle is at the +Z end.
    let wolf = model("wolf.gltf");
    let s = size(&wolf);
    assert!(s.z > 2.0 * s.x);
    let front = wolf.bounds().unwrap().1.z;
    let muzzle = wolf.vertices.iter().filter(|v| v.position[2] > front - 0.1);
    assert!(muzzle.clone().count() > 0);
    assert!(muzzle
        .clone()
        .all(|v| v.position[0].abs() < 0.1 && v.position[1] > 0.5));

    // Of all the player's points below 10 cm, the toes reach further forward
    // than the heels reach back.
    let feet: Vec<_> = model("player.gltf")
        .vertices
        .iter()
        .filter(|v| v.position[1] < 0.1)
        .map(|v| v.position[2])
        .collect();
    let toes = feet.iter().cloned().fold(f32::MIN, f32::max);
    let heels = feet.iter().cloned().fold(f32::MAX, f32::min);
    assert!(toes > -heels);
}

/// Three positions (a triangle facing +Z), three RGB colours, three u16 indices.
const BUFFER_LEN: usize = 36 + 36 + 6;

fn buffer() -> Vec<u8> {
    let mut bytes = Vec::new();
    for f in [
        0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, // positions
        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, // colours
    ] {
        bytes.extend(f.to_le_bytes());
    }
    for i in [0u16, 1, 2] {
        bytes.extend(i.to_le_bytes());
    }
    assert_eq!(bytes.len(), BUFFER_LEN);
    bytes
}

const VALID: &str = r#"{
  "asset": { "version": "2.0" },
  "scene": 0,
  "scenes": [{ "nodes": [0] }],
  "nodes": [
    { "children": [1], "translation": [10, 0, 0] },
    { "mesh": 0, "scale": [2, 2, 2] }
  ],
  "materials": [{ "pbrMetallicRoughness": { "baseColorFactor": [0.5, 0.5, 0.5, 1] } }],
  "meshes": [{ "primitives": [{
    "attributes": { "POSITION": 0, "COLOR_0": 1 }, "indices": 2, "material": 0
  }] }],
  "accessors": [
    { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0,0,0], "max": [1,1,0] },
    { "bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC3" },
    { "bufferView": 2, "componentType": 5123, "count": 3, "type": "SCALAR" }
  ],
  "bufferViews": [
    { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
    { "buffer": 0, "byteOffset": 36, "byteLength": 36 },
    { "buffer": 0, "byteOffset": 72, "byteLength": 6 }
  ],
  "buffers": [{ "byteLength": 78, "uri": "data.bin" }]
}"#;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("engine-gltf-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn load(&self, json: &str, bin: &[u8]) -> Result<MeshData, ModelError> {
        std::fs::write(self.0.join("data.bin"), bin).unwrap();
        std::fs::write(self.0.join("model.gltf"), json).unwrap();
        load_gltf(self.0.join("model.gltf"))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn node_transforms_vertex_colors_and_missing_normals() {
    let mesh = TempDir::new("valid").load(VALID, &buffer()).unwrap();
    assert_eq!(mesh.indices, [0, 1, 2]);
    assert_eq!(mesh.vertices[1].position, [12.0, 0.0, 0.0]);
    assert_eq!(mesh.vertices[2].position, [10.0, 2.0, 0.0]);
    assert_eq!(mesh.vertices[1].color, [0.0, 0.5, 0.0, 1.0]);
    assert!(mesh.vertices.iter().all(|v| v.normal == [0.0, 0.0, 1.0]));
}

#[test]
fn double_sided_materials_get_a_back() {
    let json = VALID.replace(
        r#""materials": [{"#,
        r#""materials": [{ "doubleSided": true,"#,
    );
    let mesh = TempDir::new("double").load(&json, &buffer()).unwrap();
    assert_eq!(mesh.indices, [0, 1, 2, 3, 5, 4]);
    assert_eq!(mesh.vertices[3].normal, [-0.0, -0.0, -1.0]);
}

#[test]
fn broken_files_are_errors_not_panics() {
    let dir = TempDir::new("broken");
    let mut bad_index = buffer();
    bad_index[BUFFER_LEN - 2] = 200;
    let mut nan = buffer();
    nan[..4].copy_from_slice(&f32::NAN.to_le_bytes());

    let replace = |from: &str, to: &str| {
        assert!(VALID.contains(from));
        VALID.replace(from, to)
    };
    let cases = [
        ("empty file", String::new(), buffer()),
        ("not json", "hello".into(), buffer()),
        ("truncated json", VALID[..300].into(), buffer()),
        ("short buffer file", VALID.into(), buffer()[..40].into()),
        ("index out of range", VALID.into(), bad_index),
        ("NaN position", VALID.into(), nan),
        (
            "missing buffer file",
            replace("data.bin", "nope.bin"),
            buffer(),
        ),
        (
            "bad base64",
            replace("data.bin", "data:x;base64,!!"),
            buffer(),
        ),
        (
            "cyclic nodes",
            replace(r#""mesh": 0,"#, r#""mesh": 0, "children": [0],"#),
            buffer(),
        ),
        (
            "no such accessor",
            replace(r#""POSITION": 0"#, r#""POSITION": 9"#),
            buffer(),
        ),
        (
            "no scene",
            replace(r#""scenes": [{ "nodes": [0] }],"#, "").replace(r#""scene": 0,"#, ""),
            buffer(),
        ),
        (
            "lines",
            replace(r#""indices": 2,"#, r#""indices": 2, "mode": 1,"#),
            buffer(),
        ),
        (
            "accessor past its view",
            replace(
                r#""componentType": 5123, "count": 3"#,
                r#""componentType": 5123, "count": 300"#,
            ),
            buffer(),
        ),
        (
            "positions past their view",
            replace(
                r#""count": 3, "type": "VEC3", "min""#,
                r#""count": 300, "type": "VEC3", "min""#,
            ),
            buffer(),
        ),
        (
            "view past the buffer",
            replace(
                r#""byteOffset": 72, "byteLength": 6"#,
                r#""byteOffset": 7200, "byteLength": 6"#,
            ),
            buffer(),
        ),
        (
            "index type mismatch",
            replace(r#""componentType": 5123"#, r#""componentType": 5126"#),
            buffer(),
        ),
        (
            "position type mismatch",
            replace(
                r#""count": 3, "type": "VEC3", "min""#,
                r#""count": 3, "type": "VEC2", "min""#,
            ),
            buffer(),
        ),
    ];
    let mut failures = Vec::new();
    for (name, json, bin) in cases {
        let result = std::panic::catch_unwind(|| dir.load(&json, &bin).map(|_| ()));
        match result {
            Ok(Err(e)) => println!("{name}: {e}"),
            Ok(Ok(())) => failures.push(format!("{name}: accepted")),
            Err(_) => failures.push(format!("{name}: panicked")),
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
    assert!(load_gltf(dir.0.join("missing.gltf")).is_err());
}
