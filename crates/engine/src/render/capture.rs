use std::fs;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender, SyncSender};

use crate::ScreenshotError;

/// Result of one requested screenshot.
pub(crate) struct ScreenshotDone {
    pub path: PathBuf,
    pub result: Result<(), ScreenshotError>,
}

/// The pixels of one frame of a film.
pub struct FilmFrame {
    pub width: u32,
    pub height: u32,
    /// Red, green, blue and an unused byte for each pixel, row by row from the top.
    pub rgba: Vec<u8>,
}

/// A frame on its way from the graphics device to one or more files, or into a film.
pub(super) struct FrameCopy {
    buffer: wgpu::Buffer,
    width: u32,
    height: u32,
    bytes_per_row: u32,
    paths: Vec<PathBuf>,
    film: Option<SyncSender<FilmFrame>>,
}

/// Records copying the frame into a buffer the CPU can read.
pub(super) fn copy_frame(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    frame: &wgpu::Texture,
    paths: Vec<PathBuf>,
    film: Option<SyncSender<FilmFrame>>,
) -> FrameCopy {
    let (width, height) = (frame.width(), frame.height());
    let bytes_per_row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("screenshot"),
        size: u64::from(bytes_per_row) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        frame.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: None,
            },
        },
        frame.size(),
    );
    FrameCopy {
        buffer,
        width,
        height,
        bytes_per_row,
        paths,
        film,
    }
}

type Mapped = (FrameCopy, Result<(), wgpu::BufferAsyncError>);

/// Finishes screenshots without ever blocking the frame loop: the device
/// reports when the copy is readable, a short-lived thread writes the file.
pub(super) struct Capturer {
    mapped: (Sender<Mapped>, Receiver<Mapped>),
    done: (Sender<ScreenshotDone>, Receiver<ScreenshotDone>),
    /// Requested files whose result has not been handed out yet.
    outstanding: usize,
    /// Frames of a film that are not readable yet.
    filming: usize,
}

impl Default for Capturer {
    fn default() -> Self {
        Self {
            mapped: channel(),
            done: channel(),
            outstanding: 0,
            filming: 0,
        }
    }
}

impl Capturer {
    /// Call after submitting the commands recorded by [`copy_frame`].
    pub fn begin(&mut self, copy: FrameCopy) {
        self.outstanding += copy.paths.len();
        self.filming += usize::from(copy.film.is_some());
        let sender = self.mapped.0.clone();
        let buffer = copy.buffer.clone();
        buffer.map_async(wgpu::MapMode::Read, .., move |result| {
            // The receiver only disappears when the engine shuts down.
            let _ = sender.send((copy, result));
        });
    }

    pub fn pending(&self) -> bool {
        self.outstanding > 0 || self.filming > 0
    }

    pub fn poll(&mut self, device: &wgpu::Device) -> Vec<ScreenshotDone> {
        if !self.pending() {
            return Vec::new();
        }
        if let Err(error) = device.poll(wgpu::PollType::Poll) {
            tracing::warn!(%error, "polling the graphics device failed");
        }
        for (mut copy, result) in self.mapped.1.try_iter() {
            if let Some(film) = copy.film.take() {
                self.filming -= 1;
                // Here and not in a thread, which could overtake the one before.
                let failed = result.as_ref().err().map(ToString::to_string);
                match failed
                    .map_or_else(|| film_frame(&copy), |e| Err(ScreenshotError::Readback(e)))
                {
                    // Nobody may be listening any more.
                    Ok(frame) => _ = film.send(frame),
                    Err(error) => tracing::error!(%error, "a frame of the film is missing"),
                }
                if copy.paths.is_empty() {
                    continue;
                }
            }
            let sender = self.done.0.clone();
            std::thread::spawn(move || {
                let pixels = result
                    .map_err(|e| ScreenshotError::Readback(e.to_string()))
                    .and_then(|()| read_pixels(&copy));
                for path in copy.paths {
                    let result = match &pixels {
                        Ok(pixels) => write_png(&path, copy.width, copy.height, pixels),
                        Err(e) => Err(ScreenshotError::Readback(e.to_string())),
                    };
                    let _ = sender.send(ScreenshotDone { path, result });
                }
            });
        }
        let done: Vec<_> = self.done.1.try_iter().collect();
        self.outstanding -= done.len();
        done
    }
}

fn film_frame(copy: &FrameCopy) -> Result<FilmFrame, ScreenshotError> {
    let mapped = copy
        .buffer
        .get_mapped_range(..)
        .map_err(|e| ScreenshotError::Readback(e.to_string()))?;
    let row = (copy.width * 4) as usize;
    let mut rgba = Vec::with_capacity(row * copy.height as usize);
    for padded in mapped.chunks_exact(copy.bytes_per_row as usize) {
        rgba.extend_from_slice(&padded[..row]);
    }
    Ok(FilmFrame {
        width: copy.width,
        height: copy.height,
        rgba,
    })
}

/// Tightly packed RGB rows.
fn read_pixels(copy: &FrameCopy) -> Result<Vec<u8>, ScreenshotError> {
    let mapped = copy
        .buffer
        .get_mapped_range(..)
        .map_err(|e| ScreenshotError::Readback(e.to_string()))?;
    let mut pixels = Vec::with_capacity((copy.width * copy.height * 3) as usize);
    for row in mapped.chunks_exact(copy.bytes_per_row as usize) {
        for rgba in row[..(copy.width * 4) as usize].as_chunks::<4>().0 {
            pixels.extend_from_slice(&rgba[..3]);
        }
    }
    Ok(pixels)
}

/// Writes next to the target and renames, so that whoever waits for the file
/// never sees half of it.
fn write_png(path: &Path, width: u32, height: u32, rgb: &[u8]) -> Result<(), ScreenshotError> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    let mut partial = path.as_os_str().to_owned();
    partial.push(".partial");
    let partial = PathBuf::from(partial);
    let written = encode_png(&partial, width, height, rgb)
        .and_then(|()| fs::rename(&partial, path).map_err(ScreenshotError::from));
    if written.is_err() {
        let _ = fs::remove_file(&partial);
    }
    written
}

fn encode_png(path: &Path, width: u32, height: u32, rgb: &[u8]) -> Result<(), ScreenshotError> {
    let mut file = BufWriter::new(fs::File::create(path)?);
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgb)?;
    writer.finish()?;
    file.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_is_written_into_new_directories_and_replaces_old_files() {
        let dir = std::env::temp_dir().join(format!("engine-png-{}", std::process::id()));
        let path = dir.join("nested/shot.png");
        for value in [10u8, 200] {
            write_png(&path, 2, 1, &[value; 6]).unwrap();
            let file = std::io::BufReader::new(fs::File::open(&path).unwrap());
            let mut reader = png::Decoder::new(file).read_info().unwrap();
            let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
            let info = reader.next_frame(&mut pixels).unwrap();
            assert_eq!((info.width, info.height), (2, 1));
            assert_eq!(pixels, [value; 6]);
        }
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unwritable_path_is_an_error() {
        let dir = std::env::temp_dir().join(format!("engine-png-dir-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        // The target is a directory.
        assert!(write_png(&dir, 1, 1, &[0; 3]).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
