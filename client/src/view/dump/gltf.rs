//! Writes a mesh as glTF: a text file, its numbers in a `.bin` beside it, and
//! pictures as PNG.

use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::sync::Arc;

use anyhow::Context as _;
use engine::{MeshData, TextureData, Vertex};
use serde_json::{json, Value};

use super::Textures;

/// The pictures of one map and their files, relative to the dump's folder.
pub struct Pictures {
    known: Vec<(Arc<TextureData>, String)>,
}

impl Pictures {
    /// Knows the pictures that are copied from the assets.
    pub fn new(textures: &Textures) -> Self {
        let files = Textures::FILES.iter().map(|f| format!("textures/{f}"));
        let known = textures.all().into_iter().cloned().zip(files).collect();
        Self { known }
    }

    /// Writes a picture that the client has painted.
    pub fn add(
        &mut self,
        folder: &Path,
        picture: &Arc<TextureData>,
        name: &str,
    ) -> anyhow::Result<()> {
        let file = format!("textures/{name}.png");
        write_png(&folder.join(&file), picture)?;
        self.known.push((picture.clone(), file));
        Ok(())
    }

    fn file(&self, picture: &Arc<TextureData>) -> Option<&str> {
        let known = self.known.iter();
        let mut known = known.filter(|(p, _)| Arc::ptr_eq(p, picture));
        known.next().map(|(_, file)| file.as_str())
    }
}

fn write_png(path: &Path, picture: &TextureData) -> anyhow::Result<()> {
    let file = File::create(path).with_context(|| format!("writing {}", path.display()))?;
    let (width, height) = picture.size();
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let pixels = picture.pixels().as_chunks::<4>().0.iter();
    let rgb: Vec<u8> = pixels.flat_map(|[r, g, b, _]| [*r, *g, *b]).collect();
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&rgb)?;
    writer.finish()?;
    Ok(())
}

/// Writes `<name>.gltf` and `<name>.bin`. The mesh must be textured all over.
pub fn write(
    folder: &Path,
    name: &str,
    mesh: &MeshData,
    pictures: &Pictures,
) -> anyhow::Result<()> {
    let mut numbers = Numbers::default();
    let (mut primitives, mut materials, mut images) = (Vec::new(), Vec::new(), Vec::new());
    let covered: usize = mesh.textured.iter().map(|p| p.indices.len()).sum();
    anyhow::ensure!(
        covered == mesh.indices.len(),
        "{name}: a part has no texture"
    );
    for (i, part) in mesh.textured.iter().enumerate() {
        let indices = &mesh.indices[part.indices.start as usize..part.indices.end as usize];
        // Only the vertices that this part uses, in their old order.
        let used: BTreeSet<u32> = indices.iter().copied().collect();
        let places: HashMap<u32, u32> = used.iter().copied().zip(0..).collect();
        let vertices: Vec<Vertex> = used.iter().map(|i| mesh.vertices[*i as usize]).collect();
        let vertices = vertices.as_slice();
        let indices: Vec<u32> = indices.iter().map(|i| places[i]).collect();
        primitives.push(json!({
            "attributes": {
                "POSITION": numbers.floats(vertices, |v| v.position, true),
                "NORMAL": numbers.floats(vertices, |v| v.normal, false),
                "COLOR_0": numbers.floats(vertices, |v| v.color, false),
                "TEXCOORD_0": numbers.floats(vertices, |v| v.uv, false),
                "TEXCOORD_1": numbers.floats(vertices, |v| v.lightmap_uv, false),
            },
            "indices": numbers.indices(&indices),
            "material": i,
        }));
        // glTF knows neither layers nor holes without an alpha channel.
        let simple = part.material.layers.is_empty() && part.material.alpha_cutoff.is_none();
        anyhow::ensure!(simple, "{name}: a material that cannot be written");
        let file = pictures.file(&part.material.texture);
        let file = file.with_context(|| format!("{name}: an unknown picture"))?;
        let title = file
            .trim_start_matches("textures/")
            .trim_end_matches(".png");
        materials.push(json!({
            "name": title,
            "pbrMetallicRoughness": {
                "baseColorTexture": { "index": i, "texCoord": 0 },
                "metallicFactor": 0.0,
                "roughnessFactor": 1.0,
            },
        }));
        images.push(json!({ "uri": file }));
    }
    let textures: Vec<Value> = (0..images.len())
        .map(|i| json!({ "source": i, "sampler": 0 }))
        .collect();
    let document = json!({
        "asset": { "version": "2.0", "generator": "mmo-client --dump-layout" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "mesh": 0, "name": name }],
        "meshes": [{ "name": name, "primitives": primitives }],
        "materials": materials,
        "textures": textures,
        "images": images,
        // Repeats in both directions.
        "samplers": [{ "wrapS": 10497, "wrapT": 10497 }],
        "accessors": numbers.accessors,
        "bufferViews": numbers.views,
        "buffers": [{ "uri": format!("{name}.bin"), "byteLength": numbers.bytes.len() }],
    });
    let text = serde_json::to_string_pretty(&document)?;
    super::write(&folder.join(format!("{name}.gltf")), text.as_bytes())?;
    super::write(&folder.join(format!("{name}.bin")), &numbers.bytes)
}

/// The contents of the `.bin` file and what is where in it.
#[derive(Default)]
struct Numbers {
    bytes: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Numbers {
    /// One value of `N` numbers for each vertex. Returns its accessor.
    fn floats<const N: usize>(
        &mut self,
        vertices: &[Vertex],
        value: impl Fn(&Vertex) -> [f32; N],
        with_bounds: bool,
    ) -> usize {
        let start = self.bytes.len();
        let (mut min, mut max) = ([f32::INFINITY; N], [f32::NEG_INFINITY; N]);
        for vertex in vertices {
            for (i, number) in value(vertex).into_iter().enumerate() {
                (min[i], max[i]) = (min[i].min(number), max[i].max(number));
                self.bytes.extend(number.to_le_bytes());
            }
        }
        let kind = format!("VEC{N}");
        let mut accessor = json!({ "componentType": 5126, "count": vertices.len(), "type": kind });
        if with_bounds {
            accessor["min"] = json!(min.to_vec());
            accessor["max"] = json!(max.to_vec());
        }
        self.finish(start, 34962, accessor)
    }

    fn indices(&mut self, indices: &[u32]) -> usize {
        let start = self.bytes.len();
        self.bytes
            .extend(indices.iter().flat_map(|i| i.to_le_bytes()));
        let accessor = json!({ "componentType": 5125, "count": indices.len(), "type": "SCALAR" });
        self.finish(start, 34963, accessor)
    }

    fn finish(&mut self, start: usize, target: u32, mut accessor: Value) -> usize {
        accessor["bufferView"] = json!(self.views.len());
        self.views.push(json!({
            "buffer": 0,
            "byteOffset": start,
            "byteLength": self.bytes.len() - start,
            "target": target,
        }));
        self.accessors.push(accessor);
        self.accessors.len() - 1
    }
}
