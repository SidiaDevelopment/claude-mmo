//! What a mesh's surface looks like, in main memory.

use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::path::Path;
use std::sync::{Arc, LazyLock, OnceLock};

use crate::import::TextureImport;
use crate::ModelError;

/// A picture in main memory: 8 bit RGBA, rows from the top. Colours are in sRGB;
/// the maps of a [`Detail`] are plain numbers.
#[derive(Clone)]
pub struct TextureData {
    size: (u32, u32),
    pixels: Vec<u8>,
    import: TextureImport,
    /// See [`content_hash`](Self::content_hash).
    hash: OnceLock<u64>,
}

impl PartialEq for TextureData {
    fn eq(&self, other: &Self) -> bool {
        // Whether the hash is known yet makes no difference.
        self.size == other.size && self.import == other.import && self.pixels == other.pixels
    }
}

/// Also lets two `Arc`s of the same picture be equal without a look at it.
impl Eq for TextureData {}

impl TextureData {
    /// `pixels` holds four bytes for each pixel.
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, ModelError> {
        let expected = u64::from(width) * u64::from(height) * 4;
        if expected == 0 || pixels.len() as u64 != expected {
            return Err(ModelError::InvalidMesh(format!(
                "a texture of {width}x{height} pixels has {} bytes",
                pixels.len()
            )));
        }
        Ok(Self {
            size: (width, height),
            pixels,
            import: TextureImport::default(),
            hash: OnceLock::new(),
        })
    }

    /// The picture of a file as the file wants to be imported: made smaller
    /// if it is too large, and with what it says about the rest. See
    /// [`import::texture`](crate::import::texture).
    pub fn imported(
        width: u32,
        height: u32,
        pixels: Vec<u8>,
        file: &Path,
    ) -> Result<Self, ModelError> {
        let import = crate::import::texture(file);
        let ((width, height), pixels) =
            if import.max_size > 0 && width.max(height) > import.max_size {
                crate::import::shrink((width, height), &pixels, import.max_size)
            } else {
                ((width, height), pixels)
            };
        // The size is done with here; what goes on says how it is shown.
        let import = TextureImport {
            max_size: 0,
            ..import
        };
        Ok(Self::new(width, height, pixels)?.with_import(import))
    }

    /// How the graphics device is to keep and to show it.
    pub fn with_import(mut self, import: TextureImport) -> Self {
        self.import = import;
        self.hash = OnceLock::new();
        self
    }

    pub fn import(&self) -> TextureImport {
        self.import
    }

    /// One white pixel, for a [`Material`] that has only a [`Detail`].
    pub fn white() -> Arc<Self> {
        static WHITE: LazyLock<Arc<TextureData>> = LazyLock::new(|| {
            Arc::new(TextureData {
                size: (1, 1),
                pixels: vec![255; 4],
                import: TextureImport::default(),
                hash: OnceLock::new(),
            })
        });
        WHITE.clone()
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Of the size and all pixels. Calculated once: every mesh asks for it, and
    /// for a large picture it takes about a millisecond.
    pub(crate) fn content_hash(&self) -> u64 {
        *self.hash.get_or_init(|| {
            let mut hasher = DefaultHasher::new();
            (self.size, &self.pixels, self.import).hash(&mut hasher);
            hasher.finish()
        })
    }
}

impl fmt::Debug for TextureData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TextureData({}x{})", self.size.0, self.size.1)
    }
}

/// A textured surface.
#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    /// Multiplied with the vertex colours and the tint. Repeats outside 0..1.
    pub texture: Arc<TextureData>,
    /// `Some`: what has less alpha than this is a hole (leaves, fences).
    /// `None`: alpha is ignored.
    pub alpha_cutoff: Option<f32>,
    /// Up to two more textures on top of the first, for ground: earth over
    /// grass, stones over both. [`Vertex::layers`](crate::Vertex::layers) says
    /// where. Not for materials with holes or models with a skeleton, which
    /// show only the first texture.
    pub layers: Vec<Layer>,
    /// What light does on the first texture.
    pub detail: Detail,
    /// Moves the mesh by the height maps of all layers; for ground that is made
    /// of small enough triangles.
    pub displacement: Option<Displacement>,
    /// `Some`: the second of the [`layers`](Self::layers) is what steep
    /// ground shows. It is laid on from the sides instead of by
    /// [`Vertex::uv`](crate::Vertex::uv), which would stretch it there. The
    /// number is how far the uv of the other textures gets in a metre. The mesh
    /// must not be turned.
    pub cliff: Option<f32>,
}

impl Material {
    /// Matte, without holes and layers.
    pub fn new(texture: Arc<TextureData>) -> Self {
        Self {
            texture,
            alpha_cutoff: None,
            layers: Vec::new(),
            detail: Detail::default(),
            displacement: None,
            cliff: None,
        }
    }
}

/// A texture that covers parts of a [`Material`].
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub texture: Arc<TextureData>,
    /// Factor on [`Vertex::uv`](crate::Vertex::uv) for this texture: 2 shows it
    /// at half the size.
    pub scale: f32,
    /// How much its bright parts are ahead of its dark ones where the layer
    /// begins, from 0 (it fades in evenly) to about 1 (stones end one by one,
    /// and what is below fills their joints first).
    pub relief: f32,
    /// Its `metallic` is not used.
    pub detail: Detail,
}

/// What light does on a surface, apart from its colour. The default is matte
/// and smooth. `crates/engine/TEXTURES.md` describes the pictures.
///
/// Only visible with [`Effects::surface_detail`](crate::Effects::surface_detail).
#[derive(Debug, Clone, PartialEq)]
pub struct Detail {
    /// Bumps that are only seen in the light.
    pub normal: Option<NormalMap>,
    /// From 0 (a mirror) to 1 (matte).
    pub roughness: f32,
    /// 1 for bare metal, else 0.
    pub metallic: f32,
    /// Factors on the two for each place, as glTF has them: green is the
    /// roughness, blue the metallic part.
    pub metallic_roughness: Option<Arc<TextureData>>,
    /// Only used for ground: by [`Layer::relief`] and [`Material::displacement`].
    pub height: Option<HeightMap>,
}

impl Default for Detail {
    fn default() -> Self {
        Self {
            normal: None,
            roughness: 1.0,
            metallic: 0.0,
            metallic_roughness: None,
            height: None,
        }
    }
}

/// Which way a surface faces at each place, in the directions of its texture:
/// red to the right, green up, blue away from it.
#[derive(Debug, Clone, PartialEq)]
pub struct NormalMap {
    pub texture: Arc<TextureData>,
    /// 1 as it is, 0 flat.
    pub scale: f32,
}

/// How high a surface is at each place, in the red channel. White is highest.
#[derive(Debug, Clone, PartialEq)]
pub struct HeightMap {
    pub texture: Arc<TextureData>,
    /// From black to white.
    pub metres: f32,
    /// The height, from 0 to 1, that stays where the mesh is.
    pub level: f32,
}

/// Moves the vertices of a [`Material`] along their normals by its height maps,
/// so that it gets a real outline. Shadows and ambient occlusion follow. For
/// bounds and picking the mesh stays as it was made.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Displacement {
    /// Distance between neighbouring vertices, in the unit of
    /// [`Vertex::uv`](crate::Vertex::uv). Anything finer in the height maps is
    /// left out, or it would flicker.
    pub spacing: f32,
    /// Metres from the camera to where it begins to get less...
    pub fade_start: f32,
    /// ...and from where on the mesh is exactly as it was made.
    pub fade_end: f32,
}

/// The triangles of a [`MeshData`](crate::MeshData) that have a texture.
#[derive(Debug, Clone, PartialEq)]
pub struct TexturedPart {
    /// Range in [`MeshData::indices`](crate::MeshData::indices).
    pub indices: Range<u32>,
    pub material: Material,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_is_of_the_contents() {
        let picture = |w, h, last| TextureData::new(w, h, vec![1, 2, 3, 4, 5, 6, 7, last]).unwrap();
        let one = picture(2, 1, 8);
        assert_eq!(one.content_hash(), picture(2, 1, 8).content_hash());
        assert_ne!(one.content_hash(), picture(2, 1, 9).content_hash());
        assert_ne!(one.content_hash(), picture(1, 2, 8).content_hash());
        // Only one of them knows its hash.
        assert_eq!(one, picture(2, 1, 8));
        assert_ne!(one, picture(2, 1, 9));
    }
}
