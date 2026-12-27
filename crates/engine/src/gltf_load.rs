use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use glam::{Mat4, Quat};
use gltf::accessor::{DataType, Dimensions};
use gltf::Semantic;

use crate::animation::{
    duplicate_name, Animated, AnimatedModelData, Channel, Clip, Interpolation, Rig, RigNode,
    SkinJoint, SkinVertex, Track, Trs,
};
use crate::mesh_data::{MeshData, Vertex};
use crate::{Detail, Material, ModelError, NormalMap, TextureData};

/// Deeper node trees than this are refused (a cyclic file would never end).
const MAX_NODE_DEPTH: u32 = 64;

type Buffers = [gltf::buffer::Data];

/// Reads a glTF 2.0 file (`.gltf` or `.glb`) into one static mesh.
///
/// Every node of the default scene is merged with its transform applied, and
/// material base colours are multiplied into the vertex colours, so a model is
/// one mesh and one draw. A material with an emissive colour glows: it shows
/// that colour regardless of light and shadow. Animations are ignored: a
/// skinned model appears in the pose it was bound in.
///
/// Buffers and pictures may be embedded or files next to the model. Of a
/// material's textures the base colour is used (for a glowing material the
/// emissive one), with `alphaMode` `MASK` for holes. A texture that cannot be
/// read is left out with a warning. `crates/engine/TEXTURES.md` describes the
/// details for whoever makes models.
///
/// Needs no window or graphics device, so it can run on any thread.
/// [`Context::load_model`](crate::Context::load_model) does this and uploads
/// the result.
pub fn load_gltf(path: impl AsRef<Path>) -> Result<MeshData, ModelError> {
    load_gltf_sharing(path, &Pictures::default())
}

/// Gives the bytes of a file that a model names: a picture, or the numbers
/// of a `.gltf`. The path is from the folder of the model, with `/`.
pub type Beside = Arc<dyn Fn(&str) -> std::io::Result<Vec<u8>> + Send + Sync>;

/// The files beside a model that is itself a file.
fn beside(model: &Path) -> Beside {
    let folder = model.parent().unwrap_or(Path::new("")).to_owned();
    Arc::new(move |name| std::fs::read(folder.join(name)))
}

fn read_model(path: &Path) -> Result<Vec<u8>, ModelError> {
    std::fs::read(path).map_err(|source| ModelError::Gltf {
        path: path.to_owned(),
        source: gltf::Error::Io(source),
    })
}

/// Pictures that several models have in common. Each file is read only once, and
/// is only once in the memory of the graphics device: worth it for a whole village of
/// models that are painted with the same few textures. Clones share the same
/// pictures. They are kept until the last clone is gone.
#[derive(Clone, Default)]
pub struct Pictures(Arc<Mutex<HashMap<PathBuf, Slot>>>);

/// `None` in it if the picture is broken.
type Slot = Arc<OnceLock<Option<Arc<TextureData>>>>;

impl Pictures {
    /// Only one thread reads it; others that want the same one wait for it.
    fn get(
        &self,
        file: PathBuf,
        read: impl FnOnce() -> Option<Arc<TextureData>>,
    ) -> Option<Arc<TextureData>> {
        let slot = {
            let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            known.entry(file).or_default().clone()
        };
        slot.get_or_init(read).clone()
    }

    /// Lets go of the pictures that no model uses any more, so that they are
    /// read again when the next one wants them. Without this call a picture
    /// stays for as long as these `Pictures` do.
    pub fn forget_unused(&self) {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        known.retain(|_, slot| {
            // Somebody is reading it right now, or it is broken: said once.
            let Some(Some(picture)) = slot.get().filter(|_| Arc::strong_count(slot) == 1) else {
                return true;
            };
            Arc::strong_count(picture) > 1
        });
    }

    /// How many pictures are kept.
    pub fn len(&self) -> usize {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The same as [`load_gltf`], with the pictures that were read for other models.
/// Models can be loaded on several threads at once this way.
pub fn load_gltf_sharing(
    path: impl AsRef<Path>,
    pictures: &Pictures,
) -> Result<MeshData, ModelError> {
    let path = path.as_ref();
    load_gltf_from(&read_model(path)?, path, &beside(path), pictures)
}

/// The same as [`load_gltf_sharing`] for a model that is not opened here:
/// `bytes` are those of the `.glb` or `.gltf`, and `beside` gives the files
/// it names. `path` is where the model would be: it names the model in
/// messages, and the settings of its pictures are looked up beside it.
pub fn load_gltf_from(
    bytes: &[u8],
    path: &Path,
    beside: &Beside,
    pictures: &Pictures,
) -> Result<MeshData, ModelError> {
    let file = File {
        shared: pictures.clone(),
        ..File::read(bytes, path, beside)?
    };
    let mut mesh = read_static(&file).map_err(|reason| unsupported(path, reason))?;
    mesh.source = Some(path.into());
    Ok(mesh)
}

fn read_static(file: &File) -> Result<MeshData, String> {
    let mut mesh = MeshData::default();
    file.visit(|node, transform| {
        // By the specification, a skinned mesh ignores its node's transform.
        let transform = match node.skin() {
            Some(_) => Mat4::IDENTITY,
            None => transform,
        };
        for primitive in node.mesh().iter().flat_map(|m| m.primitives()) {
            let part = read_primitive(&primitive, file)?.mesh;
            mesh.append(&part.transformed(transform));
        }
        Ok(())
    })?;
    mesh.validate().map_err(|e| e.to_string())?;
    Ok(mesh)
}

/// A file name as it is written in a glTF file may have `%20` for a space.
fn percent_decoded(uri: &str) -> String {
    let mut bytes = Vec::with_capacity(uri.len());
    let mut rest = uri.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = |b: u8| char::from(b).to_digit(16);
        match (first, tail) {
            (b'%', [high, low, after @ ..]) if hex(*high).is_some() && hex(*low).is_some() => {
                let value = hex(*high).unwrap_or(0) * 16 + hex(*low).unwrap_or(0);
                bytes.push(value as u8);
                rest = after;
            }
            _ => {
                bytes.push(*first);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// What [`inspect_model`](crate::inspect_model) looks at.
pub(crate) struct Facts {
    /// As [`load_gltf`] reads it.
    pub mesh: Result<MeshData, String>,
    /// As [`load_animated_gltf`] reads it, if the file has a skin.
    pub animated: Option<Result<AnimatedModelData, String>>,
    pub pictures: Vec<PictureFact>,
    /// For each vertex with joint weights their sum, as the file has them.
    pub weight_sums: Vec<f32>,
}

pub(crate) struct PictureFact {
    /// As the file calls it.
    pub name: String,
    /// If it is a file of its own.
    pub file: Option<PathBuf>,
    /// Of one that is inside the model, if it can be read.
    pub size: Option<(u32, u32)>,
}

pub(crate) fn facts(path: &Path, pictures: &Pictures) -> Result<Facts, ModelError> {
    let file = File {
        shared: pictures.clone(),
        ..File::open(path)?
    };
    let folder = path.parent().unwrap_or(Path::new(""));
    let picture = |image: gltf::Image<'_>| match image.source() {
        gltf::image::Source::Uri { uri, .. } if !uri.starts_with("data:") => {
            let name = percent_decoded(uri);
            PictureFact {
                file: Some(folder.join(&name)),
                name,
                size: None,
            }
        }
        _ => PictureFact {
            name: match image.name() {
                Some(name) => format!("{name} (inside the model)"),
                None => format!("number {} (inside the model)", image.index()),
            },
            file: None,
            size: file.image(&image).map(|texture| texture.size()),
        },
    };
    let mut weight_sums = Vec::new();
    let primitives = file.document.meshes().flat_map(|m| m.primitives());
    for primitive in primitives {
        let Some(accessor) = primitive.get(&Semantic::Weights(0)) else {
            continue;
        };
        let types = [DataType::F32, DataType::U8, DataType::U16];
        if check(&accessor, &types, &[Dimensions::Vec4], &file.buffers).is_err() {
            continue;
        }
        let reader = primitive.reader(|b| file.buffers.get(b.index()).map(|d| &d[..]));
        let weights = reader.read_weights(0).map(|w| w.into_f32());
        weight_sums.extend(weights.into_iter().flatten().map(|w| w.iter().sum::<f32>()));
    }
    let skinned = file.document.skins().next().is_some();
    Ok(Facts {
        mesh: read_static(&file),
        animated: skinned.then(|| read_animated(&file)),
        pictures: file.document.images().map(picture).collect(),
        weight_sums,
    })
}

/// A named place in a model that has no shape: an empty node.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub name: String,
    /// In the model, with everything that the node hangs on.
    pub transform: Mat4,
}

impl Mark {
    pub fn position(&self) -> glam::Vec3 {
        self.transform.w_axis.truncate()
    }
}

/// The empty nodes of a glTF 2.0 file: where its lamps, ropes and the like belong.
/// Every node with a name and without a mesh or camera is one, also those that only
/// hold others together. In no particular order.
///
/// Needs no window or graphics device.
pub fn load_gltf_marks(path: impl AsRef<Path>) -> Result<Vec<Mark>, ModelError> {
    let path = path.as_ref();
    load_gltf_marks_from(&read_model(path)?, path, &beside(path))
}

/// The same as [`load_gltf_marks`] from bytes; see [`load_gltf_from`].
pub fn load_gltf_marks_from(
    bytes: &[u8],
    path: &Path,
    beside: &Beside,
) -> Result<Vec<Mark>, ModelError> {
    let file = File::read(bytes, path, beside)?;
    let mut marks = Vec::new();
    file.visit(|node, transform| {
        let empty = node.mesh().is_none() && node.camera().is_none();
        if let Some(name) = node.name().filter(|_| empty) {
            let name = name.to_owned();
            marks.push(Mark { name, transform });
        }
        Ok(())
    })
    .map_err(|reason| unsupported(path, reason))?;
    Ok(marks)
}

/// Reads a glTF 2.0 file together with its skeleton and animation clips.
///
/// All three interpolation modes, several skins, and meshes attached to a
/// joint without a skin are supported. Morph targets are ignored, as is
/// everything [`load_gltf`] ignores. A file without animations loads as a
/// model without clips.
///
/// Needs no window or graphics device.
/// [`Context::load_animated_model`](crate::Context::load_animated_model) does
/// this and uploads the result.
pub fn load_animated_gltf(path: impl AsRef<Path>) -> Result<AnimatedModelData, ModelError> {
    let path = path.as_ref();
    load_animated_gltf_from(&read_model(path)?, path, &beside(path))
}

/// The same as [`load_animated_gltf`] from bytes; see [`load_gltf_from`].
pub fn load_animated_gltf_from(
    bytes: &[u8],
    path: &Path,
    beside: &Beside,
) -> Result<AnimatedModelData, ModelError> {
    let file = File::read(bytes, path, beside)?;
    let mut model = read_animated(&file).map_err(|reason| unsupported(path, reason))?;
    model.mesh.source = Some(path.into());
    Ok(model)
}

fn unsupported(path: &Path, reason: String) -> ModelError {
    ModelError::Unsupported {
        path: path.to_owned(),
        reason,
    }
}

struct File {
    path: PathBuf,
    /// The files it names.
    beside: Beside,
    document: gltf::Document,
    buffers: Vec<gltf::buffer::Data>,
    /// Pictures by their number in the file; `None` if they are broken.
    images: RefCell<HashMap<usize, Option<Arc<TextureData>>>>,
    /// Those that are files of their own.
    shared: Pictures,
    warned_of_tangents: Cell<bool>,
}

impl File {
    fn open(path: &Path) -> Result<Self, ModelError> {
        Self::read(&read_model(path)?, path, &beside(path))
    }

    /// `bytes`: of the model. `path`: where it is, or would be.
    fn read(bytes: &[u8], path: &Path, beside: &Beside) -> Result<Self, ModelError> {
        let gltf_error = |source| ModelError::Gltf {
            path: path.to_owned(),
            source,
        };
        // The parser indexes out of bounds on some files that refer to accessors
        // that do not exist. A broken model must not take the game down.
        let parsed = std::panic::catch_unwind(|| gltf::Gltf::from_slice(bytes))
            .map_err(|_| unsupported(path, "the file refers to data it does not contain".into()))?;
        let gltf::Gltf { document, mut blob } = parsed.map_err(gltf_error)?;
        let mut buffers = Vec::new();
        for buffer in document.buffers() {
            let source = buffer.source();
            let data = match source {
                // A file of its own, as a `.gltf` has it.
                gltf::buffer::Source::Uri(uri) if !uri.contains(':') => {
                    let mut data = beside(&percent_decoded(uri))
                        .map_err(|e| gltf_error(gltf::Error::Io(e)))?;
                    data.resize(data.len().next_multiple_of(4), 0);
                    gltf::buffer::Data(data)
                }
                _ => gltf::buffer::Data::from_source_and_blob(source, None, &mut blob)
                    .map_err(gltf_error)?,
            };
            if data.len() < buffer.length() {
                return Err(gltf_error(gltf::Error::BufferLength {
                    buffer: buffer.index(),
                    expected: buffer.length(),
                    actual: data.len(),
                }));
            }
            buffers.push(data);
        }
        Ok(Self {
            path: path.to_owned(),
            beside: beside.clone(),
            document,
            buffers,
            images: RefCell::default(),
            shared: Pictures::default(),
            warned_of_tangents: Cell::default(),
        })
    }

    /// A picture that cannot be read must not cost more than itself: the model
    /// appears without it.
    fn image(&self, image: &gltf::Image<'_>) -> Option<Arc<TextureData>> {
        let mut images = self.images.borrow_mut();
        let entry = images.entry(image.index());
        let texture = entry.or_insert_with(|| {
            let (source, name) = match image.source() {
                gltf::image::Source::Uri { uri, .. } if !uri.starts_with("data:") => {
                    (uri, Some(percent_decoded(uri)))
                }
                _ => ("embedded", None),
            };
            let folder = self.path.parent().unwrap_or(Path::new(""));
            let file = name.as_ref().map(|name| folder.join(name));
            let read = || match self.read_image(image, name.as_deref()) {
                Ok(texture) => Some(Arc::new(texture)),
                Err(reason) => {
                    let model = self.path.display();
                    tracing::warn!(%model, texture = source, reason, "cannot load a texture; drawing without it");
                    None
                }
            };
            match file.clone() {
                Some(file) => self.shared.get(file, read),
                None => read(),
            }
        });
        texture.clone()
    }

    /// `name`: where the picture is from the folder of the model, if it is a
    /// file of its own. Such a picture is not decoded here.
    fn read_image(
        &self,
        image: &gltf::Image<'_>,
        name: Option<&str>,
    ) -> Result<TextureData, String> {
        if let Some(name) = name {
            // Only what the file says it is, by its kind or by its name.
            let known = match image.source() {
                gltf::image::Source::Uri { mime_type, .. } => match mime_type {
                    Some(kind) => ["image/png", "image/jpeg"].contains(&kind),
                    None => {
                        let ending = name.rsplit('.').next();
                        ending.is_some_and(|e| ["png", "jpg", "jpeg"].contains(&e))
                    }
                },
                gltf::image::Source::View { .. } => false,
            };
            if !known || name.contains(':') {
                return Err("neither a PNG nor a JPEG file beside the model".into());
            }
            let folder = self.path.parent().unwrap_or(Path::new(""));
            let bytes = (self.beside)(name).map_err(|e| e.to_string())?;
            let (beside, owned) = (self.beside.clone(), name.to_owned());
            let again = move || beside(&owned);
            return TextureData::of_file(&bytes, &folder.join(name), again)
                .map_err(|e| e.to_string());
        }
        // The gltf crate panics if the picture lies outside of its buffer.
        if let gltf::image::Source::View { view, .. } = image.source() {
            let end = view.offset().checked_add(view.length());
            let available = self
                .buffers
                .get(view.buffer().index())
                .map_or(0, |b| b.len());
            if end.is_none_or(|end| end > available) {
                return Err("the picture reaches past the end of its data".into());
            }
        }
        // Inside the model: the folder is only there because the library
        // wants one.
        let base = Some(Path::new(""));
        let read = std::panic::AssertUnwindSafe(|| {
            gltf::image::Data::from_source(image.source(), base, &self.buffers)
        });
        let data = std::panic::catch_unwind(read)
            .map_err(|_| "the picture cannot be read".to_owned())?
            .map_err(|e| e.to_string())?;
        let (width, height, pixels) = (data.width, data.height, rgba8(&data));
        TextureData::new(width, height, pixels).map_err(|e| e.to_string())
    }

    /// The textures of a primitive and where on them the vertices are. `None`
    /// if a colour is all it has.
    fn surface(&self, primitive: &gltf::Primitive<'_>) -> Option<(Material, Vec<[f32; 2]>)> {
        let material = primitive.material();
        let pbr = material.pbr_metallic_roughness();
        let glows = glows(&material);
        let colors = if glows {
            material.emissive_texture()
        } else {
            pbr.base_color_texture()
        };
        let normal = material.normal_texture().filter(|_| !glows);
        let shine = pbr.metallic_roughness_texture().filter(|_| !glows);
        let sets = [
            colors.as_ref().map(gltf::texture::Info::tex_coord),
            normal
                .as_ref()
                .map(gltf::material::NormalTexture::tex_coord),
            shine.as_ref().map(gltf::texture::Info::tex_coord),
        ];
        let shiny = !glows && shines(pbr.metallic_factor(), pbr.roughness_factor());
        let Some(set) = sets.into_iter().flatten().next() else {
            // The shape is all that these highlights need.
            return shiny.then(|| {
                let material = Material {
                    detail: Detail {
                        roughness: pbr.roughness_factor(),
                        metallic: pbr.metallic_factor(),
                        ..Detail::default()
                    },
                    ..Material::new(TextureData::white())
                };
                (material, Vec::new())
            });
        };
        let uv = match self.texture_coordinates(primitive, set) {
            Ok(Some(uv)) => uv,
            missing => {
                let model = self.path.display();
                let reason = missing
                    .err()
                    .unwrap_or("it has no texture coordinates".into());
                tracing::warn!(%model, reason, "drawing a primitive without its texture");
                return None;
            }
        };
        let alpha_cutoff = (material.alpha_mode() == gltf::material::AlphaMode::Mask).then(|| {
            let alpha = pbr.base_color_factor()[3];
            material.alpha_cutoff().unwrap_or(0.5) / alpha.max(1e-3)
        });
        let map = |own_set: u32, texture: gltf::Texture<'_>| {
            if own_set != set {
                let model = self.path.display();
                tracing::warn!(%model, "a map uses other texture coordinates than the rest of its material; drawing without it");
                return None;
            }
            self.image(&texture.source())
        };
        let normal = normal.and_then(|n| {
            let texture = map(n.tex_coord(), n.texture())?;
            Some(NormalMap {
                texture,
                scale: n.scale(),
            })
        });
        let has_shine = shine.is_some();
        let shine = shine.and_then(|s| map(s.tex_coord(), s.texture()));
        let detail = if normal.is_none() && !has_shine && !shiny {
            Detail::default()
        } else {
            let given = has_shine || !both_missing(&pbr);
            Detail {
                normal,
                roughness: if given { pbr.roughness_factor() } else { 1.0 },
                // Without its map a metallic part would be metal all over.
                metallic: if given && (shine.is_some() || !has_shine) {
                    pbr.metallic_factor()
                } else {
                    0.0
                },
                metallic_roughness: shine,
                height: None,
            }
        };
        let texture = colors.and_then(|info| self.image(&info.texture().source()));
        let texture = match texture {
            Some(texture) => texture,
            None if detail != Detail::default() => TextureData::white(),
            None => return None,
        };
        let material = Material {
            alpha_cutoff,
            detail,
            ..Material::new(texture)
        };
        crate::render::decode_ahead(&material);
        Some((material, uv))
    }

    /// Of [`Vertex::tangent`]; empty if there are none that can be used.
    fn tangents(&self, primitive: &gltf::Primitive<'_>) -> Result<Vec<[f32; 4]>, String> {
        let Some(accessor) = primitive.get(&Semantic::Tangents) else {
            return Ok(Vec::new());
        };
        check(
            &accessor,
            &[DataType::F32],
            &[Dimensions::Vec4],
            &self.buffers,
        )?;
        let reader = primitive.reader(|b| self.buffers.get(b.index()).map(|d| &d[..]));
        let tangents = reader.read_tangents().ok_or("unreadable tangents")?;
        // Zero means that it has to be calculated.
        let usable = |[x, y, z, side]: [f32; 4]| {
            let along = glam::Vec3::new(x, y, z).normalize_or_zero();
            if along == glam::Vec3::ZERO {
                [0.0; 4]
            } else {
                along.extend(if side < 0.0 { -1.0 } else { 1.0 }).to_array()
            }
        };
        Ok(tangents.map(usable).collect())
    }

    /// `None` if the primitive does not have this set.
    fn texture_coordinates(
        &self,
        primitive: &gltf::Primitive<'_>,
        set: u32,
    ) -> Result<Option<Vec<[f32; 2]>>, String> {
        use DataType::{F32, U16, U8};
        let Some(accessor) = primitive.get(&Semantic::TexCoords(set)) else {
            return Ok(None);
        };
        check(
            &accessor,
            &[F32, U8, U16],
            &[Dimensions::Vec2],
            &self.buffers,
        )?;
        let reader = primitive.reader(|b| self.buffers.get(b.index()).map(|d| &d[..]));
        let uv: Vec<[f32; 2]> = reader
            .read_tex_coords(set)
            .ok_or("unreadable texture coordinates")?
            .into_f32()
            .collect();
        if !uv.iter().flatten().all(|c| c.is_finite()) {
            return Err("a texture coordinate is not a finite number".into());
        }
        Ok(Some(uv))
    }

    /// Calls `visit` for every node of the scene, parents first, with the
    /// node's transform in the scene.
    fn visit<'a>(
        &'a self,
        mut visit: impl FnMut(&gltf::Node<'a>, Mat4) -> Result<(), String>,
    ) -> Result<(), String> {
        let scene = self
            .document
            .default_scene()
            .or_else(|| self.document.scenes().next())
            .ok_or("the file contains no scene")?;
        let mut pending: Vec<_> = scene.nodes().map(|n| (n, Mat4::IDENTITY, 0)).collect();
        while let Some((node, parent, depth)) = pending.pop() {
            if depth > MAX_NODE_DEPTH {
                return Err("the node tree is too deep or cyclic".into());
            }
            let transform = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
            visit(&node, transform)?;
            pending.extend(node.children().map(|c| (c, transform, depth + 1)));
        }
        Ok(())
    }
}

fn read_animated(file: &File) -> Result<AnimatedModelData, String> {
    let buffers = &file.buffers;
    // Position in `nodes` by the node's index in the file, and its parent's.
    let mut nodes: Vec<RigNode> = Vec::new();
    let mut index: HashMap<usize, usize> = HashMap::new();
    let mut parents: HashMap<usize, usize> = HashMap::new();
    let mut with_mesh = Vec::new();
    file.visit(|node, _| {
        let (t, r, s) = node.transform().decomposed();
        let new = nodes.len();
        if index.insert(node.index(), new).is_some() {
            return Err("a node has two parents or the node tree is cyclic".into());
        }
        nodes.push(RigNode {
            name: node.name().unwrap_or_default().to_owned(),
            parent: parents.get(&node.index()).copied(),
            rest: Trs {
                translation: t.into(),
                rotation: Quat::from_array(r).normalize(),
                scale: s.into(),
            },
        });
        parents.extend(node.children().map(|c| (c.index(), new)));
        if node.mesh().is_some() {
            with_mesh.push(node.clone());
        }
        Ok(())
    })?;

    let mut palette = Vec::new();
    let mut skins: HashMap<usize, (u16, usize)> = HashMap::new();
    let mut mesh = MeshData::default();
    let mut skin_vertices = Vec::new();
    for node in with_mesh {
        let skin = match node.skin() {
            Some(skin) => Some(match skins.get(&skin.index()) {
                Some(known) => *known,
                None => {
                    let joints = read_skin(&skin, &index, buffers)?;
                    let entry = (palette_index(palette.len())?, joints.len());
                    palette.extend(joints);
                    skins.insert(skin.index(), entry);
                    entry
                }
            }),
            None => None,
        };
        // Without a skin the whole mesh moves with its node.
        let own = palette_index(palette.len())?;
        if skin.is_none() {
            palette.push(SkinJoint {
                node: index[&node.index()],
                inverse_bind: Mat4::IDENTITY,
            });
        }
        for primitive in node.mesh().iter().flat_map(|m| m.primitives()) {
            let part = read_primitive(&primitive, file)?;
            match skin {
                Some((first, count)) => {
                    let influences = read_influences(&primitive, buffers, first, count)?;
                    for source in &part.sources {
                        let influence = influences.get(*source as usize);
                        skin_vertices.push(*influence.ok_or("fewer joint weights than positions")?);
                    }
                }
                None => skin_vertices.extend(part.sources.iter().map(|_| SkinVertex::rigid(own))),
            }
            mesh.append(&part.mesh);
        }
    }
    mesh.validate().map_err(|e| e.to_string())?;
    palette_index(palette.len())?;

    let clips = file
        .document
        .animations()
        .map(|animation| read_clip(&animation, &index, buffers))
        .collect::<Result<Vec<_>, _>>()?;
    let rig = Rig {
        nodes,
        skin: palette,
        clips,
    };
    let duplicate = duplicate_name(rig.clip_names()).or_else(|| duplicate_name(rig.joint_names()));
    if let Some(name) = duplicate {
        return Err(format!("the name {name:?} is used twice"));
    }
    Ok(AnimatedModelData {
        mesh,
        skin: skin_vertices,
        rig: Arc::new(rig),
    })
}

fn palette_index(index: usize) -> Result<u16, String> {
    u16::try_from(index).map_err(|_| "too many joints".into())
}

fn read_skin(
    skin: &gltf::Skin<'_>,
    index: &HashMap<usize, usize>,
    buffers: &Buffers,
) -> Result<Vec<SkinJoint>, String> {
    let mut joints = Vec::new();
    for joint in skin.joints() {
        let node = index.get(&joint.index()).copied();
        joints.push(SkinJoint {
            node: node.ok_or("a joint is not part of the scene")?,
            inverse_bind: Mat4::IDENTITY,
        });
    }
    if let Some(accessor) = skin.inverse_bind_matrices() {
        check(&accessor, &[DataType::F32], &[Dimensions::Mat4], buffers)?;
        let reader = skin.reader(|b| buffers.get(b.index()).map(|d| &d[..]));
        let matrices = reader.read_inverse_bind_matrices().into_iter().flatten();
        let matrices: Vec<_> = matrices.collect();
        if matrices.len() < joints.len() {
            return Err("fewer inverse bind matrices than joints".into());
        }
        for (joint, matrix) in joints.iter_mut().zip(matrices) {
            joint.inverse_bind = Mat4::from_cols_array_2d(&matrix);
            if !joint.inverse_bind.is_finite() {
                return Err("an inverse bind matrix is not finite".into());
            }
        }
    }
    Ok(joints)
}

/// The skin's joint numbers are moved to where its matrices are in the palette.
fn read_influences(
    primitive: &gltf::Primitive<'_>,
    buffers: &Buffers,
    first: u16,
    count: usize,
) -> Result<Vec<SkinVertex>, String> {
    use DataType::{F32, U16, U8};
    let accessor = |semantic| {
        primitive
            .get(&semantic)
            .ok_or("a skinned mesh has no joints or weights")
    };
    let four = [Dimensions::Vec4];
    check(&accessor(Semantic::Joints(0))?, &[U8, U16], &four, buffers)?;
    check(
        &accessor(Semantic::Weights(0))?,
        &[F32, U8, U16],
        &four,
        buffers,
    )?;
    let reader = primitive.reader(|b| buffers.get(b.index()).map(|d| &d[..]));
    let joints = reader.read_joints(0).ok_or("unreadable joints")?.into_u16();
    let weights = reader
        .read_weights(0)
        .ok_or("unreadable weights")?
        .into_f32();
    joints
        .zip(weights)
        .map(|(joints, weights)| {
            let sum: f32 = weights.iter().sum();
            if !(sum.is_finite() && sum > 0.0) || weights.iter().any(|w| *w < 0.0) {
                return Err("a vertex has invalid joint weights".to_owned());
            }
            let mut out = SkinVertex::rigid(first);
            for i in 0..4 {
                out.weights[i] = weights[i] / sum;
                if weights[i] > 0.0 {
                    if usize::from(joints[i]) >= count {
                        return Err("a vertex refers to a joint that does not exist".to_owned());
                    }
                    out.joints[i] = palette_index(usize::from(first) + usize::from(joints[i]))?;
                }
            }
            Ok(out)
        })
        .collect()
}

fn read_clip(
    animation: &gltf::Animation<'_>,
    index: &HashMap<usize, usize>,
    buffers: &Buffers,
) -> Result<Clip, String> {
    use gltf::animation::util::ReadOutputs;
    use gltf::animation::Property;

    let mut channels = Vec::new();
    let mut duration = 0.0f32;
    for channel in animation.channels() {
        let sampler = channel.sampler();
        let Some(node) = index.get(&channel.target().node().index()).copied() else {
            continue; // Not in the scene.
        };
        let (types, dimensions): (&[DataType], _) = match channel.target().property() {
            Property::Translation | Property::Scale => (&[DataType::F32], Dimensions::Vec3),
            Property::Rotation => (
                &[
                    DataType::F32,
                    DataType::I8,
                    DataType::U8,
                    DataType::I16,
                    DataType::U16,
                ],
                Dimensions::Vec4,
            ),
            Property::MorphTargetWeights => continue,
        };
        check(
            &sampler.input(),
            &[DataType::F32],
            &[Dimensions::Scalar],
            buffers,
        )?;
        check(&sampler.output(), types, &[dimensions], buffers)?;
        let reader = channel.reader(|b| buffers.get(b.index()).map(|d| &d[..]));
        let times: Vec<f32> = reader.read_inputs().into_iter().flatten().collect();
        if !times.iter().all(|t| t.is_finite() && *t >= 0.0)
            || !times.windows(2).all(|w| w[0] < w[1])
        {
            return Err("animation times must increase".into());
        }
        duration = duration.max(times.last().copied().unwrap_or(0.0));
        let interpolation = match sampler.interpolation() {
            gltf::animation::Interpolation::Step => Interpolation::Step,
            gltf::animation::Interpolation::Linear => Interpolation::Linear,
            gltf::animation::Interpolation::CubicSpline => Interpolation::Cubic,
        };
        let vectors = |values: Vec<[f32; 3]>| {
            let finite = values.iter().flatten().all(|v| v.is_finite());
            let values = values.into_iter().map(glam::Vec3::from).collect();
            make_track(&times, values, interpolation, finite)
        };
        let channel = match reader.read_outputs().ok_or("unreadable animation values")? {
            ReadOutputs::Translations(v) => Channel::Translation(vectors(v.collect())?),
            ReadOutputs::Scales(v) => Channel::Scale(vectors(v.collect())?),
            ReadOutputs::Rotations(v) => {
                let values: Vec<Quat> = v.into_f32().map(Quat::from_array).collect();
                let finite = values.iter().all(|q| q.is_finite());
                Channel::Rotation(make_track(&times, values, interpolation, finite)?)
            }
            ReadOutputs::MorphTargetWeights(_) => continue,
        };
        channels.push((node, channel));
    }
    Ok(Clip {
        name: animation.name().unwrap_or_default().to_owned(),
        duration,
        channels,
    })
}

fn make_track<T: Animated>(
    times: &[f32],
    values: Vec<T>,
    interpolation: Interpolation,
    finite: bool,
) -> Result<Track<T>, String> {
    let per_key = if interpolation == Interpolation::Cubic {
        3
    } else {
        1
    };
    if times.is_empty() || values.len() != times.len() * per_key || !finite {
        return Err("an animation has missing or invalid values".into());
    }
    Ok(Track {
        times: times.to_vec(),
        values,
        interpolation,
    })
}

struct Part {
    mesh: MeshData,
    /// For every vertex of `mesh`, the number of the vertex in the file it was
    /// made from. They differ when vertices had to be split.
    sources: Vec<u32>,
}

fn glows(material: &gltf::Material<'_>) -> bool {
    material.emissive_factor().iter().any(|c| *c > 0.0)
}

/// Greyscale pictures become grey, 16 bit ones lose their lower half.
fn rgba8(image: &gltf::image::Data) -> Vec<u8> {
    use gltf::image::Format;
    let (channels, bytes) = match image.format {
        Format::R8 => (1, 1),
        Format::R8G8 => (2, 1),
        Format::R8G8B8 => (3, 1),
        Format::R8G8B8A8 => (4, 1),
        Format::R16 => (1, 2),
        Format::R16G16 => (2, 2),
        Format::R16G16B16 => (3, 2),
        Format::R16G16B16A16 => (4, 2),
        Format::R32G32B32FLOAT => (3, 4),
        Format::R32G32B32A32FLOAT => (4, 4),
    };
    crate::import::rgba8(channels, bytes, &image.pixels)
}

/// Whether the factors alone ask for highlights. Exporters write a roughness of
/// 0.9 or 1 for everything that was never thought about; that stays matte. So
/// does metal without any roughness, which is what glTF assumes if a file says
/// nothing.
fn shines(metallic: f32, roughness: f32) -> bool {
    (metallic, roughness) != (1.0, 1.0) && (metallic > 0.0 || roughness < 0.85)
}

/// See [`shines`].
fn both_missing(pbr: &gltf::material::PbrMetallicRoughness<'_>) -> bool {
    (pbr.metallic_factor(), pbr.roughness_factor()) == (1.0, 1.0)
}

fn read_primitive(primitive: &gltf::Primitive<'_>, file: &File) -> Result<Part, String> {
    use DataType::{F32, U16, U32, U8};
    use Dimensions::{Scalar, Vec3, Vec4};

    let buffers = &file.buffers;
    if primitive.mode() != gltf::mesh::Mode::Triangles {
        return Err(format!(
            "primitive mode {:?} (only Triangles is supported)",
            primitive.mode()
        ));
    }
    for (semantic, accessor) in primitive.attributes() {
        match semantic {
            Semantic::Positions | Semantic::Normals => check(&accessor, &[F32], &[Vec3], buffers)?,
            Semantic::Colors(0) => check(&accessor, &[F32, U8, U16], &[Vec3, Vec4], buffers)?,
            _ => {} // Checked where it is read, if at all.
        }
    }
    if let Some(accessor) = primitive.indices() {
        check(&accessor, &[U8, U16, U32], &[Scalar], buffers)?;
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
    let material = primitive.material();
    let base = material.pbr_metallic_roughness().base_color_factor();
    let [er, eg, eb] = material.emissive_factor();
    let glows = glows(&material);
    let colors: Option<Vec<[f32; 4]>> = reader
        .read_colors(0)
        .map(|colors| colors.into_rgba_f32().collect());
    let normals: Option<Vec<[f32; 3]>> = reader.read_normals().map(Iterator::collect);

    let surface = file.surface(primitive);
    let lightmap = file.texture_coordinates(primitive, 1)?;
    let bumpy = surface
        .as_ref()
        .is_some_and(|(material, _)| material.detail.normal.is_some());
    let tangents = if bumpy {
        file.tangents(primitive)?
    } else {
        Vec::new()
    };
    if bumpy && tangents.is_empty() && !file.warned_of_tangents.replace(true) {
        let model = file.path.display();
        tracing::info!(%model, "a normal map without tangents; calculating them");
    }

    let mut part = Part {
        sources: (0..positions.len() as u32).collect(),
        mesh: MeshData {
            vertices: positions
                .iter()
                .enumerate()
                .map(|(i, &position)| {
                    let color = colors.as_ref().and_then(|c| c.get(i)).unwrap_or(&[1.0; 4]);
                    let normal = normals.as_ref().and_then(|n| n.get(i));
                    Vertex {
                        position,
                        normal: normal.map_or([0.0, 1.0, 0.0], |&n| {
                            glam::Vec3::from(n).normalize_or(glam::Vec3::Y).to_array()
                        }),
                        color: if glows {
                            [er, eg, eb, 1.0]
                        } else {
                            std::array::from_fn(|c| color[c] * base[c])
                        },
                        glow: if glows { 1.0 } else { 0.0 },
                        uv: surface
                            .as_ref()
                            .and_then(|(_, uv)| uv.get(i).copied())
                            .unwrap_or_default(),
                        layers: [0.0; 2],
                        tangent: tangents.get(i).copied().unwrap_or_default(),
                        lightmap_uv: lightmap
                            .as_ref()
                            .and_then(|uv| uv.get(i).copied())
                            .unwrap_or_default(),
                    }
                })
                .collect(),
            indices,
            textured: Vec::new(),
            source: None,
        },
    };
    if let Some((material, _)) = surface {
        part.mesh = part.mesh.textured(material);
    }
    part.mesh.validate().map_err(|e| e.to_string())?;
    if normals.is_none() {
        part = with_flat_normals(&part);
    }
    if material.double_sided() {
        let mut back = part.mesh.clone();
        for v in &mut back.vertices {
            v.normal = v.normal.map(|c| -c);
            // Up in the texture stays the same.
            v.tangent[3] = -v.tangent[3];
        }
        for triangle in back.indices.as_chunks_mut::<3>().0 {
            triangle.swap(1, 2);
        }
        part.mesh.append(&back);
        part.sources.extend_from_within(..);
    }
    Ok(part)
}

/// The gltf crate panics or silently returns nothing for accessors of the
/// wrong type or that do not fit their data, so everything that is read gets
/// checked first.
fn check(
    accessor: &gltf::Accessor<'_>,
    types: &[DataType],
    dimensions: &[Dimensions],
    buffers: &Buffers,
) -> Result<(), String> {
    let index = accessor.index();
    if !types.contains(&accessor.data_type()) || !dimensions.contains(&accessor.dimensions()) {
        return Err(format!("accessor {index} has an invalid data type"));
    }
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
fn with_flat_normals(part: &Part) -> Part {
    let old = &part.mesh;
    let mut mesh = MeshData::default();
    for triangle in old.indices.as_chunks::<3>().0 {
        let corners = triangle.map(|i| old.vertices[i as usize]);
        mesh.push_triangle(corners.map(|v| glam::Vec3::from(v.position)));
        for (new, old) in mesh.vertices.iter_mut().rev().zip(corners.iter().rev()) {
            *new = Vertex {
                position: new.position,
                normal: new.normal,
                ..*old
            };
        }
    }
    // The same triangles in the same order.
    mesh.textured.clone_from(&old.textured);
    Part {
        mesh,
        sources: old.indices.clone(),
    }
}

impl Pictures {
    /// Lets go of the pictures whose files have changed, used or not:
    /// `changed` says which. The next model that wants one reads it again;
    /// whoever has the old picture keeps it.
    pub fn forget_changed(&self, changed: impl Fn(&Path) -> bool) {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        known.retain(|file, _| !changed(file));
    }
}
