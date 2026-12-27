//! Loading models with textures, in every way they may be stored.

use std::path::PathBuf;

use engine::{inspect_model, load_animated_gltf, load_gltf, Detail, FindingKind, MeshData};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("engine-tex-{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("textures")).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    /// A model with an external buffer and the given picture and material.
    fn load(&self, image: &str, material: &str) -> MeshData {
        self.write("model.bin", buffer());
        let path = self.write(
            "model.gltf",
            document(image, material, r#""uri": "model.bin","#),
        );
        load_gltf(path).unwrap()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Three positions, two sets of texture coordinates, then `PNG_AT`: a picture.
fn buffer() -> Vec<u8> {
    let mut bytes = Vec::new();
    for f in [
        0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, // positions
        0.0, 1.0, 3.0, 1.0, 0.0, -2.0, // for the texture
        0.1, 0.2, 0.3, 0.4, 0.5, 0.6, // for the light map
    ] {
        bytes.extend(f.to_le_bytes());
    }
    assert_eq!(bytes.len(), PNG_AT);
    bytes.extend(png(png::ColorType::Rgba, 8, &PIXELS));
    bytes
}

const PNG_AT: usize = 84;
/// 2x1 pixels.
const PIXELS: [u8; 8] = [200, 100, 50, 255, 10, 20, 30, 0];

fn png(color: png::ColorType, bits: u8, pixels: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
    encoder.set_color(color);
    encoder.set_depth(png::BitDepth::from_u8(bits).unwrap());
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(pixels).unwrap();
    writer.finish().unwrap();
    bytes
}

fn document(image: &str, material: &str, buffer: &str) -> String {
    let length = self::buffer().len();
    let png_length = length - PNG_AT;
    format!(
        r#"{{
  "asset": {{ "version": "2.0" }},
  "scene": 0, "scenes": [{{ "nodes": [0] }}], "nodes": [{{ "mesh": 0 }}],
  "images": [{{ {image} }}],
  "textures": [{{ "source": 0 }}],
  "materials": [{{ {material} }}],
  "meshes": [{{ "primitives": [{{
    "attributes": {{ "POSITION": 0, "TEXCOORD_0": 1, "TEXCOORD_1": 2 }}, "material": 0
  }}] }}],
  "accessors": [
    {{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0,0,0], "max": [1,1,0] }},
    {{ "bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC2" }},
    {{ "bufferView": 2, "componentType": 5126, "count": 3, "type": "VEC2" }}
  ],
  "bufferViews": [
    {{ "buffer": 0, "byteOffset": 0, "byteLength": 36 }},
    {{ "buffer": 0, "byteOffset": 36, "byteLength": 24 }},
    {{ "buffer": 0, "byteOffset": 60, "byteLength": 24 }},
    {{ "buffer": 0, "byteOffset": {PNG_AT}, "byteLength": {png_length} }}
  ],
  "buffers": [{{ {buffer} "byteLength": {length} }}]
}}"#
    )
}

const PLAIN: &str = r#""pbrMetallicRoughness": {
    "baseColorTexture": { "index": 0 }, "baseColorFactor": [0.5, 1, 1, 1] }"#;

fn check(mesh: &MeshData, pixels: &[u8]) {
    assert_eq!(mesh.textured.len(), 1);
    let part = &mesh.textured[0];
    assert_eq!(part.indices, 0..mesh.indices.len() as u32);
    assert_eq!(part.material.texture.size(), (2, 1));
    assert_eq!(part.material.texture.pixels(), pixels);
    assert_eq!(mesh.vertices[1].uv, [3.0, 1.0], "repeats");
    assert_eq!(mesh.vertices[2].uv, [0.0, -2.0]);
    assert_eq!(mesh.vertices[1].lightmap_uv, [0.3, 0.4]);
    assert_eq!(mesh.vertices[0].color, [0.5, 1.0, 1.0, 1.0]);
}

#[test]
fn a_picture_next_to_the_model() {
    let dir = TempDir::new("external");
    dir.write(
        "textures/oak wood.png",
        png(png::ColorType::Rgba, 8, &PIXELS),
    );
    for uri in [
        "textures/oak%20wood.png",
        "textures/oak wood.png",
        "./textures/oak%20wood.png",
    ] {
        let mesh = dir.load(&format!(r#""uri": "{uri}""#), PLAIN);
        check(&mesh, &PIXELS);
        assert_eq!(mesh.textured[0].material.alpha_cutoff, None);
    }
    let animated = load_animated_gltf(dir.0.join("model.gltf")).unwrap();
    check(&animated.mesh, &PIXELS);
}

#[test]
fn every_kind_of_png() {
    let dir = TempDir::new("kinds");
    let deep: Vec<u8> = PIXELS.iter().flat_map(|c| [*c, 77]).collect();
    for (color, bits, pixels, expected) in [
        (
            png::ColorType::Rgb,
            8,
            &[1, 2, 3, 4, 5, 6][..],
            [1, 2, 3, 255, 4, 5, 6, 255],
        ),
        (
            png::ColorType::Grayscale,
            8,
            &[7, 9][..],
            [7, 7, 7, 255, 9, 9, 9, 255],
        ),
        (
            png::ColorType::GrayscaleAlpha,
            8,
            &[7, 8, 9, 0][..],
            [7, 7, 7, 8, 9, 9, 9, 0],
        ),
        (png::ColorType::Rgba, 16, &deep[..], PIXELS),
    ] {
        dir.write("a.png", png(color, bits, pixels));
        check(&dir.load(r#""uri": "a.png""#, PLAIN), &expected);
    }
}

#[test]
fn a_picture_inside_the_buffer_and_binary_files() {
    let dir = TempDir::new("embedded");
    let image = r#""bufferView": 3, "mimeType": "image/png""#;
    check(&dir.load(image, PLAIN), &PIXELS);

    let (mut json, mut bin) = (document(image, PLAIN, "").into_bytes(), buffer());
    json.resize(json.len().next_multiple_of(4), b' ');
    bin.resize(bin.len().next_multiple_of(4), 0);
    let mut glb = b"glTF".to_vec();
    let number = |n: usize| (n as u32).to_le_bytes();
    glb.extend(number(2));
    glb.extend(number(12 + 8 + json.len() + 8 + bin.len()));
    for (kind, chunk) in [(b"JSON", &json), (b"BIN\0", &bin)] {
        glb.extend(number(chunk.len()));
        glb.extend(kind);
        glb.extend(chunk);
    }
    check(&load_gltf(dir.write("model.glb", glb)).unwrap(), &PIXELS);
}

#[test]
fn holes_and_glowing_pictures() {
    let dir = TempDir::new("mask");
    dir.write("a.png", png(png::ColorType::Rgba, 8, &PIXELS));
    let cutoff = |more: &str| {
        let mesh = dir.load(r#""uri": "a.png""#, &format!("{PLAIN}, {more}"));
        mesh.textured[0].material.alpha_cutoff
    };
    assert_eq!(cutoff(r#""alphaMode": "MASK""#), Some(0.5));
    assert_eq!(
        cutoff(r#""alphaMode": "MASK", "alphaCutoff": 0.25"#),
        Some(0.25)
    );
    assert_eq!(cutoff(r#""alphaMode": "OPAQUE""#), None);

    // Both sides of a leaf have the texture.
    let both = format!(r#"{PLAIN}, "doubleSided": true"#);
    let mesh = dir.load(r#""uri": "a.png""#, &both);
    let ranges: Vec<_> = mesh.textured.iter().map(|p| p.indices.clone()).collect();
    assert_eq!(ranges, [0..3, 3..6]);

    let lamp = r#""emissiveFactor": [1, 1, 0.5], "emissiveTexture": { "index": 0 }"#;
    let mesh = dir.load(r#""uri": "a.png""#, lamp);
    assert_eq!((mesh.textured.len(), mesh.vertices[0].glow), (1, 1.0));
    // The picture is about light, not about what glows.
    let mesh = dir.load(
        r#""uri": "a.png""#,
        &format!(r#"{PLAIN}, "emissiveFactor": [1, 1, 1]"#),
    );
    assert!(mesh.textured.is_empty());
}

#[test]
fn a_broken_picture_leaves_the_plain_colour() {
    let dir = TempDir::new("broken");
    let whole = png(png::ColorType::Rgba, 8, &PIXELS);
    dir.write("half.png", &whole[..whole.len() / 2]);
    dir.write("text.png", "this is not a picture");
    dir.write("empty.png", "");
    dir.write("a.tga", &whole);
    for image in [
        r#""uri": "missing.png""#,
        r#""uri": "textures""#,
        r#""uri": "half.png""#,
        r#""uri": "text.png""#,
        r#""uri": "empty.png""#,
        r#""uri": "a.tga""#,
        r#""uri": "%FF.png""#,
        r#""uri": "https://example.com/a.png""#,
        r#""uri": "data:image/png;base64,!!!""#,
        r#""bufferView": 0, "mimeType": "image/png""#,
    ] {
        let mesh = dir.load(image, PLAIN);
        assert!(mesh.textured.is_empty(), "{image}");
        assert_eq!(mesh.vertices[0].color, [0.5, 1.0, 1.0, 1.0], "{image}");
    }
}

const IMAGE: &str = r#""bufferView": 3, "mimeType": "image/png""#;

#[test]
fn maps_and_factors() {
    let dir = TempDir::new("maps");
    let detail = |material: &str| {
        let mesh = dir.load(IMAGE, material);
        let detail = mesh.textured.first().map(|p| p.material.detail.clone());
        detail.unwrap_or_default()
    };
    let all = detail(
        r#""normalTexture": { "index": 0, "scale": 0.5 }, "pbrMetallicRoughness": {
            "baseColorTexture": { "index": 0 }, "metallicFactor": 0.25, "roughnessFactor": 0.75,
            "metallicRoughnessTexture": { "index": 0 } }"#,
    );
    let normal = all.normal.expect("a normal map");
    assert_eq!((normal.scale, normal.texture.pixels()), (0.5, &PIXELS[..]));
    assert_eq!((all.metallic, all.roughness), (0.25, 0.75));
    assert_eq!(all.metallic_roughness.unwrap().pixels(), PIXELS);

    // No colour texture is needed.
    let bumps = detail(r#""normalTexture": { "index": 0 }"#);
    assert!(bumps.normal.is_some());
    assert_eq!((bumps.metallic, bumps.roughness), (0.0, 1.0), "not given");
    let factors = |metallic: f32, roughness: f32| {
        detail(&format!(
            r#""pbrMetallicRoughness": {{ "metallicFactor": {metallic}, "roughnessFactor": {roughness} }}"#
        ))
    };
    let steel = factors(1.0, 0.3);
    assert_eq!((steel.metallic, steel.roughness), (1.0, 0.3));
    assert_eq!(factors(0.0, 0.5).roughness, 0.5);
}

#[test]
fn without_maps_nothing_shines() {
    let dir = TempDir::new("matte");
    for factors in [
        "",
        r#""metallicFactor": 0,"#,
        r#""metallicFactor": 0, "roughnessFactor": 0.9,"#,
        r#""metallicFactor": 1, "roughnessFactor": 1,"#,
    ] {
        let material = format!(
            r#""pbrMetallicRoughness": {{ {factors} "baseColorTexture": {{ "index": 0 }} }}"#
        );
        let mesh = dir.load(IMAGE, &material);
        assert_eq!(mesh.textured[0].material.detail, Detail::default());
    }
    // Glowing things ignore all light.
    let lamp = r#""emissiveFactor": [1, 1, 1], "emissiveTexture": { "index": 0 },
        "normalTexture": { "index": 0 },
        "pbrMetallicRoughness": { "metallicFactor": 0, "roughnessFactor": 0.2 }"#;
    let mesh = dir.load(IMAGE, lamp);
    assert_eq!(mesh.textured[0].material.detail, Detail::default());
}

#[test]
fn a_map_with_other_coordinates_is_left_out() {
    let dir = TempDir::new("other-set");
    let mesh = dir.load(
        IMAGE,
        r#""normalTexture": { "index": 0, "texCoord": 1 }, "pbrMetallicRoughness": {
            "baseColorTexture": { "index": 0 }, "metallicFactor": 0 }"#,
    );
    assert_eq!(mesh.vertices[1].uv, [3.0, 1.0]);
    assert_eq!(mesh.textured[0].material.detail, Detail::default());
}

#[test]
fn models_can_share_their_pictures() {
    let models = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models");
    let pictures = engine::Pictures::default();
    let load = |name: &str| engine::load_gltf_sharing(models.join(name), &pictures).unwrap();
    let (barrel, bench) = (load("barrel.glb"), load("bench.glb"));
    let of = |mesh: &engine::MeshData| -> Vec<_> {
        let parts = mesh.textured.iter();
        parts.map(|p| p.material.texture.clone()).collect()
    };
    let (barrel, bench) = (of(&barrel), of(&bench));
    let same = |a: &std::sync::Arc<_>| bench.iter().any(|b| std::sync::Arc::ptr_eq(a, b));
    assert!(barrel.iter().any(same), "both are of the same wood");
}

#[test]
fn the_report_names_pictures_that_are_missing_or_of_an_odd_size() {
    let dir = TempDir::new("report");
    dir.write("model.bin", buffer());
    let report = |image: &str| {
        let path = dir.write(
            "model.gltf",
            document(image, PLAIN, r#""uri": "model.bin","#),
        );
        let report = inspect_model(path);
        assert_eq!(
            (report.vertices, report.triangles, report.textures),
            (3, 1, 1)
        );
        assert_eq!(report.joints, 0);
        let findings = report.findings.into_iter();
        findings.map(|f| (f.kind, f.text)).collect::<Vec<_>>()
    };
    // The picture of the tests is 2x1 pixels.
    dir.write(
        "textures/oak wood.png",
        png(png::ColorType::Rgba, 8, &PIXELS),
    );
    let odd = "is 2x1 pixels; both sides should be a multiple of 4.";
    for uri in ["textures/oak%20wood.png", "textures/oak wood.png"] {
        let found = report(&format!(r#""uri": "{uri}""#));
        let text = format!("The texture textures/oak wood.png {odd}");
        assert_eq!(found, [(FindingKind::TextureSize, text)]);
    }
    let inside = report(r#""bufferView": 3, "mimeType": "image/png""#);
    let text = format!("The texture number 0 (inside the model) {odd}");
    assert_eq!(inside, [(FindingKind::TextureSize, text)]);

    let missing = report(r#""uri": "textures/gone.png""#);
    let text = "The texture file textures/gone.png is missing.".to_owned();
    assert_eq!(missing, [(FindingKind::MissingTexture, text)]);
    dir.write("textures/broken.png", b"not a picture");
    let broken = report(r#""uri": "textures/broken.png""#);
    assert_eq!(broken.len(), 1);
    assert_eq!(broken[0].0, FindingKind::MissingTexture);
    assert!(broken[0]
        .1
        .starts_with("The texture file textures/broken.png cannot be read: "));

    // A picture of a usual size: nothing to say.
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, 8, 4);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&[255; 8 * 4 * 4]).unwrap();
    writer.finish().unwrap();
    dir.write("textures/fine.png", bytes);
    assert_eq!(report(r#""uri": "textures/fine.png""#), []);

    let none = inspect_model(dir.0.join("nothing.gltf"));
    assert_eq!(none.findings.len(), 1);
    assert_eq!(none.findings[0].kind, FindingKind::Unreadable);
    assert!(!none.is_clean());
}

#[test]
fn a_model_is_read_from_bytes_and_its_pictures_stay_unread() {
    let dir = TempDir::new("bytes");
    let picture = png(png::ColorType::Rgba, 8, &PIXELS);
    dir.write("textures/oak wood.png", &picture);
    let image = r#""uri": "textures/oak%20wood.png""#;
    let from_files = dir.load(image, PLAIN);

    // The same three files, none of them in a folder.
    let text = document(image, PLAIN, r#""uri": "model.bin","#);
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let beside: engine::Beside = std::sync::Arc::new({
        let asked = asked.clone();
        move |name: &str| {
            asked.lock().unwrap().push(name.to_owned());
            match name {
                "model.bin" => Ok(buffer()),
                "textures/oak wood.png" => Ok(picture.clone()),
                _ => Err(std::io::ErrorKind::NotFound.into()),
            }
        }
    });
    let nowhere = std::path::Path::new("no such folder/model.gltf");
    let pictures = engine::Pictures::default();
    let mesh = engine::load_gltf_from(text.as_bytes(), nowhere, &beside, &pictures).unwrap();
    let texture = mesh.textured[0].material.texture.clone();
    assert!(!texture.is_decoded(), "nobody asked for pixels");
    assert_eq!(texture.size(), (2, 1));
    // The same bytes are the same picture, wherever they are.
    assert_eq!(mesh, from_files);
    assert_eq!(
        *asked.lock().unwrap(),
        ["model.bin", "textures/oak wood.png"]
    );
    check(&mesh, &PIXELS);
    assert_eq!(asked.lock().unwrap().len(), 3, "read again for its pixels");

    let animated = engine::load_animated_gltf_from(text.as_bytes(), nowhere, &beside).unwrap();
    check(&animated.mesh, &PIXELS);
    assert!(
        engine::load_gltf_marks_from(text.as_bytes(), nowhere, &beside)
            .unwrap()
            .is_empty()
    );
    // A file it names that is not there.
    let none: engine::Beside = std::sync::Arc::new(|_| Err(std::io::ErrorKind::NotFound.into()));
    assert!(engine::load_gltf_from(text.as_bytes(), nowhere, &none, &pictures).is_err());
}
