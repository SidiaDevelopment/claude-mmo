//! Loading on another thread. It asks the window once for the engine's [`Uploads`], and
//! then puts things on the graphics card by itself while the window goes on drawing.

use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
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

    /// For threads of one's own, which go on after this one is done.
    fn for_threads(&self) -> Result<Uploads, ModelError>;
}

/// On a thread that somebody has given the engine's [`Uploads`].
impl Maker for Uploads {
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

    fn create_animated_model(&self, data: &AnimatedModelData) -> Result<AnimatedModel, ModelError> {
        Self::create_animated_model(self, data)
    }

    fn for_threads(&self) -> Result<Uploads, ModelError> {
        Ok(self.clone())
    }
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

    fn for_threads(&self) -> Result<Uploads, ModelError> {
        Ok(self.uploads())
    }
}

/// The graphics card, for a thread that loads.
pub struct Gpu {
    jobs: Sender<Job>,
    /// Shared with the [`Loading`], as long as somebody has it.
    told: Arc<Mutex<Progress>>,
    /// The window is asked for it once, when something is first made.
    uploads: OnceLock<Uploads>,
}

impl Gpu {
    /// Fails if nobody waits any more for what is loaded, so that the thread ends.
    fn uploads(&self) -> Result<&Uploads, ModelError> {
        let gone = || ModelError::InvalidMesh("the window closed while something loaded".into());
        if Arc::strong_count(&self.told) < 2 {
            return Err(gone());
        }
        if let Some(uploads) = self.uploads.get() {
            return Ok(uploads);
        }
        let (reply, answer) = mpsc::channel();
        let job: Job = Box::new(move |ctx| {
            // Nobody waits any more if the loading was given up.
            let _ = reply.send(ctx.uploads());
        });
        self.jobs.send(job).map_err(|_| gone())?;
        let uploads = answer.recv().map_err(|_| gone())?;
        Ok(self.uploads.get_or_init(|| uploads))
    }
}

impl Maker for Gpu {
    fn create_mesh(&self, data: &MeshData) -> Result<Mesh, ModelError> {
        self.uploads()?.create_mesh(data)
    }

    fn create_grass(&self, style: &GrassStyle) -> Result<Grass, ModelError> {
        self.uploads()?.create_grass(style)
    }

    fn create_grass_patch(
        &self,
        grass: &Grass,
        plants: &[GrassPlant],
    ) -> Result<GrassPatch, ModelError> {
        self.uploads()?.create_grass_patch(grass, plants)
    }

    fn create_animated_model(&self, data: &AnimatedModelData) -> Result<AnimatedModel, ModelError> {
        self.uploads()?.create_animated_model(data)
    }

    fn for_threads(&self) -> Result<Uploads, ModelError> {
        self.uploads().cloned()
    }

    fn tell(&self, progress: Progress) {
        *self.told.lock().unwrap_or_else(PoisonError::into_inner) = progress;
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
        let gpu = Gpu {
            jobs,
            told: tells,
            uploads: OnceLock::new(),
        };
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
    /// the result. `budget`: for how long at most, if the frame has to go on; it is
    /// back at once if nothing is asked for. `None` waits until everything is loaded.
    pub fn serve(&self, ctx: &Context, budget: Option<Duration>) -> Option<anyhow::Result<T>> {
        let start = Instant::now();
        loop {
            let job = match budget {
                None => self.jobs.recv().map_err(|_| TryRecvError::Disconnected),
                Some(_) => self.jobs.try_recv(),
            };
            match job {
                Ok(job) => job(ctx),
                Err(TryRecvError::Empty) => return None,
                // The thread is done, and has said what came of it before.
                Err(TryRecvError::Disconnected) => {
                    let result = self.result.recv();
                    let lost = |_| anyhow!("the thread that loaded has ended without a result");
                    return Some(result.unwrap_or_else(|e| Err(lost(e))));
                }
            }
            if budget.is_some_and(|budget| start.elapsed() >= budget) {
                return None;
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
