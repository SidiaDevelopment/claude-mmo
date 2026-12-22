use std::path::PathBuf;

/// Anything [`run`](crate::run) can fail with. The message is meant to be
/// shown to the player.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("could not create the window: {0}")]
    Window(#[from] winit::error::OsError),
    #[error("window system error: {0}")]
    EventLoop(#[from] winit::error::EventLoopError),
    #[error("could not attach the graphics device to the window: {0}")]
    Surface(#[from] wgpu::CreateSurfaceError),
    #[error("no usable graphics adapter found; update the graphics driver ({0})")]
    NoAdapter(wgpu::RequestAdapterError),
    #[error(
        "the graphics adapter {adapter} lacks features the game needs; update the graphics driver"
    )]
    AdapterTooOld { adapter: String },
    #[error("there is no graphics card for it, only the software renderer {adapter}")]
    SoftwareAdapter { adapter: String },
    #[error("the graphics adapter refused to create a device: {0}")]
    Device(#[from] wgpu::RequestDeviceError),
    #[error("the graphics adapter cannot draw to this window")]
    UnsupportedSurface,
    #[error("the graphics device was lost: {0}")]
    DeviceLost(String),
    /// The game's own `init` function failed.
    #[error("start-up failed: {0}")]
    Init(#[source] Box<dyn std::error::Error + Send + Sync>),
}

/// Why a mesh, a model or a light map could not be created.
#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error("cannot load model {path}: {source}")]
    Gltf { path: PathBuf, source: gltf::Error },
    #[error("cannot load model {path}: {reason}")]
    Unsupported { path: PathBuf, reason: String },
    #[error("cannot load light map {path}: {reason}")]
    Lightmap { path: PathBuf, reason: String },
    #[error("invalid mesh: {0}")]
    InvalidMesh(String),
}

/// Why a sound file could not be loaded.
#[derive(Debug, thiserror::Error)]
#[error("cannot load sound {path}: {reason}")]
pub struct SoundError {
    pub path: PathBuf,
    pub reason: String,
}

/// Why a screenshot was not written.
#[derive(Debug, thiserror::Error)]
pub enum ScreenshotError {
    #[error("cannot read the frame back from the graphics device: {0}")]
    Readback(String),
    #[error("cannot write the file: {0}")]
    Io(#[from] std::io::Error),
    #[error("cannot encode the PNG: {0}")]
    Encode(#[from] png::EncodingError),
}
