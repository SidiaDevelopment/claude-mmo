//! Models that are made on one thread for the [`Assets`] of another: only the thread of
//! the window can give out handles.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use assets::{Assets, Files, Handle, Maker, Reader};
use engine::{AnimatedModel, Mesh, ModelError};

/// Each model is made once, and not at all if it was in use when this was begun.
pub struct Stock {
    files: Arc<Files>,
    /// The paths of those that need not be made, without and with a skeleton.
    there: (HashSet<String>, HashSet<String>),
    still: HashMap<String, Mesh>,
    animated: HashMap<String, AnimatedModel>,
}

/// Handles of what was made, so that it stays until others have theirs.
pub struct Shelved {
    _still: Vec<Handle<Mesh>>,
    _animated: Vec<Handle<AnimatedModel>>,
}

impl Stock {
    pub fn beside(assets: &Assets) -> Self {
        Self::new(assets.files(), assets.models_there())
    }

    fn new(files: Arc<Files>, there: (HashSet<String>, HashSet<String>)) -> Self {
        Self {
            files,
            there,
            still: HashMap::new(),
            animated: HashMap::new(),
        }
    }

    /// Somebody else makes this one, with its skeleton, and shelves it before.
    pub fn leave_out(&mut self, path: &str) {
        self.there.1.insert(path.to_owned());
    }

    /// A model without a skeleton.
    pub fn still(&mut self, gpu: &dyn Maker, path: &str) -> Result<(), ModelError> {
        if !self.there.0.contains(path) && !self.still.contains_key(path) {
            let shape = Reader::new(&self.files).shape(path)?;
            self.still.insert(path.to_owned(), gpu.create_mesh(&shape)?);
        }
        Ok(())
    }

    pub fn animated(&mut self, gpu: &dyn Maker, path: &str) -> Result<(), ModelError> {
        if !self.there.1.contains(path) && !self.animated.contains_key(path) {
            let model = Reader::new(&self.files).animated(path)?;
            let model = gpu.create_animated_model(&model)?;
            self.animated.insert(path.to_owned(), model);
        }
        Ok(())
    }

    /// From now on `assets` gives out these. Whoever wants one takes a handle before the
    /// answer is dropped.
    #[must_use]
    pub fn shelve(self, assets: &Assets) -> Shelved {
        let still = self.still.into_iter();
        let still = still.filter_map(|(path, model)| assets.model_made(&path, model).ok());
        let animated = self.animated.into_iter();
        let animated = animated.filter_map(|(path, model)| assets.animated_made(&path, model).ok());
        Shelved {
            _still: still.collect(),
            _animated: animated.collect(),
        }
    }
}

/// Tests have no graphics card: this one refuses everything, and counts.
#[cfg(test)]
#[derive(Default)]
pub struct Refusing(pub std::cell::Cell<usize>);

#[cfg(test)]
impl Refusing {
    fn refuse<T>(&self) -> Result<T, ModelError> {
        self.0.set(self.0.get() + 1);
        Err(ModelError::InvalidMesh("no graphics card".into()))
    }
}

#[cfg(test)]
impl Maker for Refusing {
    fn create_mesh(&self, _: &engine::MeshData) -> Result<Mesh, ModelError> {
        self.refuse()
    }

    fn create_grass(&self, _: &engine::GrassStyle) -> Result<engine::Grass, ModelError> {
        self.refuse()
    }

    fn create_grass_patch(
        &self,
        _: &engine::Grass,
        _: &[engine::GrassPlant],
    ) -> Result<engine::GrassPatch, ModelError> {
        self.refuse()
    }

    fn create_animated_model(
        &self,
        _: &engine::AnimatedModelData,
    ) -> Result<AnimatedModel, ModelError> {
        self.refuse()
    }

    fn for_threads(&self) -> Result<engine::Uploads, ModelError> {
        self.refuse()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing;

    #[test]
    fn what_is_in_use_already_is_not_made() {
        let loot = "models/loot.glb".to_owned();
        let there = (HashSet::from([loot.clone()]), HashSet::new());
        let mut stock = Stock::new(Files::new(testing::assets()), there);
        let gpu = Refusing::default();
        assert!(stock.still(&gpu, &loot).is_ok());
        assert_eq!(gpu.0.get(), 0);
        // With its skeleton it is another one, and so is any other file.
        assert!(stock.still(&gpu, "models/barrel.glb").is_err());
        assert_eq!(gpu.0.get(), 1);
        assert!(stock.animated(&gpu, "models/player.glb").is_err());
        stock.leave_out("models/player.glb");
        assert!(stock.animated(&gpu, "models/player.glb").is_ok());
        assert_eq!(gpu.0.get(), 2);
    }
}
