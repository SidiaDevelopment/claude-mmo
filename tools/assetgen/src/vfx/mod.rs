//! The pictures the visual effects show: `cargo run -p assetgen --
//! --vfx-pictures` writes them into `vfx/pictures/`.
//!
//! All are 8 bit grey, white on black: white is where the effect shows. The
//! game multiplies a picture by a colour and adds it as light, so black is
//! "nothing". Everything fades to black before the edge of its picture,
//! except in the directions in which a picture repeats.
//!
//! A picture is a function from a place in it (u to the right, v down, both
//! 0 to 1) to a brightness, sampled several times per pixel.

mod circles;
mod glyphs;
mod noise;
mod runes;
mod sdf;
mod shapes;
mod sheet;

pub use sheet::write_rune_sheet;

use engine::Vec2;

pub type Paint = Box<dyn Fn(Vec2) -> f32 + Send + Sync>;

pub struct Picture {
    pub name: &'static str,
    pub width: u32,
    pub height: u32,
    /// Repeats without a seam from left to right.
    pub tiles_x: bool,
    /// Repeats without a seam from top to bottom.
    pub tiles_y: bool,
    /// Samples per pixel along each axis.
    samples: u32,
    /// For noise: spread the values over the full range from black to white.
    full_range: bool,
    paint: Paint,
}

impl Picture {
    fn new(name: &'static str, width: u32, height: u32, paint: Paint) -> Self {
        Self {
            name,
            width,
            height,
            tiles_x: false,
            tiles_y: false,
            samples: 3,
            full_range: false,
            paint,
        }
    }

    fn tiles(mut self, x: bool, y: bool) -> Self {
        (self.tiles_x, self.tiles_y) = (x, y);
        self
    }

    fn noise(mut self) -> Self {
        self.full_range = true;
        self.samples = 2;
        self.tiles(true, true)
    }

    /// The brightness of one pixel as painted, before [`Self::full_range`].
    pub fn pixel(&self, x: u32, y: u32) -> f32 {
        let n = self.samples;
        let mut sum = 0.0;
        for sy in 0..n {
            for sx in 0..n {
                let u = (x as f32 + (sx as f32 + 0.5) / n as f32) / self.width as f32;
                let v = (y as f32 + (sy as f32 + 0.5) / n as f32) / self.height as f32;
                sum += (self.paint)(Vec2::new(u, v));
            }
        }
        sum / (n * n) as f32
    }

    /// The whole picture, row by row from the top, one byte per pixel.
    pub fn render(&self) -> Vec<u8> {
        let width = self.width as usize;
        let mut values = vec![0.0f32; width * self.height as usize];
        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        let rows = (self.height as usize).div_ceil(threads);
        std::thread::scope(|scope| {
            for (part, chunk) in values.chunks_mut(rows * width).enumerate() {
                scope.spawn(move || {
                    for (row, line) in chunk.chunks_mut(width).enumerate() {
                        let y = (part * rows + row) as u32;
                        for (x, value) in line.iter_mut().enumerate() {
                            *value = self.pixel(x as u32, y);
                        }
                    }
                });
            }
        });
        if self.full_range {
            let low = values.iter().copied().fold(f32::INFINITY, f32::min);
            let high = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let span = (high - low).max(1e-6);
            for value in &mut values {
                *value = (*value - low) / span;
            }
        }
        values
            .iter()
            .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
            .collect()
    }

    pub fn png(&self) -> anyhow::Result<Vec<u8>> {
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, self.width, self.height);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::High);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&self.render())?;
        writer.finish()?;
        Ok(file)
    }
}

pub fn all() -> Vec<Picture> {
    let plain = |paint: fn(Vec2) -> f32| -> Paint { Box::new(paint) };
    let mut pictures = vec![
        Picture::new("rune_circle_a", 1024, 1024, circles::rune_circle_a()),
        Picture::new("rune_circle_b", 1024, 1024, circles::rune_circle_b()),
        Picture::new("rune_circle_c", 1024, 1024, circles::rune_circle_c()),
        Picture::new("rune_circle_d", 1024, 1024, circles::rune_circle_d()),
        Picture::new("holy_circle", 1024, 1024, circles::holy_circle()),
        Picture::new("glow", 256, 256, plain(shapes::glow)),
        Picture::new("ring_soft", 512, 512, plain(shapes::ring_soft)),
        Picture::new("flare", 512, 512, plain(shapes::flare)),
        Picture::new("rays", 1024, 1024, shapes::rays()),
        Picture::new("lightning_a", 512, 1024, shapes::lightning(0x5EED_0101)),
        Picture::new("lightning_b", 512, 1024, shapes::lightning(0x5EED_0202)),
        Picture::new("lightning_c", 512, 1024, shapes::lightning(0x5EED_0303)),
        Picture::new("slash", 1024, 256, plain(shapes::slash)),
        Picture::new("beam", 256, 1024, plain(shapes::beam)).tiles(false, true),
        Picture::new("wave", 1024, 256, plain(shapes::wave)).tiles(true, false),
        Picture::new("noise_cloud", 512, 512, plain(noise::cloud)).noise(),
        Picture::new("noise_fire", 512, 512, plain(noise::fire)).noise(),
        Picture::new("noise_cells", 512, 512, plain(noise::cell_edges)).noise(),
        Picture::new("noise_streaks", 512, 512, plain(noise::streaks)).noise(),
    ];
    // The magic circles in layers, see [`runes`].
    for design in 0..runes::LETTERS.len() {
        for layer in runes::layers(design) {
            pictures.push(Picture::new(layer.name, 1024, 1024, layer.paint));
        }
    }
    pictures
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As a byte in the file would be.
    fn byte(value: f32) -> u8 {
        (value.clamp(0.0, 1.0) * 255.0).round() as u8
    }

    #[test]
    fn names_are_unique() {
        let mut names: Vec<_> = all().iter().map(|p| p.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all().len());
    }

    #[test]
    fn no_picture_is_empty() {
        for picture in all() {
            // A coarse grid over the picture is enough to see light and dark.
            let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
            for y in (0..picture.height).step_by(7) {
                for x in (0..picture.width).step_by(7) {
                    let value = picture.pixel(x, y);
                    assert!(value.is_finite(), "{} at {x} {y}", picture.name);
                    (low, high) = (low.min(value), high.max(value));
                }
            }
            if picture.full_range {
                assert!(high - low > 0.3, "{}: {low} to {high}", picture.name);
            } else {
                assert!(high > 0.8, "{}: brightest {high}", picture.name);
                assert!(low < 0.02, "{}: darkest {low}", picture.name);
            }
        }
    }

    #[test]
    fn pictures_that_do_not_repeat_are_black_at_the_border() {
        for picture in all() {
            let (w, h) = (picture.width, picture.height);
            if !picture.tiles_x {
                for y in 0..h {
                    for x in [0, w - 1] {
                        assert_eq!(byte(picture.pixel(x, y)), 0, "{} {x} {y}", picture.name);
                    }
                }
            }
            if !picture.tiles_y {
                for x in 0..w {
                    for y in [0, h - 1] {
                        assert_eq!(byte(picture.pixel(x, y)), 0, "{} {x} {y}", picture.name);
                    }
                }
            }
        }
    }

    /// The mean step between two lines of pixels, each given by a function
    /// from the place along the line to the pixel.
    fn step(length: u32, a: impl Fn(u32) -> f32, b: impl Fn(u32) -> f32) -> f32 {
        (0..length).map(|i| (a(i) - b(i)).abs()).sum::<f32>() / length as f32
    }

    /// Across the seam of a repeating picture the step from the last line to
    /// the first is no larger than the steps between neighbours next to it.
    #[test]
    fn repeating_pictures_continue_smoothly_across_their_edges() {
        for picture in all() {
            let (w, h) = (picture.width, picture.height);
            let p = &picture;
            if picture.tiles_x {
                let column = |x: u32| move |y: u32| p.pixel(x, y);
                let seam = step(h, column(w - 1), column(0));
                let before = step(h, column(w - 2), column(w - 1));
                let after = step(h, column(0), column(1));
                assert!(
                    seam <= before.max(after) * 1.5 + 0.002,
                    "{} left to right: {seam} against {before} and {after}",
                    picture.name
                );
            }
            if picture.tiles_y {
                let row = |y: u32| move |x: u32| p.pixel(x, y);
                let seam = step(w, row(h - 1), row(0));
                let before = step(w, row(h - 2), row(h - 1));
                let after = step(w, row(0), row(1));
                assert!(
                    seam <= before.max(after) * 1.5 + 0.002,
                    "{} top to bottom: {seam} against {before} and {after}",
                    picture.name
                );
            }
        }
    }

    #[test]
    fn rendering_is_the_same_every_time() {
        let glow = || all().into_iter().find(|p| p.name == "glow").expect("glow");
        let first = glow().render();
        assert_eq!(first, glow().render());
        assert_eq!(first.len(), 256 * 256);
        // Bright in the middle.
        assert!(first[128 * 256 + 128] > 250);
    }
}
