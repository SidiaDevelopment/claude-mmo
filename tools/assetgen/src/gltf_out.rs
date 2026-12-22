//! Writes models as self-contained glTF 2.0 files.

use base64::Engine as _;
use engine::{Color, Mat4, MeshData};
use serde_json::{json, Value};

use crate::rig::Figure;
use crate::shape::{Material, Model};

const FLOAT: u32 = 5126;
const UNSIGNED_INT: u32 = 5125;
const UNSIGNED_SHORT: u32 = 5123;
const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;

/// Collects binary data and its descriptions.
#[derive(Default)]
struct Data {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Data {
    /// Adds an accessor over new data and returns its number. `extra`: further
    /// accessor fields; `target`: how the graphics device uses the data.
    fn add(
        &mut self,
        kind: &str,
        component: u32,
        count: usize,
        bytes: impl IntoIterator<Item = u8>,
        target: Option<u32>,
        extra: Value,
    ) -> usize {
        let start = self.bin.len();
        self.bin.extend(bytes);
        let mut view = json!({
            "buffer": 0, "byteOffset": start, "byteLength": self.bin.len() - start,
        });
        if let Some(target) = target {
            view["target"] = target.into();
        }
        let mut accessor = json!({
            "bufferView": self.views.len(), "componentType": component,
            "count": count, "type": kind,
        });
        if let (Value::Object(accessor), Value::Object(extra)) = (&mut accessor, extra) {
            accessor.extend(extra);
        }
        // Everything has to start at a multiple of its component size.
        self.bin.resize(self.bin.len().next_multiple_of(4), 0);
        self.views.push(view);
        self.accessors.push(accessor);
        self.accessors.len() - 1
    }

    fn floats<const N: usize>(
        &mut self,
        kind: &str,
        values: &[[f32; N]],
        target: Option<u32>,
        extra: Value,
    ) -> usize {
        let bytes = values.iter().flatten().flat_map(|f| f.to_le_bytes());
        self.add(kind, FLOAT, values.len(), bytes, target, extra)
    }

    /// Positions, normals and indices as a primitive.
    fn primitive(&mut self, mesh: &MeshData, material: usize) -> anyhow::Result<Value> {
        mesh.validate()?;
        let positions: Vec<_> = mesh.vertices.iter().map(|v| v.position).collect();
        let normals: Vec<_> = mesh.vertices.iter().map(|v| v.normal).collect();
        let (min, max) = mesh.bounds().unwrap_or_default();
        let bounds = json!({ "min": min.to_array(), "max": max.to_array() });
        let position = self.floats("VEC3", &positions, Some(ARRAY_BUFFER), bounds);
        let normal = self.floats("VEC3", &normals, Some(ARRAY_BUFFER), json!({}));
        let indices = self.add(
            "SCALAR",
            UNSIGNED_INT,
            mesh.indices.len(),
            mesh.indices.iter().flat_map(|i| i.to_le_bytes()),
            Some(ELEMENT_ARRAY_BUFFER),
            json!({}),
        );
        Ok(json!({
            "attributes": { "POSITION": position, "NORMAL": normal },
            "indices": indices,
            "material": material,
        }))
    }

    fn document(self, mut rest: Value) -> anyhow::Result<String> {
        let data = base64::engine::general_purpose::STANDARD.encode(&self.bin);
        rest["asset"] = json!({ "version": "2.0", "generator": "assetgen" });
        rest["scene"] = 0.into();
        rest["accessors"] = self.accessors.into();
        rest["bufferViews"] = self.views.into();
        rest["buffers"] = json!([{
            "byteLength": self.bin.len(),
            "uri": format!("data:application/octet-stream;base64,{data}"),
        }]);
        Ok(serde_json::to_string(&rest)? + "\n")
    }
}

fn material_json(material: &Material) -> Value {
    let color = Color::hex(material.rgb).to_array();
    let mut out = json!({
        "name": format!("{:06x}{}", material.rgb, if material.glows { " glow" } else { "" }),
        "pbrMetallicRoughness": {
            "baseColorFactor": color, "metallicFactor": 0.0, "roughnessFactor": 1.0,
        },
    });
    if material.glows {
        out["emissiveFactor"] = json!(color[..3]);
    }
    out
}

/// One mesh with one primitive and one material per colour, so the colours
/// also show in other glTF viewers.
pub fn static_model(name: &str, model: &Model) -> anyhow::Result<String> {
    let mut data = Data::default();
    let mut primitives = Vec::new();
    for (i, (_, mesh)) in model.parts.iter().enumerate() {
        primitives.push(data.primitive(mesh, i)?);
    }
    let materials: Vec<_> = model.parts.iter().map(|(m, _)| material_json(m)).collect();
    data.document(json!({
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "name": name, "mesh": 0 }],
        "meshes": [{ "name": name, "primitives": primitives }],
        "materials": materials,
    }))
}

pub fn animated_model(name: &str, figure: &Figure) -> anyhow::Result<String> {
    let mut data = Data::default();
    let mut primitives = Vec::new();
    for (i, part) in figure.parts.iter().enumerate() {
        let mut primitive = data.primitive(&part.mesh, i)?;
        let count = part.influences.len();
        let joints = part
            .influences
            .iter()
            .flat_map(|i| i.map(|(joint, _)| joint as u16))
            .flat_map(u16::to_le_bytes);
        let joints = data.add(
            "VEC4",
            UNSIGNED_SHORT,
            count,
            joints,
            Some(ARRAY_BUFFER),
            json!({}),
        );
        let weights: Vec<_> = part.influences.iter().map(|i| i.map(|(_, w)| w)).collect();
        let weights = data.floats("VEC4", &weights, Some(ARRAY_BUFFER), json!({}));
        primitive["attributes"]["JOINTS_0"] = joints.into();
        primitive["attributes"]["WEIGHTS_0"] = weights.into();
        primitives.push(primitive);
    }

    // Joint numbers are node numbers; the mesh comes after them.
    let mut nodes = Vec::new();
    for (i, joint) in figure.joints.iter().enumerate() {
        let mut node = json!({
            "name": joint.name,
            "translation": figure.offset(i).to_array(),
            "rotation": joint.turned.to_array(),
        });
        let children: Vec<_> = (0..figure.joints.len())
            .filter(|c| figure.joints[*c].parent == Some(i))
            .collect();
        if !children.is_empty() {
            node["children"] = children.into();
        }
        nodes.push(node);
    }
    let mesh_node = nodes.len();
    nodes.push(json!({ "name": name, "mesh": 0, "skin": 0 }));

    let bind: Vec<[f32; 16]> = figure
        .joints
        .iter()
        .map(|j| Mat4::to_cols_array(&figure.inverse_bind(j)))
        .collect();
    let bind = data.floats("MAT4", &bind, None, json!({}));

    let mut animations = Vec::new();
    for clip in &figure.clips {
        let times: Vec<_> = clip.times.iter().map(|t| [*t]).collect();
        let range = json!({ "min": [0.0], "max": times[times.len() - 1] });
        let input = data.floats("SCALAR", &times, None, range);
        let mut samplers = Vec::new();
        let mut channels = Vec::new();
        let mut channel = |output: usize, node: usize, path: &str| {
            channels.push(json!({
                "sampler": samplers.len(), "target": { "node": node, "path": path },
            }));
            samplers.push(json!({
                "input": input, "output": output, "interpolation": "LINEAR",
            }));
        };
        let root: Vec<_> = clip.keys.iter().map(|(root, _)| root.to_array()).collect();
        channel(
            data.floats("VEC3", &root, None, json!({})),
            0,
            "translation",
        );
        for joint in 0..figure.joints.len() {
            let turns: Vec<_> = clip
                .keys
                .iter()
                .map(|(_, turns)| turns[joint].to_array())
                .collect();
            channel(
                data.floats("VEC4", &turns, None, json!({})),
                joint,
                "rotation",
            );
        }
        animations.push(json!({
            "name": clip.name, "samplers": samplers, "channels": channels,
        }));
    }

    let materials: Vec<_> = figure
        .parts
        .iter()
        .map(|p| material_json(&p.material))
        .collect();
    let joints: Vec<_> = (0..figure.joints.len()).collect();
    data.document(json!({
        "scenes": [{ "nodes": [0, mesh_node] }],
        "nodes": nodes,
        "meshes": [{ "name": name, "primitives": primitives }],
        "skins": [{ "joints": joints, "skeleton": 0, "inverseBindMatrices": bind }],
        "materials": materials,
        "animations": animations,
    }))
}
