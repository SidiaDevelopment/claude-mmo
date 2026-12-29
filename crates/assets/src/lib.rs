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
//!
//! With `--watch` or `MMO_WATCH=1` a file that changes on disk is loaded
//! again: [`Assets::changed`] does that for what is behind a handle, and says
//! what changed to those who made their own things. `ASSETS.md` beside this
//! crate has the rest.

mod files;
mod gpu;
mod handle;
pub mod laps;
#[cfg(test)]
mod testing;
mod watch;

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use anyhow::Context as _;

use engine::{AnimatedModel, AnimatedModelData, Context, Mesh, ModelError};

pub use files::{decode_png, mount, Files, Reader};
pub use gpu::{load, Gpu, Loading, Maker, Progress};
pub use handle::Handle;
use handle::Shelf;
pub use watch::Changed;
use watch::Watch;

/// Cloning is cheap; all clones are the same manager.
#[derive(Clone)]
pub struct Assets(Rc<Inner>);

struct Inner {
    root: PathBuf,
    files: Arc<Files>,
    models: Shelf<Mesh>,
    animated: Shelf<AnimatedModel>,
    /// Looks at the folder, if that is wanted.
    watch: RefCell<Option<Watch>>,
    /// The pictures that the models in use name, as far as somebody asked.
    named: RefCell<HashMap<String, Vec<String>>>,
    /// Pictures that changed and could not be read, until they change again.
    broken: RefCell<BTreeSet<String>>,
}

impl Assets {
    /// `root`: the folder `assets`. It is watched if `MMO_WATCH=1` says so.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let assets = Self(Rc::new(Inner {
            files: Files::new(&root),
            root,
            models: Shelf::default(),
            animated: Shelf::default(),
            watch: RefCell::default(),
            named: RefCell::default(),
            broken: RefCell::default(),
        }));
        if std::env::var_os("MMO_WATCH").is_some_and(|v| v == "1") {
            assets.watch();
        }
        assets
    }

    /// From now on files that change are noticed, see [`Self::changed`].
    pub fn watch(&self) {
        let mut watch = self.0.watch.borrow_mut();
        if watch.is_none() {
            tracing::info!("watching {} for files that change", self.0.root.display());
            *watch = Some(Watch::start(self.0.root.clone()));
        }
    }

    pub fn watching(&self) -> bool {
        self.0.watch.borrow().is_some()
    }

    /// Call in every frame. If files have changed since the last call: loads
    /// again what is behind a handle and was made of them, and returns what
    /// changed, for those who made their own things of files. A file that
    /// cannot be loaded keeps what it was, with a warning in the log, and is
    /// tried again when it next changes. `None` nearly always, and always
    /// unless the assets are watched.
    pub fn changed(&self, ctx: &Context) -> Option<Changed> {
        let mut files = self.0.watch.borrow().as_ref()?.changed();
        if files.is_empty() {
            return None;
        }
        let start = Instant::now();
        let inner = &*self.0;
        // A model is loaded without a picture that cannot be read. Here that
        // would take away the one it has: such a picture counts as not
        // changed, and its models stay as they are until it can be read.
        let mut broken = inner.broken.borrow_mut();
        files.retain(|file| {
            if !file.ends_with(".png") {
                return true;
            }
            let read = self.reader().bytes(file);
            let read = read.and_then(|bytes| decode_png(&bytes));
            match &read {
                Ok(_) => drop(broken.remove(file)),
                Err(error) => {
                    tracing::warn!(
                        "{file} has changed and cannot be read, the old one stays: {error:#}"
                    );
                    broken.insert(file.clone());
                }
            }
            read.is_ok()
        });
        let mut named = inner.named.borrow_mut();
        // A model that changed may name other pictures now.
        named.retain(|model, _| !files.contains(model));
        let in_use: Vec<String> = inner.files.in_use().into_iter().map(|(f, _)| f).collect();
        let mut changed = Changed::of(files, &in_use, &broken, |model| {
            let pictures = named.entry(model.to_owned()).or_insert_with(|| {
                let pictures = engine::model_pictures(inner.root.join(model));
                let below = |file: &PathBuf| watch::below(&inner.root, file);
                pictures.iter().filter_map(below).collect()
            });
            pictures.clone()
        });
        // Before anything is read again: nobody is to get the old pictures.
        inner.files.forget_pictures(|picture| changed.file(picture));
        let stale = |path: &str| changed.stale(path);
        let models = inner.models.reload(&inner.files, stale, |path, reader| {
            ctx.create_mesh(&reader.shape(path)?)
        });
        let figures = inner.animated.reload(&inner.files, stale, |path, reader| {
            ctx.create_animated_model(&reader.animated(path)?)
        });
        changed.set_figures(figures);
        tracing::info!(
            took = ?start.elapsed(),
            "changed: {}; {} models loaded again",
            changed.summary(),
            models + figures
        );
        Some(changed)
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

    /// The same for somebody who has made the model already, on another thread.
    pub fn animated_made(
        &self,
        path: &str,
        model: AnimatedModel,
    ) -> Result<Handle<AnimatedModel>, ModelError> {
        self.0.animated.get(path, self.reader(), |reader| {
            reader.uses(path);
            Ok(model)
        })
    }

    /// The same for a model without a skeleton.
    pub fn model_made(&self, path: &str, model: Mesh) -> Result<Handle<Mesh>, ModelError> {
        self.0.models.get(path, self.reader(), |reader| {
            reader.uses(path);
            Ok(model)
        })
    }

    /// A model without a skeleton that somebody uses already. Loads nothing.
    pub fn model_there(&self, path: &str) -> Option<Handle<Mesh>> {
        self.0.models.there(path)
    }

    /// The same for one with a skeleton.
    pub fn animated_there(&self, path: &str) -> Option<Handle<AnimatedModel>> {
        self.0.animated.there(path)
    }

    /// The paths of the models that are in use, without and with a skeleton: a thread
    /// that makes models for this manager can leave these out.
    pub fn models_there(&self) -> (HashSet<String>, HashSet<String>) {
        let paths = |used: Vec<(String, usize)>| used.into_iter().map(|(path, _)| path).collect();
        (
            paths(self.0.models.in_use()),
            paths(self.0.animated.in_use()),
        )
    }

    /// Writes one file of the assets over another, as a tool would that makes
    /// them: for scripts that try out what [`Self::changed`] does. Never in
    /// the assets of a checkout; a script works on a copy of them.
    pub fn copy(&self, from: &str, to: &str) -> anyhow::Result<()> {
        let root = std::path::absolute(&self.0.root)?;
        let checkout = root
            .parent()
            .filter(|above| above.join("Cargo.toml").exists());
        if let Some(checkout) = checkout {
            anyhow::bail!(
                "{} are the assets of the checkout {}: run the script with --assets on a copy",
                root.display(),
                checkout.display()
            );
        }
        let (from, to) = (root.join(from), root.join(to));
        let bytes =
            std::fs::read(&from).with_context(|| format!("cannot read {}", from.display()))?;
        // Written anew, so that it has the time of now.
        std::fs::write(&to, bytes).with_context(|| format!("cannot write {}", to.display()))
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
