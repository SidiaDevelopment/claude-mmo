//! Loading on another thread. It asks the window once for the engine's
//! [`Loader`], and then puts things on the graphics card by itself while the
//! window goes on drawing.

use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::OnceLock;

use anyhow::anyhow;
use engine::{
    Context, Grass, GrassPatch, GrassPlant, GrassStyle, Loader, Mesh, MeshData, ModelError,
};

type Job = Box<dyn FnOnce(&Context) + Send>;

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
}

impl Maker for Context {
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
    /// The window is asked for it once, when something is first made.
    loader: OnceLock<Loader>,
}

impl Gpu {
    fn loader(&self) -> Result<&Loader, ModelError> {
        if let Some(loader) = self.loader.get() {
            return Ok(loader);
        }
        let (reply, answer) = mpsc::channel();
        let job: Job = Box::new(move |ctx| {
            // Nobody waits any more if the loading was given up.
            let _ = reply.send(ctx.loader());
        });
        let gone = || ModelError::InvalidMesh("the window closed while something loaded".into());
        self.jobs.send(job).map_err(|_| gone())?;
        let loader = answer.recv().map_err(|_| gone())?;
        Ok(self.loader.get_or_init(|| loader))
    }
}

impl Maker for Gpu {
    fn create_mesh(&self, data: &MeshData) -> Result<Mesh, ModelError> {
        self.loader()?.create_mesh(data)
    }

    fn create_grass(&self, style: &GrassStyle) -> Result<Grass, ModelError> {
        self.loader()?.create_grass(style)
    }

    fn create_grass_patch(
        &self,
        grass: &Grass,
        plants: &[GrassPlant],
    ) -> Result<GrassPatch, ModelError> {
        self.loader()?.create_grass_patch(grass, plants)
    }
}

/// Something that a thread is loading.
pub struct Loading<T> {
    jobs: Receiver<Job>,
    result: Receiver<anyhow::Result<T>>,
}

/// Starts `work` on a thread of its own.
pub fn load<T: Send + 'static>(
    work: impl FnOnce(&Gpu) -> anyhow::Result<T> + Send + 'static,
) -> Loading<T> {
    let (jobs, asked) = mpsc::channel();
    let (done, result) = mpsc::channel();
    std::thread::spawn(move || {
        let gpu = Gpu {
            jobs,
            loader: OnceLock::new(),
        };
        // Nobody waits any more if the client has closed.
        let _ = done.send(work(&gpu));
    });
    Loading {
        jobs: asked,
        result,
    }
}

impl<T> Loading<T> {
    /// Gives the thread what it asks for. Call it in every frame until it returns the
    /// result. `wait`: until everything is loaded; otherwise it takes no time.
    pub fn serve(&self, ctx: &Context, wait: bool) -> Option<anyhow::Result<T>> {
        loop {
            let job = if wait {
                self.jobs.recv().map_err(|_| TryRecvError::Disconnected)
            } else {
                self.jobs.try_recv()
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
}
