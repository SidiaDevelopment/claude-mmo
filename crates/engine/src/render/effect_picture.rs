//! The pictures on the surfaces of `effects`: on the graphics device, with smaller
//! versions for what is far away.

use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use wgpu::util::{DeviceExt, TextureDataOrder};

use super::stats::Memory;
use super::texture::{halve, Mips};
use crate::import::{self, TextureImport};
use crate::ModelError;

/// A picture for an [`EffectLook`](crate::EffectLook), on the graphics device.
/// Cloning it is cheap and shares the picture; it is freed with the last clone.
/// See [`Context::create_effect_picture`](crate::Context::create_effect_picture).
#[derive(Clone)]
pub struct EffectPicture(Arc<Inner>);

struct Inner {
    id: u64,
    size: (u32, u32),
    view: wgpu::TextureView,
    bytes: u64,
    memory: Arc<Memory>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.memory.remove(self.bytes);
    }
}

impl PartialEq for EffectPicture {
    /// The same picture on the graphics device, not one that looks the same.
    fn eq(&self, other: &Self) -> bool {
        self.0.id == other.0.id
    }
}

impl fmt::Debug for EffectPicture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (width, height) = self.0.size;
        write!(f, "EffectPicture({width}x{height})")
    }
}

impl EffectPicture {
    /// In pixels.
    pub fn size(&self) -> (u32, u32) {
        self.0.size
    }

    pub(super) fn id(&self) -> u64 {
        self.0.id
    }

    pub(super) fn view(&self) -> &wgpu::TextureView {
        &self.0.view
    }

    /// `rgba`: four bytes for each pixel, rows from the top.
    pub(super) fn upload(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        memory: &Arc<Memory>,
        (width, height): (u32, u32),
        rgba: &[u8],
        (how, from): (TextureImport, Option<&Path>),
    ) -> Result<Self, ModelError> {
        let expected = u64::from(width) * u64::from(height) * 4;
        let most = device.limits().max_texture_dimension_2d;
        if expected == 0 || rgba.len() as u64 != expected || width.max(height) > most {
            return Err(ModelError::InvalidMesh(format!(
                "an effect picture of {width}x{height} pixels has {} bytes",
                rgba.len()
            )));
        }
        let make = || {
            let mut mips = Mips::build((width, height), as_mask(rgba), |pixels, size| {
                halve(pixels, size, false)
            });
            if !how.mipmaps {
                mips.only_first();
            }
            mips
        };
        let blocks = device
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        let mips = match import::cache().filter(|_| how.compress && blocks) {
            Some(cache) => {
                let mut hasher = DefaultHasher::new();
                ("effect", width, height, rgba, how.mipmaps).hash(&mut hasher);
                let key = hasher.finish();
                import::came_from(&cache, &import::kept_name(key), from);
                Mips::imported(&cache, key, true, make)
            }
            None => make(),
        };
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("effect picture"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: mips.count,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                // Colours as they are painted; the alpha is a plain number.
                format: mips.format(wgpu::TextureFormat::Rgba8UnormSrgb),
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            TextureDataOrder::MipMajor,
            &mips.pixels,
        );
        let bytes = mips.pixels.len() as u64;
        memory.add(bytes);
        Ok(Self(Arc::new(Inner {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            size: (width, height),
            view: texture.create_view(&Default::default()),
            bytes,
            memory: memory.clone(),
        })))
    }
}

/// A picture that is grey everywhere and hides nothing says how much is seen:
/// it becomes white with that as its alpha. Any other stays as it is.
pub(super) fn as_mask(rgba: &[u8]) -> Vec<u8> {
    let pixels = rgba.as_chunks::<4>().0;
    let grey = |p: &[u8; 4]| p[0] == p[1] && p[1] == p[2] && p[3] == 255;
    if !pixels.iter().all(grey) {
        return rgba.to_vec();
    }
    pixels.iter().flat_map(|p| [255, 255, 255, p[0]]).collect()
}

/// A PNG file as four bytes for each pixel, with its size.
pub(crate) fn read_png(path: &Path) -> Result<((u32, u32), Vec<u8>), ModelError> {
    let unsupported = |reason: String| ModelError::Unsupported {
        path: path.to_owned(),
        reason,
    };
    let file = vfs::read(path).map_err(|e| unsupported(e.to_string()))?;
    let mut decoder = png::Decoder::new(std::io::Cursor::new(file));
    // Palettes and fewer or more than 8 bits become 8 bits for each channel.
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder
        .read_info()
        .map_err(|e| unsupported(e.to_string()))?;
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| unsupported("the picture is too large".into()))?;
    let mut bytes = vec![0; size];
    let info = reader
        .next_frame(&mut bytes)
        .map_err(|e| unsupported(e.to_string()))?;
    bytes.truncate(info.buffer_size());
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => bytes,
        png::ColorType::Rgb => {
            let pixels = bytes.as_chunks::<3>().0.iter();
            pixels.flat_map(|p| [p[0], p[1], p[2], 255]).collect()
        }
        png::ColorType::Grayscale => bytes.iter().flat_map(|g| [*g, *g, *g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => {
            let pixels = bytes.as_chunks::<2>().0.iter();
            pixels.flat_map(|p| [p[0], p[0], p[0], p[1]]).collect()
        }
        png::ColorType::Indexed => return Err(unsupported("its palette was not resolved".into())),
    };
    Ok(((info.width, info.height), rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grey_picture_is_a_mask_and_a_coloured_one_stays() {
        let grey = [[0, 0, 0, 255], [128, 128, 128, 255], [255, 255, 255, 255]].concat();
        let mask = [[255, 255, 255, 0], [255, 255, 255, 128], [255; 4]].concat();
        assert_eq!(as_mask(&grey), mask);
        // One pixel with a colour, or one that hides less, and it is a picture.
        let mut coloured = grey.clone();
        coloured[4] = 129;
        assert_eq!(as_mask(&coloured), coloured);
        let mut clear = grey.clone();
        clear[3] = 254;
        assert_eq!(as_mask(&clear), clear);
    }

    #[test]
    fn a_picture_is_uploaded_with_its_smaller_versions_and_counted() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let memory = Arc::new(Memory::default());
        let how = TextureImport::default();
        let upload = |size: (u32, u32), bytes: usize| {
            EffectPicture::upload(
                &device,
                &queue,
                &memory,
                size,
                &vec![200; bytes],
                (how, None),
            )
        };
        let picture = upload((8, 4), 8 * 4 * 4).unwrap();
        assert_eq!(picture.size(), (8, 4));
        // 8x4, 4x2, 2x1, 1x1.
        assert_eq!((memory.count(), memory.bytes()), (1, (32 + 8 + 2 + 1) * 4));
        let same = picture.clone();
        assert_eq!(same, picture);
        let other = upload((8, 4), 8 * 4 * 4).unwrap();
        assert_ne!(other, picture, "another one, even if it looks the same");
        drop((picture, other));
        assert_eq!(memory.count(), 1, "a clone keeps it");
        drop(same);
        assert_eq!((memory.count(), memory.bytes()), (0, 0));
        assert!(upload((8, 4), 5).is_err());
        assert!(upload((0, 4), 0).is_err());
    }

    #[test]
    fn png_files_of_every_kind_are_read() {
        let folder = std::env::temp_dir().join(format!("engine-effect-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let write = |name: &str, color: png::ColorType, bytes: &[u8]| {
            let path = folder.join(name);
            let file = std::fs::File::create(&path).unwrap();
            let mut encoder = png::Encoder::new(file, 2, 1);
            encoder.set_color(color);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(bytes).unwrap();
            path
        };
        let grey = write("grey.png", png::ColorType::Grayscale, &[10, 200]);
        let size = (2, 1);
        assert_eq!(
            read_png(&grey).unwrap(),
            (size, vec![10, 10, 10, 255, 200, 200, 200, 255])
        );
        let both = write(
            "both.png",
            png::ColorType::GrayscaleAlpha,
            &[10, 20, 30, 40],
        );
        assert_eq!(
            read_png(&both).unwrap(),
            (size, vec![10, 10, 10, 20, 30, 30, 30, 40])
        );
        let rgb = write("rgb.png", png::ColorType::Rgb, &[1, 2, 3, 4, 5, 6]);
        assert_eq!(
            read_png(&rgb).unwrap(),
            (size, vec![1, 2, 3, 255, 4, 5, 6, 255])
        );
        let rgba = write("rgba.png", png::ColorType::Rgba, &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(
            read_png(&rgba).unwrap(),
            (size, vec![1, 2, 3, 4, 5, 6, 7, 8])
        );
        assert!(read_png(&folder.join("missing.png")).is_err());
        std::fs::write(folder.join("broken.png"), b"not a picture").unwrap();
        assert!(read_png(&folder.join("broken.png")).is_err());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
