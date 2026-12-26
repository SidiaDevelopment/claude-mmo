//! Loading the generated models and files that are broken in various ways.

use std::path::{Path, PathBuf};

use engine::{
    load_animated_gltf, load_gltf, AnimatedModelData, Animator, MeshData, ModelError, PlayMode,
    Vec3,
};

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
        ("bandit.gltf", 1.8..1.9),
        ("merchant.gltf", 1.8..1.95),
        ("wolf.gltf", 0.90..1.0),
        ("boar.gltf", 0.90..1.0),
        ("portal.gltf", 3.0..3.6),
        ("house.gltf", 5.5..6.5),
        ("well.gltf", 2.8..3.1),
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
        let white = mesh.vertices.iter().all(|v| v.color == [1.0; 4]);
        let plain = white && mesh.textured.is_empty();
        assert!(!plain, "{name}: material colours are applied");
    }
}

fn animated(name: &str) -> AnimatedModelData {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/models")
        .join(name);
    load_animated_gltf(&path).unwrap_or_else(|e| panic!("{e}"))
}

const FIGHTERS: [&str; 4] = ["player.gltf", "bandit.gltf", "wolf.gltf", "boar.gltf"];

#[test]
fn animated_models_have_their_clips_and_joints() {
    for name in FIGHTERS {
        let clips: Vec<_> = animated(name).rig.clip_names().map(String::from).collect();
        assert_eq!(clips, ["idle", "walk", "attack", "death"], "{name}");
    }
    for name in ["player.gltf", "bandit.gltf", "merchant.gltf"] {
        let model = animated(name);
        assert!(model.rig.clip_duration("idle").unwrap() > 1.0);
        assert!(model.rig.joint_names().any(|j| j == "hand_r"), "{name}");
        // Facing +Z, right is -X. A held stick (+Y) points forward, +Z down.
        let hand = Animator::new(&model.rig).joint("hand_r").unwrap();
        assert!(hand.w_axis.x < -0.2 && (0.7..0.9).contains(&hand.w_axis.y));
        assert!(hand.transform_vector3(Vec3::Y).abs_diff_eq(Vec3::Z, 1e-4));
        assert!(hand
            .transform_vector3(Vec3::Z)
            .abs_diff_eq(Vec3::NEG_Y, 1e-4));
    }
}

#[test]
fn an_animated_model_rests_in_the_shape_of_the_static_one() {
    for name in FIGHTERS {
        let animated = animated(name);
        let posed = animated.posed(&Animator::new(&animated.rig));
        let fixed = model(name);
        assert_eq!(posed.indices, fixed.indices);
        for (a, b) in posed.vertices.iter().zip(&fixed.vertices) {
            let apart = Vec3::from(a.position).distance(b.position.into());
            assert!(apart < 1e-4, "{name}: {apart}");
        }
    }
}

/// Neither above nor below the ground, not only at the keys but also between
/// them, and no limb stretched out of shape.
#[test]
fn every_clip_stays_on_the_ground_and_in_shape() {
    for name in FIGHTERS.into_iter().chain(["merchant.gltf"]) {
        let model = animated(name);
        let (lo, hi) = model.mesh.bounds().unwrap();
        let size = (hi - lo).length();
        let clips: Vec<_> = model.rig.clip_names().map(String::from).collect();
        for clip in clips {
            let duration = model.rig.clip_duration(&clip).unwrap();
            for step in 0..=50 {
                let mut animator = Animator::new(&model.rig);
                animator.play(&clip, PlayMode::Once, 0.0);
                animator.seek(duration * step as f32 / 50.0);
                let mesh = model.posed(&animator);
                let (lo, hi) = mesh.bounds().unwrap();
                // Running and leaping have moments in the air.
                let above = if ["walk", "attack"].contains(&&*clip) {
                    0.12
                } else {
                    0.03
                };
                assert!(
                    lo.y > -0.02 && lo.y < above,
                    "{name} {clip} {step}: {}",
                    lo.y
                );
                assert!((hi - lo).length() < size * 1.5, "{name} {clip} {step}");
            }
        }
    }
}

#[test]
fn walking_and_standing_repeat_without_a_jump() {
    for name in FIGHTERS {
        let model = animated(name);
        for clip in ["idle", "walk"] {
            let mut animator = Animator::new(&model.rig);
            animator.play(clip, PlayMode::Once, 0.0);
            let first = model.posed(&animator);
            animator.seek(f32::MAX);
            let last = model.posed(&animator);
            for (a, b) in first.vertices.iter().zip(&last.vertices) {
                assert!(Vec3::from(a.position).distance(b.position.into()) < 1e-3);
            }
        }
    }
}

/// The people and the cat of the town (assets/models/townsfolk.toml): they load
/// with shared clip files, have their clips, stay on the ground and loop.
#[test]
fn townsfolk_load_and_their_clips_loop_on_the_ground() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models");
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with("folk_") && name.ends_with(".gltf"))
        .collect();
    assert_eq!(names.len(), 25);
    names.push("mouser.gltf".into());
    for name in names {
        let model = animated(&name);
        assert!(!model.mesh.textured.is_empty(), "{name}");
        let clips: Vec<_> = model.rig.clip_names().map(String::from).collect();
        let cat = name == "mouser.gltf";
        assert_eq!(clips.len(), if cat { 3 } else { 16 }, "{name}: {clips:?}");
        assert!(cat || model.rig.joint_names().any(|j| j == "hand_r"));
        for clip in &clips {
            let duration = model.rig.clip_duration(clip).unwrap();
            let at = |time: f32| {
                let mut animator = Animator::new(&model.rig);
                animator.play(clip, PlayMode::Once, 0.0);
                animator.seek(time);
                model.posed(&animator)
            };
            for step in 0..10 {
                let low = at(duration * step as f32 / 10.0).bounds().unwrap().0.y;
                // Children skip, and their feet dangle from a bench.
                let air = match &**clip {
                    "play" => 0.15,
                    "sit" | "sit_drink" => 0.25,
                    _ => 0.03,
                };
                assert!(low > -0.02 && low < air, "{name} {clip} {step}: {low}");
            }
            for (a, b) in at(0.0).vertices.iter().zip(&at(duration).vertices) {
                let jump = Vec3::from(a.position).distance(b.position.into());
                assert!(jump < 1e-3, "{name} {clip} jumps by {jump}");
            }
        }
    }
    for tool in ["hammer", "axe", "saw", "broom", "fork", "cup", "rod"] {
        assert!(!model(&format!("tool_{tool}.gltf")).textured.is_empty());
    }
    for load in [
        "sack",
        "bread",
        "crate",
        "bucket",
        "firewood",
        "fish",
        "vegetables",
        "coal",
        "laundry",
        "net",
    ] {
        let mesh = model(&format!("load_{load}.gltf"));
        assert!(!mesh.textured.is_empty(), "{load}");
        // As wide as the arms are apart, around the middle between the hands.
        let (lo, hi) = mesh.bounds().unwrap();
        assert!(lo.x < -0.17 && hi.x > 0.17 && hi.x - lo.x < 0.75, "{load}");
        assert!(lo.z > -0.20 && hi.z < 0.25, "{load}: {lo} {hi}");
    }
}

#[test]
fn weapons_have_the_blade_up_and_the_edge_forward() {
    for name in ["sword.gltf", "saber.gltf", "fang_blade.gltf"] {
        let mesh = model(name);
        let (lo, hi) = mesh.bounds().unwrap();
        assert!((0.85..1.0).contains(&hi.y), "{name}: {hi}");
        assert!(
            (-0.18..-0.08).contains(&lo.y),
            "{name}: the grip surrounds the origin"
        );
        assert!(size(&mesh).x < 0.08, "{name} is flat along X");
    }
}

/// Whoever has a skeleton and whatever they hold catch the light like the world:
/// maps, and a direction for them at every vertex.
#[test]
fn people_animals_and_weapons_have_relief() {
    for name in [
        "player.gltf",
        "bandit.gltf",
        "merchant.gltf",
        "folk_smith.gltf",
        "wolf.gltf",
        "boar.gltf",
        "mouser.gltf",
        "sword.gltf",
        "tool_hammer.gltf",
        "load_sack.gltf",
    ] {
        let mesh = model(name);
        let mut details = mesh.textured.iter().map(|part| &part.material.detail);
        assert!(
            details.any(|d| d.normal.is_some() && d.metallic_roughness.is_some()),
            "{name}"
        );
        let along = mesh.vertices.iter().filter(|v| v.tangent != [0.0; 4]);
        // Only glowing eyes and lamps go without.
        assert!(along.count() > mesh.vertices.len() * 9 / 10, "{name}");
    }
}

#[test]
fn a_model_without_a_skeleton_loads_as_animated_too() {
    let model = animated("sword.gltf");
    assert_eq!(model.rig.clip_names().count(), 0);
    let mut animator = Animator::new(&model.rig);
    assert!(!animator.play("idle", PlayMode::Loop, 0.0));
    assert_eq!(
        model.posed(&animator).vertices.len(),
        model.mesh.vertices.len()
    );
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

/// A model with one detail changed for the worse. It is a copy of its own, not
/// one of the game's models: the changes rely on its exact text.
#[test]
fn broken_skeletons_are_errors_not_panics() {
    let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/skeleton.gltf");
    let wolf = std::fs::read_to_string(model).unwrap();
    let dir = TempDir::new("skeleton");
    let unchanged = dir.0.join("unchanged.gltf");
    std::fs::write(&unchanged, &wolf).unwrap();
    load_animated_gltf(&unchanged).expect("the model without a change");
    for (what, from, to) in [
        ("cyclic joints", r#""children":[3]"#, r#""children":[0]"#),
        ("missing joint", r#""joints":[0,1,"#, r#""joints":[99,1,"#),
        (
            "fewer joints than used",
            r#""joints":[0,1,2,3,4,5,6,7,8,9,10,11,"#,
            r#""joints":["#,
        ),
        ("no joint numbers", r#""JOINTS_0""#, r#""JOINTS_1""#),
        (
            "joints of a wrong type",
            r#""JOINTS_0":3"#,
            r#""JOINTS_0":4"#,
        ),
        (
            "weights are not weights",
            r#""WEIGHTS_0":4"#,
            r#""WEIGHTS_0":3"#,
        ),
        (
            "bind matrices are vectors",
            r#""type":"MAT4""#,
            r#""type":"VEC3""#,
        ),
        (
            "too few bind matrices",
            r#""inverseBindMatrices":35"#,
            r#""inverseBindMatrices":0"#,
        ),
        (
            "turned by positions",
            r#""path":"rotation""#,
            r#""path":"scale""#,
        ),
        (
            "clip without a name of its own",
            r#""name":"walk""#,
            r#""name":"idle""#,
        ),
        ("cubic without tangents", r#""LINEAR""#, r#""CUBICSPLINE""#),
    ] {
        assert!(wolf.contains(from), "{what}");
        let path = dir.0.join("model.gltf");
        std::fs::write(&path, wolf.replacen(from, to, 1)).unwrap();
        let error = load_animated_gltf(&path);
        assert!(error.is_err(), "{what} was accepted");
    }
}

#[test]
fn empty_nodes_say_where_things_belong() {
    let dir = TempDir::new("marks");
    std::fs::write(
        dir.0.join("model.gltf"),
        r#"{"asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0, 3]}],
            "nodes": [
                {"name": "pier", "translation": [1, 2, 3], "children": [1, 2]},
                {"name": "lantern", "translation": [0, 4, 0]},
                {"translation": [9, 9, 9]},
                {"name": "eye", "camera": 0}
            ],
            "cameras": [{"type": "perspective", "perspective": {"yfov": 1, "znear": 1}}]}"#,
    )
    .unwrap();
    let mut marks = engine::load_gltf_marks(dir.0.join("model.gltf")).unwrap();
    marks.sort_by(|a, b| a.name.cmp(&b.name));
    let seen: Vec<_> = marks
        .iter()
        .map(|m| (&*m.name, m.position().to_array()))
        .collect();
    assert_eq!(
        seen,
        [("lantern", [1.0, 6.0, 3.0]), ("pier", [1.0, 2.0, 3.0])]
    );

    let models = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models");
    let marks = engine::load_gltf_marks(models.join("boat.gltf")).unwrap();
    for name in ["float_fl", "float_fr", "float_bl", "float_br", "moor"] {
        assert!(marks.iter().any(|m| m.name == name), "{name}");
    }
    assert!(!marks.iter().any(|m| m.name == "boat"), "it has a mesh");
    assert!(engine::load_gltf_marks(models.join("missing.gltf")).is_err());
}

/// What the report says of the models of the game. Change the numbers when
/// the models change; a new kind of finding is worth a look.
#[test]
fn the_games_models_have_nothing_wrong_but_joints_under_clothes() {
    use engine::{inspect_model_sharing, FindingKind, Pictures};
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models");
    let pictures = Pictures::default();
    let mut models = 0;
    let mut joints = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "gltf") {
            continue;
        }
        models += 1;
        let report = inspect_model_sharing(&path, &pictures);
        assert!(report.triangles > 0 && report.bounds.is_some());
        for finding in report.findings {
            // A thigh or a shin that a robe hides moves nothing.
            assert_eq!(
                finding.kind,
                FindingKind::UnusedJoints,
                "{}: {}",
                path.display(),
                finding.text
            );
            joints += 1;
        }
    }
    assert!(models > 400, "{models} models");
    assert!(joints < 30, "{joints} models with joints that move nothing");
}
