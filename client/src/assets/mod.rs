//! The asset manager: the one way from a path under `assets` to what the
//! client shows and plays.
//!
//! * A model that is drawn as it is comes with [`Assets::model`] or
//!   [`Assets::animated`], as a [`Handle`]: loaded once, shared by all who ask
//!   for the same path, and gone from the graphics card with its last handle.
//! * Whoever makes something of their own from a file (a house without its
//!   glass, the sea from a height picture, sounds that are cut) reads it with a
//!   [`Reader`] from [`Assets::reader`] and keeps the reader beside what was
//!   made: the files it read count as used for as long as it is there.
//!
//! [`Files`] behind both knows where the files are and which are in use, and
//! is the only place that opens one.

mod files;
mod gpu;
mod handle;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use engine::{AnimatedModel, AnimatedModelData, Context, Mesh, ModelError};

pub use files::{decode_png, Files, Reader};
pub use gpu::{load, Gpu, Loading};
pub use handle::Handle;
use handle::Shelf;

/// Cloning is cheap; all clones are the same manager.
#[derive(Clone)]
pub struct Assets(Rc<Inner>);

struct Inner {
    files: Arc<Files>,
    models: Shelf<Mesh>,
    animated: Shelf<AnimatedModel>,
}

impl Assets {
    /// `root`: the folder `assets`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self(Rc::new(Inner {
            files: Files::new(root),
            models: Shelf::default(),
            animated: Shelf::default(),
        }))
    }

    /// For a thread that loads, which makes its own readers.
    pub fn files(&self) -> Arc<Files> {
        self.0.files.clone()
    }

    /// For somebody who makes their own things of files.
    pub fn reader(&self) -> Reader {
        Reader::new(&self.0.files)
    }

    /// A model without a skeleton, on the graphics card. `path`: below `assets`.
    pub fn model(&self, ctx: &Context, path: &str) -> Result<Handle<Mesh>, ModelError> {
        self.0.models.get(path, self.reader(), |reader| {
            ctx.create_mesh(&reader.shape(path)?)
        })
    }

    /// A model with its skeleton and clips, on the graphics card.
    pub fn animated(&self, ctx: &Context, path: &str) -> Result<Handle<AnimatedModel>, ModelError> {
        self.0.animated.get(path, self.reader(), |reader| {
            ctx.create_animated_model(&reader.animated(path)?)
        })
    }

    /// The same for somebody who has read the file already, to make more of it.
    pub fn animated_of(
        &self,
        ctx: &Context,
        path: &str,
        data: &AnimatedModelData,
    ) -> Result<Handle<AnimatedModel>, ModelError> {
        self.0.animated.get(path, self.reader(), |reader| {
            reader.uses(path);
            ctx.create_animated_model(data)
        })
    }

    /// Whether there is such a file.
    pub fn exists(&self, path: &str) -> bool {
        self.reader().exists(path)
    }

    /// Call when a map was left: what only it used is let go of.
    pub fn tidy(&self) {
        self.0.files.forget_unused();
    }

    /// For the log: how much is in use.
    pub fn summary(&self) -> String {
        let (models, animated) = (self.0.models.in_use(), self.0.animated.in_use());
        format!(
            "{} files in use, {} models and {} animated models shared, {} pictures of models kept",
            self.0.files.in_use().len(),
            models.len(),
            animated.len(),
            self.0.files.pictures(),
        )
    }
}
