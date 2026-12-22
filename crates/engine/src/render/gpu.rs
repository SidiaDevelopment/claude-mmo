use std::sync::{Arc, Mutex, PoisonError};

use winit::window::Window;

use super::surface::WindowSurface;
use crate::EngineError;

/// The graphics device and what is needed to reattach it to the window.
pub(super) struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub instance: wgpu::Instance,
    /// Name of the graphics card, and how it is talked to.
    pub adapter: String,
    pub backend: wgpu::Backend,
    lost: Arc<Mutex<Option<String>>>,
}

impl Gpu {
    /// `WGPU_BACKEND` (`vulkan`, `dx12`) and similar wgpu variables are
    /// honoured, to work around a broken driver without a new build.
    pub fn new(window: Arc<Window>, vsync: bool) -> Result<(Self, WindowSurface), EngineError> {
        let instance = wgpu::Instance::new(
            wgpu::InstanceDescriptor::new_with_display_handle_from_env(Box::new(window.clone())),
        );
        let surface = instance.create_surface(window.clone())?;
        let adapter = request_adapter(&instance, &surface)?;
        let info = adapter.get_info();
        tracing::info!(adapter = %info.name, backend = ?info.backend, driver = %info.driver_info, "graphics adapter");

        // Every Vulkan and Direct3D 12 driver has these, OpenGL ones do not.
        let needed = wgpu::DownlevelFlags::VIEW_FORMATS | wgpu::DownlevelFlags::VERTEX_STORAGE;
        if !adapter.get_downlevel_capabilities().flags.contains(needed) {
            return Err(EngineError::AdapterTooOld { adapter: info.name });
        }

        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("engine"),
                // Only for performance displays; does without.
                required_features: adapter.features() & wgpu::Features::TIMESTAMP_QUERY,
                required_limits:
                    wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
                ..Default::default()
            }))?;

        // wgpu's default is to panic on these. A single failed call should not
        // take the player's game down; it is logged instead.
        device.on_uncaptured_error(Arc::new(|error| tracing::error!(%error, "graphics error")));
        let lost = Arc::new(Mutex::new(None));
        let lost_slot = lost.clone();
        device.set_device_lost_callback(move |reason, message| {
            *lost_slot.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(format!("{reason:?}: {message}"));
        });

        let gpu = Self {
            device,
            queue,
            instance,
            adapter: info.name,
            backend: info.backend,
            lost,
        };
        let surface = WindowSurface::new(&gpu, &adapter, surface, window, vsync)?;
        Ok((gpu, surface))
    }

    pub fn lost_reason(&self) -> Option<String> {
        self.lost
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// A real adapter if there is one, otherwise the system's software renderer.
fn request_adapter(
    instance: &wgpu::Instance,
    surface: &wgpu::Surface<'static>,
) -> Result<wgpu::Adapter, EngineError> {
    let request = |force_fallback_adapter| {
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(surface),
            force_fallback_adapter,
            ..Default::default()
        }))
    };
    request(false)
        .or_else(|_| request(true))
        .map_err(EngineError::NoAdapter)
}
