use std::sync::{Arc, Mutex, PoisonError};

use winit::window::Window;

use super::surface::WindowSurface;
use super::targets::{usable_samples, DEPTH_FORMAT, SCENE_FORMAT};
use crate::EngineError;

/// Set by whoever has a broken driver; wins over [`GraphicsInterface`].
const BACKEND_VARIABLE: &str = "WGPU_BACKEND";

/// How the graphics card is talked to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GraphicsInterface {
    /// The best that the computer has.
    #[default]
    Automatic,
    Vulkan,
    /// Only exists on Windows.
    Dx12,
}

impl GraphicsInterface {
    /// What makes sense to offer on this system.
    pub const OFFERED: &'static [Self] = if cfg!(windows) {
        &[Self::Automatic, Self::Vulkan, Self::Dx12]
    } else {
        &[Self::Automatic, Self::Vulkan]
    };

    /// `None` leaves it to wgpu, which obeys the environment variable.
    fn backends(self, overridden: bool) -> Option<wgpu::Backends> {
        match self {
            _ if overridden => None,
            Self::Automatic => None,
            Self::Vulkan => Some(wgpu::Backends::VULKAN),
            Self::Dx12 => Some(wgpu::Backends::DX12),
        }
    }
}

/// The value of the environment variable that decides instead of
/// [`GraphicsInterface`], if it is set.
pub(super) fn interface_override() -> Option<String> {
    std::env::var(BACKEND_VARIABLE).ok()
}

/// Opens what is wanted, and if that fails whatever works.
fn open_or_fall_back<T>(
    wanted: Option<wgpu::Backends>,
    mut open: impl FnMut(Option<wgpu::Backends>) -> Result<T, EngineError>,
) -> Result<T, EngineError> {
    if wanted.is_some() {
        match open(wanted) {
            Ok(opened) => return Ok(opened),
            Err(error) => {
                tracing::warn!(?wanted, %error, "cannot use the chosen graphics interface; choosing automatically");
            }
        }
    }
    open(None)
}

/// The graphics device and what is needed to reattach it to the window.
pub(super) struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub instance: wgpu::Instance,
    /// Name of the graphics card, and how it is talked to.
    pub adapter: String,
    pub backend: wgpu::Backend,
    /// Whether the scene can have two samples for each pixel; one and four always work.
    two_samples: bool,
    lost: Arc<Mutex<Option<String>>>,
}

/// What the engine asks of a graphics card. Every desktop card can do more.
fn limits(card: &wgpu::Limits) -> wgpu::Limits {
    wgpu::Limits {
        // For the shadows of many lamps.
        max_texture_array_layers: card.max_texture_array_layers.min(2048),
        max_sampled_textures_per_shader_stage: card.max_sampled_textures_per_shader_stage.min(24),
        ..wgpu::Limits::downlevel_defaults().using_resolution(card.clone())
    }
}

/// A device that draws nothing, with the limits of a real one.
#[cfg(test)]
pub(super) fn noop() -> (wgpu::Device, wgpu::Queue) {
    let card = wgpu::Limits {
        max_texture_array_layers: 2048,
        max_sampled_textures_per_shader_stage: 128,
        ..Default::default()
    };
    wgpu::Device::noop(&wgpu::DeviceDescriptor {
        required_limits: limits(&card),
        ..Default::default()
    })
}

impl Gpu {
    /// `WGPU_BACKEND` (`vulkan`, `dx12`) and similar wgpu variables are
    /// honoured, to work around a broken driver without a new build.
    pub fn new(
        window: Arc<Window>,
        vsync: bool,
        interface: GraphicsInterface,
    ) -> Result<(Self, WindowSurface), EngineError> {
        let wanted = interface.backends(interface_override().is_some());
        open_or_fall_back(wanted, |backends| {
            Self::open(window.clone(), vsync, backends)
        })
    }

    /// `backends`: only these, and only a real graphics card.
    fn open(
        window: Arc<Window>,
        vsync: bool,
        backends: Option<wgpu::Backends>,
    ) -> Result<(Self, WindowSurface), EngineError> {
        let mut descriptor =
            wgpu::InstanceDescriptor::new_with_display_handle_from_env(Box::new(window.clone()));
        if let Some(backends) = backends {
            descriptor.backends = backends;
        }
        let instance = wgpu::Instance::new(descriptor);
        let surface = instance.create_surface(window.clone())?;
        let adapter = request_adapter(&instance, &surface)?;
        let info = adapter.get_info();
        // Windows always has a software renderer for Direct3D 12. Another
        // interface to the real card is better than that.
        if backends.is_some() && info.device_type == wgpu::DeviceType::Cpu {
            return Err(EngineError::SoftwareAdapter { adapter: info.name });
        }
        tracing::info!(adapter = %info.name, backend = ?info.backend, driver = %info.driver_info, "graphics adapter");

        // Every Vulkan and Direct3D 12 driver has these, OpenGL ones do not.
        let needed = wgpu::DownlevelFlags::VIEW_FORMATS
            | wgpu::DownlevelFlags::VERTEX_STORAGE
            | wgpu::DownlevelFlags::FRAGMENT_WRITABLE_STORAGE
            | wgpu::DownlevelFlags::COMPUTE_SHADERS;
        if !adapter.get_downlevel_capabilities().flags.contains(needed) {
            return Err(EngineError::AdapterTooOld { adapter: info.name });
        }

        // wgpu only allows what every card can do, unless asked for what this one can.
        let own_formats = wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
        let two_samples = adapter.features().contains(own_formats)
            && [SCENE_FORMAT, DEPTH_FORMAT].into_iter().all(|format| {
                let features = adapter.get_texture_format_features(format);
                features.flags.sample_count_supported(2)
            });
        let own_formats = if two_samples {
            own_formats
        } else {
            wgpu::Features::empty()
        };

        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("engine"),
                // Only for performance displays; does without.
                // Nor without compressed pictures: they are then kept as they are.
                required_features: adapter.features()
                    & (wgpu::Features::TIMESTAMP_QUERY
                        | wgpu::Features::TEXTURE_COMPRESSION_BC
                        | own_formats),
                required_limits: limits(&adapter.limits()),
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
            two_samples,
            lost,
        };
        let surface = WindowSurface::new(&gpu, &adapter, surface, window, vsync)?;
        Ok((gpu, surface))
    }

    /// What the scene gets when this many samples are asked for.
    pub fn samples(&self, wanted: u32) -> u32 {
        usable_samples(wanted, |count| count == 2 && self.two_samples)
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

#[cfg(test)]
mod tests {
    use super::*;

    const DX12: Option<wgpu::Backends> = Some(wgpu::Backends::DX12);

    #[test]
    fn the_environment_variable_wins_over_the_choice() {
        use GraphicsInterface::{Automatic, Dx12, Vulkan};
        assert_eq!(Automatic.backends(false), None);
        assert_eq!(Vulkan.backends(false), Some(wgpu::Backends::VULKAN));
        assert_eq!(Dx12.backends(false), DX12);
        for choice in [Automatic, Vulkan, Dx12] {
            assert_eq!(choice.backends(true), None);
        }
    }

    #[test]
    fn what_cannot_be_opened_is_chosen_automatically() {
        let run = |wanted, works: fn(Option<wgpu::Backends>) -> bool| {
            let mut tried = Vec::new();
            let result = open_or_fall_back(wanted, |backends| {
                tried.push(backends);
                if works(backends) {
                    Ok(())
                } else {
                    Err(EngineError::UnsupportedSurface)
                }
            });
            (tried, result.is_ok())
        };
        assert_eq!(run(DX12, |_| true), (vec![DX12], true));
        assert_eq!(run(DX12, |b| b.is_none()), (vec![DX12, None], true));
        assert_eq!(run(DX12, |_| false), (vec![DX12, None], false));
        assert_eq!(run(None, |_| false), (vec![None], false), "tried once");
    }
}
