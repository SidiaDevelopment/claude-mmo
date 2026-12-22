//! What a mesh's surface looks like, in main memory.

use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use crate::ModelError;

/// A picture in main memory: 8 bit RGBA, colours in sRGB, rows from the top.
#[derive(Clone, PartialEq)]
pub struct TextureData {
    size: (u32, u32),
    pixels: Vec<u8>,
}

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
        })
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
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
}

impl Material {
    /// Without holes and layers.
    pub fn new(texture: Arc<TextureData>) -> Self {
        Self {
            texture,
            alpha_cutoff: None,
            layers: Vec::new(),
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
}

/// The triangles of a [`MeshData`](crate::MeshData) that have a texture.
#[derive(Debug, Clone, PartialEq)]
pub struct TexturedPart {
    /// Range in [`MeshData::indices`](crate::MeshData::indices).
    pub indices: Range<u32>,
    pub material: Material,
}
