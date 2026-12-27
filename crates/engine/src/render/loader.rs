use std::sync::Arc;

use super::grass::{self, Grass, GrassPatch};
use super::mesh::{Mesh, Uploader};
use super::stats::Memory;
use crate::{GrassPlant, GrassStyle, MeshData, ModelError};

/// Copies meshes and grass to the graphics device on any thread, and on several at once:
/// for a game that shows something while it loads. From
/// [`Context::loader`](crate::Context::loader). Cloning is cheap.
#[derive(Clone)]
pub struct Loader {
    uploader: Arc<Uploader>,
    /// Counts the memory of the grass.
    grass: Arc<Memory>,
}

impl Loader {
    pub(super) fn new(uploader: Arc<Uploader>, grass: Arc<Memory>) -> Self {
        Self { uploader, grass }
    }

    /// See [`Context::create_mesh`](crate::Context::create_mesh).
    pub fn create_mesh(&self, data: &MeshData) -> Result<Mesh, ModelError> {
        Mesh::upload(&self.uploader, data, None)
    }

    /// See [`Context::create_grass`](crate::Context::create_grass).
    pub fn create_grass(&self, style: &GrassStyle) -> Result<Grass, ModelError> {
        grass::create_style(&self.grass, self.uploader.device(), style)
    }

    /// See [`Context::create_grass_patch`](crate::Context::create_grass_patch).
    pub fn create_grass_patch(
        &self,
        grass: &Grass,
        plants: &[GrassPlant],
    ) -> Result<GrassPatch, ModelError> {
        grass::create_patch(&self.grass, self.uploader.device(), grass, plants)
    }
}
