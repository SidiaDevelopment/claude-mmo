use std::path::Path;

use glam::Mat4;
use gltf::accessor::DataType;
use gltf::Semantic;

use crate::mesh_data::{MeshData, Vertex};
use crate::ModelError;

/// Deeper node trees than this are refused (a cyclic file would never end).
const MAX_NODE_DEPTH: u32 = 64;

/// Reads a glTF 2.0 file (`.gltf` or `.glb`) into one static mesh.
///
/// Every node of the default scene is merged with its transform applied, and
/// material base colours are multiplied into the vertex colours, so a model is
/// one mesh and one draw. Textures, skins and animations are ignored; ignored
/// textures are logged as a warning.
///
/// Needs no window or graphics device, so it can run on any thread.
/// [`Context::load_model`](crate::Context::load_model) does this and uploads
/// the result.
pub fn load_gltf(path: impl AsRef<Path>) -> Result<MeshData, ModelError> {
    let path = path.as_ref();
    let gltf_error = |source| ModelError::Gltf {
        path: path.to_owned(),
        source,
    };
    let unsupported = |reason: String| ModelError::Unsupported {
        path: path.to_owned(),
        reason,
    };

    let bytes = std::fs::read(path).map_err(|e| gltf_error(gltf::Error::Io(e)))?;
    // The parser indexes out of bounds on some files that refer to accessors
    // that do not exist. A broken model must not take the game down.
    let parsed = std::panic::catch_unwind(|| gltf::Gltf::from_slice(&bytes))
        .map_err(|_| unsupported("the file refers to data it does not contain".into()))?;
    let gltf::Gltf { document, blob } = parsed.map_err(gltf_error)?;
    let buffers = gltf::import_buffers(&document, path.parent(), blob).map_err(gltf_error)?;

    let scene = document
        .default_scene()
        .or_else(|| document.scenes().next())
        .ok_or_else(|| unsupported("the file contains no scene".into()))?;
    let mut mesh = MeshData::default();
    for node in scene.nodes() {
        add_node(&mut mesh, &node, Mat4::IDENTITY, &buffers, 0).map_err(unsupported)?;
    }
    if document.textures().len() > 0 {
        tracing::warn!(path = %path.display(), "textures are not supported and were ignored");
    }
    mesh.validate().map_err(|e| unsupported(e.to_string()))?;
    Ok(mesh)
}

fn add_node(
    out: &mut MeshData,
    node: &gltf::Node<'_>,
    parent: Mat4,
    buffers: &[gltf::buffer::Data],
    depth: u32,
) -> Result<(), String> {
    if depth > MAX_NODE_DEPTH {
        return Err("the node tree is too deep or cyclic".into());
    }
    let transform = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
    if let Some(mesh) = node.mesh() {
        for primitive in mesh.primitives() {
            let part = read_primitive(&primitive, buffers)?;
            out.append(&part.transformed(transform));
        }
    }
    for child in node.children() {
        add_node(out, &child, transform, buffers, depth + 1)?;
    }
    Ok(())
}

fn read_primitive(
    primitive: &gltf::Primitive<'_>,
    buffers: &[gltf::buffer::Data],
) -> Result<MeshData, String> {
    use gltf::accessor::Dimensions::{Scalar, Vec3, Vec4};

    if primitive.mode() != gltf::mesh::Mode::Triangles {
        return Err(format!(
            "primitive mode {:?} (only Triangles is supported)",
            primitive.mode()
        ));
    }
    for (semantic, accessor) in primitive.attributes() {
        let float3 = accessor.data_type() == DataType::F32 && accessor.dimensions() == Vec3;
        let ok = match semantic {
            Semantic::Positions | Semantic::Normals => float3,
            Semantic::Colors(0) => {
                matches!(accessor.dimensions(), Vec3 | Vec4)
                    && matches!(
                        accessor.data_type(),
                        DataType::F32 | DataType::U8 | DataType::U16
                    )
            }
            _ => continue, // Not read.
        };
        if !ok {
            return Err(format!("{semantic:?} has an invalid data type"));
        }
        check_in_bounds(&accessor, buffers)?;
    }
    if let Some(accessor) = primitive.indices() {
        let integer = matches!(
            accessor.data_type(),
            DataType::U8 | DataType::U16 | DataType::U32
        );
        if !integer || accessor.dimensions() != Scalar {
            return Err("the indices have an invalid data type".into());
        }
        check_in_bounds(&accessor, buffers)?;
    }

    let reader = primitive.reader(|buffer| buffers.get(buffer.index()).map(|data| &data[..]));
    let positions: Vec<[f32; 3]> = reader
        .read_positions()
        .ok_or("a primitive has no readable positions")?
        .collect();
    let indices: Vec<u32> = match reader.read_indices() {
        Some(indices) => indices.into_u32().collect(),
        None => (0..positions.len() as u32).collect(),
    };
    let base = primitive
        .material()
        .pbr_metallic_roughness()
        .base_color_factor();
    let colors: Option<Vec<[f32; 4]>> = reader
        .read_colors(0)
        .map(|colors| colors.into_rgba_f32().collect());
    let normals: Option<Vec<[f32; 3]>> = reader.read_normals().map(Iterator::collect);

    let mut mesh = MeshData {
        vertices: positions
            .iter()
            .enumerate()
            .map(|(i, &position)| {
                let color = colors.as_ref().and_then(|c| c.get(i)).unwrap_or(&[1.0; 4]);
                Vertex {
                    position,
                    normal: normals
                        .as_ref()
                        .and_then(|n| n.get(i))
                        .map_or([0.0, 1.0, 0.0], |&n| {
                            glam::Vec3::from(n).normalize_or(glam::Vec3::Y).to_array()
                        }),
                    color: std::array::from_fn(|c| color[c] * base[c]),
                }
            })
            .collect(),
        indices,
    };
    mesh.validate().map_err(|e| e.to_string())?;
    if normals.is_none() {
        mesh = with_flat_normals(&mesh);
    }
    if primitive.material().double_sided() {
        let mut back = mesh.clone();
        for v in &mut back.vertices {
            v.normal = v.normal.map(|c| -c);
        }
        for triangle in back.indices.as_chunks_mut::<3>().0 {
            triangle.swap(1, 2);
        }
        mesh.append(&back);
    }
    Ok(mesh)
}

/// The gltf crate panics or silently returns nothing for accessors that do not
/// fit their data, so everything that is read gets checked first.
fn check_in_bounds(
    accessor: &gltf::Accessor<'_>,
    buffers: &[gltf::buffer::Data],
) -> Result<(), String> {
    let index = accessor.index();
    if accessor.sparse().is_some() {
        return Err(format!(
            "accessor {index} is sparse, which is not supported"
        ));
    }
    let view = accessor
        .view()
        .ok_or_else(|| format!("accessor {index} has no data"))?;
    let stride = view.stride().unwrap_or(accessor.size());
    let end = accessor
        .count()
        .checked_sub(1)
        .and_then(|last| last.checked_mul(stride))
        .and_then(|start| start.checked_add(accessor.size()))
        .and_then(|len| len.checked_add(accessor.offset()));
    let view_end = view.offset().checked_add(view.length());
    let buffer_len = buffers.get(view.buffer().index()).map_or(0, |b| b.len());
    if end.is_none_or(|end| end > view.length()) || view_end.is_none_or(|end| end > buffer_len) {
        return Err(format!("accessor {index} reaches past the end of its data"));
    }
    Ok(())
}

/// The glTF specification asks for flat shading when normals are missing.
/// Expects a validated mesh.
fn with_flat_normals(mesh: &MeshData) -> MeshData {
    let mut flat = MeshData::default();
    for triangle in mesh.indices.as_chunks::<3>().0 {
        let corners = [0, 1, 2].map(|i| mesh.vertices[triangle[i] as usize]);
        flat.push_triangle(corners.map(|v| glam::Vec3::from(v.position)));
        for (new, old) in flat.vertices.iter_mut().rev().zip(corners.iter().rev()) {
            new.color = old.color;
        }
    }
    flat
}
