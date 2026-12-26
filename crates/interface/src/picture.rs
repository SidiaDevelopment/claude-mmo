//! Picture files that images show: PNG files in `assets/ui/images`, by name.
//!
//! A picture is read when it is first drawn and again when its file has
//! changed, so a picture that is saved anew shows in the running game.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use engine::egui::{self, pos2, vec2, Color32, Painter, Rect, Shape, TextureHandle};

use crate::file::locate;

/// Where the pictures are, from the folder of the game.
pub const FOLDER: &str = "assets/ui/images";
/// How often a file is looked at.
const INTERVAL: Duration = Duration::from_millis(500);

struct Read {
    /// `None`: there is no such picture, or it cannot be read.
    texture: Option<TextureHandle>,
    stamp: Option<SystemTime>,
    looked: Instant,
}

#[derive(Default)]
struct Pictures {
    folder: Option<PathBuf>,
    read: HashMap<String, Read>,
}

type Kept = Arc<Mutex<Pictures>>;

fn kept(ctx: &egui::Context) -> Kept {
    let id = egui::Id::unique("interface pictures");
    ctx.data_mut(|data| {
        data.get_temp_mut_or_insert_with(id, || {
            Arc::new(Mutex::new(Pictures {
                folder: locate(FOLDER),
                read: HashMap::new(),
            }))
        })
        .clone()
    })
}

/// Looks for the pictures in this folder instead of that of the game.
pub fn set_folder(ctx: &egui::Context, folder: PathBuf) {
    let kept = kept(ctx);
    let mut pictures = kept
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    pictures.folder = Some(folder);
    pictures.read.clear();
}

/// The file of a picture in `folder`.
pub fn path(folder: &Path, name: &str) -> PathBuf {
    folder.join(format!("{name}.png"))
}

/// The names of all pictures in a folder, sorted.
pub fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        })
        .filter_map(|path| Some(path.file_stem()?.to_string_lossy().into_owned()))
        .collect();
    names.sort();
    names
}

/// Reads a PNG file: its width, its height and its points as red, green,
/// blue and opacity.
pub fn read(path: &Path) -> Result<(usize, usize, Vec<u8>), String> {
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|error| error.to_string())?;
    let mut bytes = vec![0; reader.output_buffer_size().unwrap_or(0)];
    let info = reader
        .next_frame(&mut bytes)
        .map_err(|error| error.to_string())?;
    bytes.truncate(info.buffer_size());
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => bytes,
        png::ColorType::Rgb => {
            let (points, _) = bytes.as_chunks::<3>();
            points
                .iter()
                .flat_map(|c| [c[0], c[1], c[2], 255])
                .collect()
        }
        png::ColorType::Grayscale => bytes.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => {
            let (points, _) = bytes.as_chunks::<2>();
            points
                .iter()
                .flat_map(|c| [c[0], c[0], c[0], c[1]])
                .collect()
        }
        png::ColorType::Indexed => return Err("its colours cannot be read".to_owned()),
    };
    Ok((info.width as usize, info.height as usize, rgba))
}

/// The picture of this name, ready to be drawn. `None`: there is none.
pub fn get(ctx: &egui::Context, name: &str) -> Option<TextureHandle> {
    let kept = kept(ctx);
    let mut pictures = kept
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let file = path(pictures.folder.as_ref()?, name);
    let stamp = |file: &Path| std::fs::metadata(file).and_then(|m| m.modified()).ok();
    if let Some(read) = pictures.read.get_mut(name) {
        if read.looked.elapsed() < INTERVAL {
            return read.texture.clone();
        }
        read.looked = Instant::now();
        if stamp(&file) == read.stamp {
            return read.texture.clone();
        }
    }
    let texture = read(&file).ok().map(|(width, height, rgba)| {
        // As the file wants to be imported. The interface never compresses.
        let how = engine::import::texture(&file);
        let size = (width as u32, height as u32);
        let ((width, height), rgba) = engine::import::shrink(size, &rgba, how.max_size);
        let size = [width as usize, height as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
        ctx.load_texture(format!("picture {name}"), image, options(&how))
    });
    let new = Read {
        texture: texture.clone(),
        stamp: stamp(&file),
        looked: Instant::now(),
    };
    pictures.read.insert(name.to_owned(), new);
    texture
}

/// How the interface shows a picture that is imported like this.
pub fn options(how: &engine::import::TextureImport) -> egui::TextureOptions {
    let enlarged = if how.sharp {
        egui::TextureFilter::Nearest
    } else {
        egui::TextureFilter::Linear
    };
    egui::TextureOptions {
        magnification: enlarged,
        minification: egui::TextureFilter::Linear,
        wrap_mode: match how.wrap {
            engine::import::Wrap::Repeat => egui::TextureWrapMode::Repeat,
            engine::import::Wrap::Clamp => egui::TextureWrapMode::ClampToEdge,
        },
        mipmap_mode: how.mipmaps.then_some(egui::TextureFilter::Linear),
    }
}

/// The parts a picture is drawn in, so that its borders keep their size and
/// only its middle is stretched: for each, where it is on the screen and
/// which part of the picture (0 to 1) it shows. `borders` are left, top,
/// right and bottom, in points of the picture; all 0: one part.
pub fn slices(rect: Rect, size: egui::Vec2, borders: [f32; 4]) -> Vec<(Rect, Rect)> {
    let [left, top, right, bottom] = borders.map(|b| b.max(0.0));
    // Borders never take more than the rectangle has.
    let fit = |a: f32, b: f32, room: f32| {
        let both = a + b;
        if both > room && both > 0.0 {
            (a * room / both, b * room / both)
        } else {
            (a, b)
        }
    };
    let (on_left, on_right) = fit(left, right, rect.width());
    let (on_top, on_bottom) = fit(top, bottom, rect.height());
    let xs = [
        rect.left(),
        rect.left() + on_left,
        rect.right() - on_right,
        rect.right(),
    ];
    let ys = [
        rect.top(),
        rect.top() + on_top,
        rect.bottom() - on_bottom,
        rect.bottom(),
    ];
    let (wide, high) = (size.x.max(1.0), size.y.max(1.0));
    let us = [
        0.0,
        (left / wide).min(1.0),
        (1.0 - right / wide).max(0.0),
        1.0,
    ];
    let vs = [
        0.0,
        (top / high).min(1.0),
        (1.0 - bottom / high).max(0.0),
        1.0,
    ];
    let mut parts = Vec::new();
    for row in 0..3 {
        for column in 0..3 {
            let on_screen =
                Rect::from_min_max(pos2(xs[column], ys[row]), pos2(xs[column + 1], ys[row + 1]));
            let of_picture =
                Rect::from_min_max(pos2(us[column], vs[row]), pos2(us[column + 1], vs[row + 1]));
            if on_screen.width() > 0.0 && on_screen.height() > 0.0 {
                parts.push((on_screen, of_picture));
            }
        }
    }
    parts
}

/// Draws a picture into `rect`, multiplied by `tint`.
pub fn draw(
    painter: &Painter,
    rect: Rect,
    texture: &TextureHandle,
    borders: [f32; 4],
    tint: Color32,
) {
    let mut mesh = egui::Mesh::with_texture(texture.id());
    let size = texture.resolution_vec2();
    for (on_screen, of_picture) in slices(rect, vec2(size.x, size.y), borders) {
        mesh.add_rect_with_uv(on_screen, of_picture, tint);
    }
    painter.add(Shape::mesh(mesh));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn borders_keep_their_size_and_the_middle_is_stretched() {
        let rect = Rect::from_min_size(pos2(100.0, 50.0), vec2(200.0, 80.0));
        let whole = slices(rect, vec2(48.0, 48.0), [0.0; 4]);
        assert_eq!(whole.len(), 1);
        assert_eq!(whole[0].0, rect);
        let parts = slices(rect, vec2(48.0, 48.0), [12.0, 12.0, 12.0, 12.0]);
        assert_eq!(parts.len(), 9);
        // The corner is as big as in the picture; the middle takes the rest.
        assert_eq!(
            parts[0].0,
            Rect::from_min_size(pos2(100.0, 50.0), vec2(12.0, 12.0))
        );
        assert_eq!(
            parts[0].1,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(0.25, 0.25))
        );
        assert_eq!(
            parts[4].0,
            Rect::from_min_size(pos2(112.0, 62.0), vec2(176.0, 56.0))
        );
        assert_eq!(
            parts[4].1,
            Rect::from_min_max(pos2(0.25, 0.25), pos2(0.75, 0.75))
        );
        // Too small for its borders: they share what there is.
        let small = Rect::from_min_size(pos2(0.0, 0.0), vec2(12.0, 80.0));
        let parts = slices(small, vec2(48.0, 48.0), [12.0, 12.0, 12.0, 12.0]);
        assert!(parts.iter().all(|(on_screen, _)| on_screen.width() <= 6.0));
    }

    #[test]
    fn the_pictures_of_the_game_can_be_read() {
        let Some(folder) = locate(FOLDER) else {
            return;
        };
        for name in names(&folder) {
            let (width, height, rgba) = read(&path(&folder, &name)).unwrap();
            assert_eq!(rgba.len(), width * height * 4, "{name}");
        }
    }
}
