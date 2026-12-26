//! Looks at a model file and says what is wrong or unusual about it, for
//! whoever makes models. Needs no graphics device.

use std::collections::HashSet;
use std::path::Path;

use glam::Vec3;

use crate::animation::{AnimatedModelData, SkinVertex};
use crate::gltf_load::{facts, Facts, PictureFact};
use crate::{MeshData, Pictures};

/// A model with more triangles is unusual. The largest of the game's own
/// models, a tavern, has 25 000; nine in ten have fewer than 7 000.
pub const MOST_TRIANGLES: usize = 30_000;

/// A texture with a longer side is unusual.
pub const MOST_TEXTURE_SIDE: u32 = 2048;

/// The sides of a texture should be a multiple of this, as compressed
/// textures need it.
pub const TEXTURE_BLOCK: u32 = 4;

/// A model that is larger than this, in metres, was probably made in another
/// unit. The largest of the game's own, a piece of beach, is 130 m long.
pub const MOST_SIZE: f32 = 250.0;

/// And so was one that is smaller: a coin is 3 cm.
pub const LEAST_SIZE: f32 = 0.01;

/// How far the weights of a vertex may be from a sum of 1.
const WEIGHT_TOLERANCE: f32 = 0.01;

/// What [`inspect_model`] found out about a model file.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelReport {
    /// 0 if the mesh cannot be read.
    pub vertices: usize,
    pub triangles: usize,
    /// Smallest and largest corner.
    pub bounds: Option<(Vec3, Vec3)>,
    /// Pictures that the file names, used or not.
    pub textures: usize,
    /// Joints that move vertices; 0 for a model without a skeleton.
    pub joints: usize,
    /// What is wrong or unusual. Empty for a model that is fine.
    pub findings: Vec<Finding>,
}

impl ModelReport {
    pub fn is_clean(&self) -> bool {
        self.findings.is_empty()
    }
}

/// One thing that is wrong or unusual about a model.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub kind: FindingKind,
    /// A short sentence for whoever made the model.
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FindingKind {
    /// The file, its mesh or its skeleton cannot be read.
    Unreadable,
    /// A texture file is not there or is not a picture.
    MissingTexture,
    /// A texture is larger than [`MOST_TEXTURE_SIDE`], or a side of it is not
    /// a multiple of [`TEXTURE_BLOCK`].
    TextureSize,
    /// More than [`MOST_TRIANGLES`].
    ManyTriangles,
    /// Triangles without an area.
    DegenerateTriangles,
    /// Vertices that no triangle uses.
    UnusedVertices,
    /// Joints of a skin that move no vertex.
    UnusedJoints,
    /// Vertices whose joint weights do not add up to 1.
    JointWeights,
    /// The model is far from its origin, or its size is not that of a thing
    /// in metres.
    Bounds,
}

impl FindingKind {
    pub const ALL: [Self; 9] = [
        Self::Unreadable,
        Self::MissingTexture,
        Self::TextureSize,
        Self::ManyTriangles,
        Self::DegenerateTriangles,
        Self::UnusedVertices,
        Self::UnusedJoints,
        Self::JointWeights,
        Self::Bounds,
    ];
}

fn finding(kind: FindingKind, text: String) -> Finding {
    Finding { kind, text }
}

/// Reads a glTF file as [`load_gltf`](crate::load_gltf) and
/// [`load_animated_gltf`](crate::load_animated_gltf) do and lists what is
/// wrong or unusual about it. A file that cannot be read at all is a finding
/// too.
pub fn inspect_model(path: impl AsRef<Path>) -> ModelReport {
    inspect_model_sharing(path, &Pictures::default())
}

/// The same, with the pictures that were read for other models: much faster
/// for a whole folder.
pub fn inspect_model_sharing(path: impl AsRef<Path>, pictures: &Pictures) -> ModelReport {
    let mut report = ModelReport {
        vertices: 0,
        triangles: 0,
        bounds: None,
        textures: 0,
        joints: 0,
        findings: Vec::new(),
    };
    let unreadable = |reason: String| finding(FindingKind::Unreadable, reason);
    let Facts {
        mesh,
        animated,
        pictures,
        weight_sums,
    } = match facts(path.as_ref(), pictures) {
        Ok(facts) => facts,
        Err(error) => {
            report.findings.push(unreadable(format!("{error}.")));
            return report;
        }
    };
    report.textures = pictures.len();
    report
        .findings
        .extend(pictures.iter().flat_map(inspect_picture));
    match mesh {
        Ok(mesh) => {
            report.vertices = mesh.vertices.len();
            report.triangles = mesh.indices.len() / 3;
            report.bounds = mesh.bounds();
            report.findings.extend(inspect_mesh(&mesh));
        }
        Err(reason) => {
            let text = format!("The mesh cannot be read: {reason}.");
            report.findings.push(unreadable(text));
        }
    }
    match animated {
        Some(Ok(model)) => {
            let (used, findings) = inspect_skin(&model);
            report.joints = used;
            report.findings.extend(findings);
        }
        Some(Err(reason)) => {
            let text = format!("The skeleton cannot be read: {reason}.");
            report.findings.push(unreadable(text));
        }
        None => {}
    }
    report.findings.extend(inspect_weights(&weight_sums));
    report.findings.sort_by_key(|f| f.kind);
    report
}

fn inspect_picture(picture: &PictureFact) -> Vec<Finding> {
    let name = &picture.name;
    let missing = |text: String| vec![finding(FindingKind::MissingTexture, text)];
    let size = match &picture.file {
        Some(file) if !file.is_file() => {
            return missing(format!("The texture file {name} is missing."));
        }
        Some(file) => match picture_size(file) {
            Ok(size) => size,
            Err(reason) => {
                return missing(format!("The texture file {name} cannot be read: {reason}."));
            }
        },
        None => match picture.size {
            Some(size) => Some(size),
            None => return missing(format!("The texture {name} cannot be read.")),
        },
    };
    size.map_or(Vec::new(), |size| inspect_texture_size(name, size))
}

/// Of a PNG file, without reading its pixels. `None` for other kinds of files.
fn picture_size(file: &Path) -> Result<Option<(u32, u32)>, String> {
    let is_png = file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"));
    if !is_png {
        return Ok(None);
    }
    let reader = std::fs::File::open(file).map_err(|e| e.to_string())?;
    let decoder = png::Decoder::new(std::io::BufReader::new(reader));
    let reader = decoder.read_info().map_err(|e| e.to_string())?;
    let info = reader.info();
    Ok(Some((info.width, info.height)))
}

/// What is unusual about a texture of this size.
pub fn inspect_texture_size(name: &str, (width, height): (u32, u32)) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut add = |text| findings.push(finding(FindingKind::TextureSize, text));
    if width.max(height) > MOST_TEXTURE_SIDE {
        add(format!(
            "The texture {name} is {width}x{height} pixels; more than {MOST_TEXTURE_SIDE} is rarely worth its memory."
        ));
    }
    if !width.is_multiple_of(TEXTURE_BLOCK) || !height.is_multiple_of(TEXTURE_BLOCK) {
        add(format!(
            "The texture {name} is {width}x{height} pixels; both sides should be a multiple of {TEXTURE_BLOCK}."
        ));
    }
    findings
}

/// What is wrong or unusual about the shape of a mesh: its number of
/// triangles, triangles without an area, vertices that are not used, and where
/// and how large it is.
pub fn inspect_mesh(mesh: &MeshData) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut add = |kind, text| findings.push(finding(kind, text));
    let triangles = mesh.indices.as_chunks::<3>().0;
    if triangles.len() > MOST_TRIANGLES {
        add(
            FindingKind::ManyTriangles,
            format!(
                "The model has {} triangles; more than {MOST_TRIANGLES} is unusual.",
                triangles.len()
            ),
        );
    }
    let place = |i: u32| {
        mesh.vertices
            .get(i as usize)
            .map(|v| Vec3::from(v.position))
    };
    let mut used = vec![false; mesh.vertices.len()];
    let mut empty = 0;
    for triangle in triangles {
        for index in triangle {
            if let Some(used) = used.get_mut(*index as usize) {
                *used = true;
            }
        }
        let [Some(a), Some(b), Some(c)] = triangle.map(place) else {
            continue;
        };
        // Two corners at one place, or all three in a line.
        if (b - a).cross(c - a).length_squared() == 0.0 {
            empty += 1;
        }
    }
    if empty > 0 {
        let text = match empty {
            1 => "1 triangle has no area.".to_owned(),
            n => format!("{n} triangles have no area."),
        };
        add(FindingKind::DegenerateTriangles, text);
    }
    let unused = used.iter().filter(|used| !**used).count();
    if unused > 0 {
        let text = match unused {
            1 => "1 vertex is not used by any triangle.".to_owned(),
            n => format!("{n} vertices are not used by any triangle."),
        };
        add(FindingKind::UnusedVertices, text);
    }
    if let Some(bounds) = mesh.bounds() {
        findings.extend(inspect_bounds(bounds));
    }
    findings
}

/// A model stands on its origin, in metres. Which axis is up cannot be told
/// from the bounds: rocks, bridges and beaches reach far below their origin.
fn inspect_bounds((lo, hi): (Vec3, Vec3)) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut add = |text| findings.push(finding(FindingKind::Bounds, text));
    let size = hi - lo;
    let largest = size.max_element();
    if largest > MOST_SIZE {
        add(format!(
            "The model is {largest:.0} m long; it may be in another unit than metres."
        ));
    } else if largest < LEAST_SIZE {
        add(format!(
            "The model is {:.1} mm long; it may be in another unit than metres.",
            largest * 1000.0
        ));
    }
    // The origin is further from the model than the model is long.
    let reach = largest.max(0.5);
    let away = lo.max(-hi).max(Vec3::ZERO);
    if away.max_element() > reach {
        add(format!(
            "The model lies {:.1} m away from its origin.",
            away.length()
        ));
    }
    findings
}

/// The joints of a skin that move no vertex. Returns how many do.
fn inspect_skin(model: &AnimatedModelData) -> (usize, Vec<Finding>) {
    let rig = &model.rig;
    let parents: HashSet<usize> = rig.nodes.iter().filter_map(|n| n.parent).collect();
    let joints: Vec<(&str, bool)> = (rig.skin.iter())
        .map(|joint| {
            let name = rig.nodes.get(joint.node).map_or("", |n| n.name.as_str());
            (name, !parents.contains(&joint.node))
        })
        .collect();
    inspect_joints(&model.skin, &joints)
}

/// `joints`: the name of each joint that the vertices can refer to, and
/// whether it is the last of its limb. Such a one is there to hold something
/// (a hand its sword) and need not move a vertex.
pub(crate) fn inspect_joints(
    skin: &[SkinVertex],
    joints: &[(&str, bool)],
) -> (usize, Vec<Finding>) {
    let mut used = HashSet::new();
    for vertex in skin {
        for (joint, weight) in vertex.joints.iter().zip(vertex.weights) {
            if weight > 0.0 {
                used.insert(usize::from(*joint));
            }
        }
    }
    let moving = (0..joints.len()).filter(|j| used.contains(j)).count();
    let unused: Vec<&str> = (0..joints.len())
        .filter(|joint| !used.contains(joint) && !joints[*joint].1)
        .map(|joint| joints[joint].0)
        .collect();
    if unused.is_empty() {
        return (moving, Vec::new());
    }
    let shown: Vec<String> = unused.iter().take(5).map(|n| format!("\"{n}\"")).collect();
    let more = match unused.len() - shown.len() {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    let text = match unused.len() {
        1 => format!("The joint {} moves no vertex.", shown[0]),
        n => format!(
            "{n} of {} joints move no vertex: {}{more}.",
            joints.len(),
            shown.join(", ")
        ),
    };
    (moving, vec![finding(FindingKind::UnusedJoints, text)])
}

/// `sums`: of the joint weights of each vertex, as the file has them. The
/// engine divides by them; a tool that does not would bend the model.
pub(crate) fn inspect_weights(sums: &[f32]) -> Vec<Finding> {
    // A sum that is not a number is not fine either.
    let fine = |sum: f32| (sum - 1.0).abs() <= WEIGHT_TOLERANCE;
    let wrong: Vec<f32> = sums.iter().copied().filter(|sum| !fine(*sum)).collect();
    let Some(worst) = wrong
        .iter()
        .copied()
        .max_by(|a, b| (a - 1.0).abs().total_cmp(&(b - 1.0).abs()))
    else {
        return Vec::new();
    };
    let text = match wrong.len() {
        1 => format!("The joint weights of 1 vertex add up to {worst:.2} instead of 1."),
        n => format!(
            "The joint weights of {n} vertices do not add up to 1; the worst add up to {worst:.2}."
        ),
    };
    vec![finding(FindingKind::JointWeights, text)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Vertex;

    fn kinds(findings: &[Finding]) -> Vec<FindingKind> {
        findings.iter().map(|f| f.kind).collect()
    }

    #[test]
    fn the_primitives_are_fine() {
        for mesh in [
            MeshData::cuboid(Vec3::ONE),
            MeshData::tapered_box((1.0, 2.0), (0.5, 0.7), 2.0),
            MeshData::plane(4.0),
        ] {
            assert_eq!(inspect_mesh(&mesh), []);
        }
        // The round ones have a vertex too many where they close.
        for mesh in [MeshData::sphere(1.0, 16), MeshData::cone(0.5, 2.0, 5)] {
            assert_eq!(kinds(&inspect_mesh(&mesh)), [FindingKind::UnusedVertices]);
        }
    }

    #[test]
    fn triangles_without_an_area_are_found() {
        let mut mesh = MeshData::cuboid(Vec3::ONE);
        // Two corners that are the same vertex.
        mesh.indices.extend([0, 0, 1]);
        let findings = inspect_mesh(&mesh);
        assert_eq!(kinds(&findings), [FindingKind::DegenerateTriangles]);
        assert_eq!(findings[0].text, "1 triangle has no area.");
        // Three corners in a line, and two at one place.
        let at = |x: f32| Vertex {
            position: [x, 0.5, 0.0],
            normal: [0.0, 1.0, 0.0],
            ..Default::default()
        };
        let first = mesh.vertices.len() as u32;
        mesh.vertices.extend([at(0.0), at(0.1), at(0.2), at(0.2)]);
        mesh.indices.extend([first, first + 1, first + 2]);
        mesh.indices.extend([first, first + 2, first + 3]);
        let findings = inspect_mesh(&mesh);
        assert_eq!(kinds(&findings), [FindingKind::DegenerateTriangles]);
        assert_eq!(findings[0].text, "3 triangles have no area.");
    }

    #[test]
    fn vertices_that_are_not_used_are_found() {
        let mut mesh = MeshData::cuboid(Vec3::ONE);
        mesh.vertices.push(mesh.vertices[0]);
        let findings = inspect_mesh(&mesh);
        assert_eq!(kinds(&findings), [FindingKind::UnusedVertices]);
        assert_eq!(findings[0].text, "1 vertex is not used by any triangle.");
        mesh.vertices.push(mesh.vertices[0]);
        let text = &inspect_mesh(&mesh)[0].text;
        assert_eq!(text, "2 vertices are not used by any triangle.");
    }

    #[test]
    fn too_many_triangles_are_found() {
        let mut mesh = MeshData::cuboid(Vec3::ONE);
        let cube = mesh.indices.clone();
        while mesh.indices.len() / 3 <= MOST_TRIANGLES {
            mesh.indices.extend_from_slice(&cube);
        }
        let findings = inspect_mesh(&mesh);
        assert_eq!(kinds(&findings), [FindingKind::ManyTriangles]);
        assert!(findings[0]
            .text
            .starts_with("The model has 30012 triangles"));
    }

    #[test]
    fn a_wrong_place_or_size_is_found() {
        let cube = |size: f32, at: Vec3| {
            MeshData::cuboid(Vec3::splat(size)).transformed(glam::Mat4::from_translation(at))
        };
        let text = |mesh: &MeshData| {
            let findings = inspect_mesh(mesh);
            assert_eq!(kinds(&findings), [FindingKind::Bounds], "{findings:?}");
            findings[0].text.clone()
        };
        // In centimetres, or in kilometres.
        assert!(text(&cube(600.0, Vec3::ZERO)).starts_with("The model is 600 m long"));
        assert!(text(&cube(0.004, Vec3::ZERO)).starts_with("The model is 4.0 mm long"));
        // Left where it was in the scene it was made in.
        let away = text(&cube(2.0, Vec3::new(30.0, 0.0, 0.0)));
        assert_eq!(away, "The model lies 29.0 m away from its origin.");
        assert!(text(&cube(2.0, Vec3::new(0.0, 40.0, 0.0))).contains("away from its origin"));
        assert!(text(&cube(2.0, Vec3::new(0.0, -40.0, 0.0))).contains("away from its origin"));
        // Next to its origin, as a part of a larger whole may be.
        assert_eq!(inspect_mesh(&cube(2.0, Vec3::new(2.5, 0.0, 0.0))), []);
        assert_eq!(inspect_mesh(&cube(0.1, Vec3::new(0.4, 0.0, 0.0))), []);
        // Something that reaches into the ground is fine.
        let post = MeshData::cuboid(Vec3::new(0.2, 4.0, 0.2))
            .transformed(glam::Mat4::from_translation(Vec3::NEG_Y * 3.0));
        assert_eq!(inspect_mesh(&post), []);
    }

    #[test]
    fn textures_of_unusual_sizes_are_found() {
        assert_eq!(inspect_texture_size("a.png", (1024, 1024)), []);
        assert_eq!(inspect_texture_size("a.png", (2048, 512)), []);
        assert_eq!(inspect_texture_size("a.png", (300, 100)), []);
        let large = inspect_texture_size("a.png", (4096, 1024));
        assert_eq!(kinds(&large), [FindingKind::TextureSize]);
        assert!(large[0]
            .text
            .starts_with("The texture a.png is 4096x1024 pixels; more than 2048"));
        let odd = inspect_texture_size("a.png", (1024, 1022));
        assert_eq!(kinds(&odd), [FindingKind::TextureSize]);
        assert!(odd[0]
            .text
            .ends_with("both sides should be a multiple of 4."));
        assert_eq!(inspect_texture_size("a.png", (4097, 3)).len(), 2);
    }

    #[test]
    fn joints_that_move_nothing_are_found() {
        let inner = |name| (name, false);
        let names = ["hip", "spine", "head", "tail", "ear"].map(inner);
        let vertex = |joints, weights| SkinVertex { joints, weights };
        let skin = [
            SkinVertex::rigid(0),
            vertex([1, 2, 0, 0], [0.5, 0.5, 0.0, 0.0]),
            // Named, but without any weight.
            vertex([1, 3, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        ];
        let (moving, findings) = inspect_joints(&skin, &names);
        assert_eq!(moving, 3);
        assert_eq!(kinds(&findings), [FindingKind::UnusedJoints]);
        assert_eq!(
            findings[0].text,
            "2 of 5 joints move no vertex: \"tail\", \"ear\"."
        );
        let (moving, findings) = inspect_joints(&skin, &names[..4]);
        assert_eq!(moving, 3);
        assert_eq!(findings[0].text, "The joint \"tail\" moves no vertex.");
        assert_eq!(inspect_joints(&skin, &names[..3]), (3, Vec::new()));
        // The end of a limb may be there to hold something.
        let with_hand = [names[0], names[1], names[2], ("hand", true)];
        assert_eq!(inspect_joints(&skin, &with_hand), (3, Vec::new()));
        // Only the first few are named.
        let many: Vec<String> = (0..10).map(|i| format!("j{i}")).collect();
        let many: Vec<_> = many.iter().map(|name| (name.as_str(), false)).collect();
        let (_, findings) = inspect_joints(&skin[..1], &many);
        assert!(findings[0].text.ends_with("\"j5\" and 4 more."));
    }

    #[test]
    fn weights_that_do_not_add_up_are_found() {
        assert_eq!(inspect_weights(&[1.0, 0.995, 1.004]), []);
        assert_eq!(inspect_weights(&[]), []);
        let one = inspect_weights(&[1.0, 0.8, 1.0]);
        assert_eq!(kinds(&one), [FindingKind::JointWeights]);
        assert_eq!(
            one[0].text,
            "The joint weights of 1 vertex add up to 0.80 instead of 1."
        );
        let more = inspect_weights(&[1.0, 0.8, 1.5, f32::NAN]);
        assert!(more[0].text.starts_with("The joint weights of 3 vertices"));
    }
}
