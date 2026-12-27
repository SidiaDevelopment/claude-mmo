//! Loading on another thread. It asks the window before it puts something on the
//! graphics card, and waits; the window serves what is asked for a few milliseconds
//! in every frame, and goes on drawing in between. Meshes and their textures are then
//! made by the thread itself, everything else by the window.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::anyhow;
use engine::{
    AnimatedModel, AnimatedModelData, Context, Grass, GrassPatch, GrassPlant, GrassStyle, Mesh,
    MeshData, ModelError, Uploads,
};

type Job = Box<dyn FnOnce(&Context) + Send>;

/// How far something is that takes long.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// What is being made. Empty: nothing was said yet.
    pub what: &'static str,
    /// So many are done, of so many. Both 0: nobody counts.
    pub done: usize,
    pub of: usize,
}

/// Whoever can put something on the graphics card: the [`Context`] on the thread of the
/// window, a [`Gpu`] on a thread that loads. What is built from files takes one of these,
/// so that it can be made on either.
pub trait Maker {
    fn create_mesh(&self, data: &MeshData) -> Result<Mesh, ModelError>;
    fn create_grass(&self, style: &GrassStyle) -> Result<Grass, ModelError>;
    fn create_grass_patch(
        &self,
        grass: &Grass,
        plants: &[GrassPlant],
    ) -> Result<GrassPatch, ModelError>;
    fn create_animated_model(&self, data: &AnimatedModelData) -> Result<AnimatedModel, ModelError>;

    /// What is being made now, for whoever waits for it.
    fn tell(&self, _progress: Progress) {}
}

impl Maker for Context {
    fn create_animated_model(&self, data: &AnimatedModelData) -> Result<AnimatedModel, ModelError> {
        Self::create_animated_model(self, data)
    }

    fn create_mesh(&self, data: &MeshData) -> Result<Mesh, ModelError> {
        Self::create_mesh(self, data)
    }

    fn create_grass(&self, style: &GrassStyle) -> Result<Grass, ModelError> {
        Self::create_grass(self, style)
    }

    fn create_grass_patch(
        &self,
        grass: &Grass,
        plants: &[GrassPlant],
    ) -> Result<GrassPatch, ModelError> {
        Self::create_grass_patch(self, grass, plants)
    }
}

impl Maker for Gpu {
    fn create_animated_model(&self, data: &AnimatedModelData) -> Result<AnimatedModel, ModelError> {
        self.uploads()?.create_animated_model(data)
    }

    fn tell(&self, progress: Progress) {
        *self.told.lock().unwrap_or_else(PoisonError::into_inner) = progress;
    }

    fn create_mesh(&self, data: &MeshData) -> Result<Mesh, ModelError> {
        Self::create_mesh(self, data)
    }

    fn create_grass(&self, style: &GrassStyle) -> Result<Grass, ModelError> {
        Self::create_grass(self, style)
    }

    fn create_grass_patch(
        &self,
        grass: &Grass,
        plants: &[GrassPlant],
    ) -> Result<GrassPatch, ModelError> {
        Self::create_grass_patch(self, grass, plants)
    }
}

/// The graphics card, for a thread that loads.
pub struct Gpu {
    jobs: Sender<Job>,
    told: Arc<Mutex<Progress>>,
}

impl Gpu {
    fn ask<T: Send + 'static>(
        &self,
        job: impl FnOnce(&Context) -> Result<T, ModelError> + Send + 'static,
    ) -> Result<T, ModelError> {
        let (reply, answer) = mpsc::channel();
        let job: Job = Box::new(move |ctx| {
            // Nobody waits any more if the loading was given up.
            let _ = reply.send(job(ctx));
        });
        let gone = || ModelError::InvalidMesh("the window closed while something loaded".into());
        self.jobs.send(job).map_err(|_| gone())?;
        answer.recv().map_err(|_| gone())?
    }

    /// Meshes are made on this thread. Each still waits for its turn in a frame, so that
    /// not all of them come at once, and so that a loading that was given up ends.
    fn uploads(&self) -> Result<Uploads, ModelError> {
        self.ask(|ctx| Ok(ctx.uploads()))
    }

    /// As [`Context::create_mesh`].
    pub fn create_mesh(&self, data: &MeshData) -> Result<Mesh, ModelError> {
        self.uploads()?.create_mesh(data)
    }

    /// As [`Context::create_grass`].
    pub fn create_grass(&self, style: &GrassStyle) -> Result<Grass, ModelError> {
        let style = style.clone();
        self.ask(move |ctx| ctx.create_grass(&style))
    }

    /// As [`Context::create_grass_patch`].
    pub fn create_grass_patch(
        &self,
        grass: &Grass,
        plants: &[GrassPlant],
    ) -> Result<GrassPatch, ModelError> {
        let (grass, plants) = (grass.clone(), plants.to_vec());
        self.ask(move |ctx| ctx.create_grass_patch(&grass, &plants))
    }
}

/// Something that a thread is loading.
///
/// Whoever drops it gives it up: the thread ends when it next asks for something.
pub struct Loading<T> {
    jobs: Receiver<Job>,
    told: Arc<Mutex<Progress>>,
    result: Receiver<anyhow::Result<T>>,
}

/// Starts `work` on a thread of its own.
pub fn load<T: Send + 'static>(
    work: impl FnOnce(&Gpu) -> anyhow::Result<T> + Send + 'static,
) -> Loading<T> {
    let (jobs, asked) = mpsc::channel();
    let (done, result) = mpsc::channel();
    let told = Arc::<Mutex<Progress>>::default();
    let tells = told.clone();
    std::thread::spawn(move || {
        let gpu = Gpu { jobs, told: tells };
        // Nobody waits any more if the client has closed.
        let _ = done.send(work(&gpu));
    });
    Loading {
        jobs: asked,
        told,
        result,
    }
}

impl<T> Loading<T> {
    /// What the thread said last with [`Maker::tell`].
    pub fn progress(&self) -> Progress {
        *self.told.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Does what the thread asks for. Call it in every frame until it returns
    /// the result. `budget`: for how long at most, if the frame has to go on;
    /// `None` waits until everything is loaded.
    pub fn serve(&self, ctx: &Context, budget: Option<Duration>) -> Option<anyhow::Result<T>> {
        let start = Instant::now();
        loop {
            let job = match budget {
                None => self.jobs.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(budget) => self
                    .jobs
                    .recv_timeout(budget.saturating_sub(start.elapsed())),
            };
            match job {
                Ok(job) => job(ctx),
                Err(RecvTimeoutError::Timeout) => return None,
                // The thread is done, and has said what came of it before.
                Err(RecvTimeoutError::Disconnected) => {
                    let result = self.result.recv();
                    let lost = |_| anyhow!("the thread that loaded has ended without a result");
                    return Some(result.unwrap_or_else(|e| Err(lost(e))));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_that_fails_says_why_and_one_that_dies_is_noticed() {
        // Neither asks for anything, so no window is needed to serve them: the
        // channel of the jobs is closed when the thread is done.
        let failing = load::<u32>(|_| Err(anyhow!("no such map")));
        let dying = load::<u32>(|_| panic!("on purpose, in a test"));
        let done = load(|_| Ok(7));
        let wait = |loading: &Loading<u32>| {
            assert!(loading.jobs.recv().is_err(), "nothing is asked for");
            loading.result.recv().ok()
        };
        assert_eq!(wait(&done).unwrap().unwrap(), 7);
        assert_eq!(
            wait(&failing).unwrap().unwrap_err().to_string(),
            "no such map"
        );
        assert!(wait(&dying).is_none());
    }

    #[test]
    fn a_thread_says_how_far_it_is_and_ends_when_nobody_wants_it() {
        let (go, wait) = mpsc::channel::<()>();
        let (ended, end) = mpsc::channel();
        let loading = load::<()>(move |gpu| {
            for done in 0..3 {
                gpu.tell(Progress {
                    what: "Models",
                    done,
                    of: 3,
                });
                wait.recv()?;
            }
            let refused = gpu.create_mesh(&MeshData::default()).is_err();
            ended.send(refused)?;
            Ok(())
        });
        let mut seen = Vec::new();
        while seen.len() < 3 {
            let now = loading.progress();
            if !now.what.is_empty() && seen.last() != Some(&now.done) {
                assert_eq!((now.what, now.of), ("Models", 3));
                seen.push(now.done);
                if seen.len() < 3 {
                    go.send(()).unwrap();
                }
            }
            std::thread::yield_now();
        }
        assert_eq!(seen, [0, 1, 2]);
        drop(loading);
        go.send(()).unwrap();
        assert!(end.recv().unwrap(), "what it asks for then is refused");
    }
}
