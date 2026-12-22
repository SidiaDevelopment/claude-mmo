//! Writes a model as a self-contained glTF 2.0 file.

use base64::Engine as _;
use engine::{Color, MeshData, Vec3};
use serde_json::json;

use crate::models::Model;

const FLOAT: u32 = 5126;
const UNSIGNED_INT: u32 = 5125;
const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;

/// One mesh with one primitive and one material per colour, so the colours
/// also show in other glTF viewers.
pub fn to_gltf(name: &str, model: &Model) -> anyhow::Result<String> {
    let mut bin: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    let mut materials = Vec::new();
    let mut primitives = Vec::new();

    for (rgb, mesh) in &model.parts {
        mesh.validate()?;
        let base = accessors.len();
        let (min, max) = mesh.bounds().unwrap_or_default();
        accessors.push(json!({
            "bufferView": base, "componentType": FLOAT, "type": "VEC3",
            "count": mesh.vertices.len(), "min": min.to_array(), "max": max.to_array(),
        }));
        accessors.push(json!({
            "bufferView": base + 1, "componentType": FLOAT, "type": "VEC3",
            "count": mesh.vertices.len(),
        }));
        accessors.push(json!({
            "bufferView": base + 2, "componentType": UNSIGNED_INT, "type": "SCALAR",
            "count": mesh.indices.len(),
        }));
        let floats = |field: fn(&engine::Vertex) -> [f32; 3]| -> Vec<u8> {
            mesh.vertices
                .iter()
                .flat_map(field)
                .flat_map(f32::to_le_bytes)
                .collect()
        };
        let indices = mesh.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        for (bytes, target) in [
            (floats(|v| v.position), ARRAY_BUFFER),
            (floats(|v| v.normal), ARRAY_BUFFER),
            (indices, ELEMENT_ARRAY_BUFFER),
        ] {
            views.push(json!({
                "buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len(), "target": target,
            }));
            bin.extend(bytes);
        }
        primitives.push(json!({
            "attributes": { "POSITION": base, "NORMAL": base + 1 },
            "indices": base + 2,
            "material": materials.len(),
        }));
        materials.push(json!({
            "name": format!("{rgb:06x}"),
            "pbrMetallicRoughness": {
                "baseColorFactor": Color::hex(*rgb).to_array(),
                "metallicFactor": 0.0,
                "roughnessFactor": 1.0,
            },
        }));
    }

    let data = base64::engine::general_purpose::STANDARD.encode(&bin);
    let document = json!({
        "asset": { "version": "2.0", "generator": "assetgen" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "name": name, "mesh": 0 }],
        "meshes": [{ "name": name, "primitives": primitives }],
        "materials": materials,
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{
            "byteLength": bin.len(),
            "uri": format!("data:application/octet-stream;base64,{data}"),
        }],
    });
    Ok(serde_json::to_string_pretty(&document)? + "\n")
}

/// Rebuilds a mesh with one normal per triangle, for a faceted look.
pub fn faceted(mesh: &MeshData) -> MeshData {
    let mut out = MeshData::default();
    for t in mesh.indices.as_chunks::<3>().0 {
        out.push_triangle([0, 1, 2].map(|i| Vec3::from(mesh.vertices[t[i] as usize].position)));
    }
    out
}
