//! The ground as it is drawn, and what covers it: `<key>.ground.png` and
//! `<key>.surface.png`. A map without them is covered by rules of the client.

use crate::Heightfield;

/// How the surface counts: its value at an edge, and steps for a metre.
const EDGE: f32 = 128.0;
const PER_METRE: f32 = 32.0;
const FREE_PER_METRE: f32 = 64.0;

/// `<key>.surface.png`, on the places of the heights. Red is how far inside a cobbled place,
/// green how far inside bare earth (128 is the edge, 32 for a metre), blue how far from the
/// next thing in which no grass grows (64 for a metre).
#[derive(Clone, PartialEq)]
pub struct Surface {
    size: [usize; 2],
    pub(crate) pixels: Vec<[u8; 3]>,
}

/// Without the pixels: there can be millions.
impl std::fmt::Debug for Surface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Surface")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Painted {
    /// Also under bridges and floors, where feet are higher.
    pub ground: Heightfield,
    pub surface: Surface,
}

impl Surface {
    pub fn from_png(png: &[u8]) -> Result<Self, String> {
        let mut reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .map_err(|e| e.to_string())?;
        let info = reader.info();
        let size = [info.width as usize, info.height as usize];
        if (info.color_type, info.bit_depth) != (png::ColorType::Rgb, png::BitDepth::Eight) {
            return Err("it must have three colours with 8 bits".into());
        }
        let mut data = vec![0; reader.output_buffer_size().ok_or("it is too large")?];
        reader.next_frame(&mut data).map_err(|e| e.to_string())?;
        Ok(Self {
            size,
            pixels: data.as_chunks::<3>().0.to_vec(),
        })
    }

    pub fn size(&self) -> [usize; 2] {
        self.size
    }

    /// `pixels`: rows along x, the first one at the smallest z.
    pub fn of(size: [usize; 2], pixels: Vec<[u8; 3]>) -> Self {
        assert_eq!(pixels.len(), size[0] * size[1]);
        Self { size, pixels }
    }

    pub fn pixels(&self) -> &[[u8; 3]] {
        &self.pixels
    }

    pub fn pixels_mut(&mut self) -> &mut [[u8; 3]] {
        &mut self.pixels
    }

    /// As [`Self::from_png`] reads it.
    pub fn to_png(&self) -> Result<Vec<u8>, String> {
        let bytes = self.pixels.as_flattened();
        png(self.size, png::ColorType::Rgb, png::BitDepth::Eight, bytes)
    }
}

/// How a place is painted: metres inside cobbles, inside bare earth, and to the next thing
/// in which nothing grows.
pub fn pixel(cobbles: f32, earth: f32, free: f32) -> [u8; 3] {
    [of_depth(cobbles), of_depth(earth), of_free(free)]
}

pub fn of_depth(metres: f32) -> u8 {
    (EDGE + PER_METRE * metres).round() as u8
}

pub fn depth_of(value: u8) -> f32 {
    (f32::from(value) - EDGE) / PER_METRE
}

pub fn of_free(metres: f32) -> u8 {
    (FREE_PER_METRE * metres).round() as u8
}

pub fn free_of(value: u8) -> f32 {
    f32::from(value) / FREE_PER_METRE
}

/// Farther than this from a thing or an edge the surface knows no difference, in metres.
pub const REACH: f32 = 4.0;

/// A picture as a file.
pub(crate) fn png(
    size: [usize; 2],
    color: png::ColorType,
    depth: png::BitDepth,
    bytes: &[u8],
) -> Result<Vec<u8>, String> {
    let mut file = Vec::new();
    let [width, height] = size.map(|side| side as u32);
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(color);
    encoder.set_depth(depth);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(bytes).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(file)
}

impl Painted {
    pub(crate) fn new(ground: Heightfield, surface: Surface) -> Result<Self, String> {
        if surface.size != ground.size() {
            return Err(
                "the pictures of the ground and of its surface are not of the same size".into(),
            );
        }
        Ok(Self { ground, surface })
    }

    /// Only what is needed for this rectangle, on the same places of the grid.
    pub(crate) fn part(&self, min: [f32; 2], max: [f32; 2]) -> Self {
        let columns = self.surface.size[0];
        let (ground, [first, last]) = self.ground.part(min, max);
        let rows = (first[1]..=last[1]).flat_map(|j| {
            let row = j * columns;
            self.surface.pixels[row + first[0]..=row + last[0]].iter()
        });
        let surface = Surface::of(ground.size(), rows.copied().collect());
        Self { ground, surface }
    }

    /// Metres inside the cobbles and inside bare earth, below 0 outside of them; not
    /// more than about 4 either way.
    pub fn depths(&self, at: [f32; 2]) -> (f32, f32) {
        let [cobbles, earth, _] = self.at(at);
        ((cobbles - EDGE) / PER_METRE, (earth - EDGE) / PER_METRE)
    }

    /// Metres to the next thing in which nothing grows, 0 in one; not more than about 4.
    pub fn free(&self, at: [f32; 2]) -> f32 {
        self.at(at)[2] / FREE_PER_METRE
    }

    /// Smooth between the places; beyond the picture as at its edge.
    fn at(&self, at: [f32; 2]) -> [f32; 3] {
        let (min, max) = self.ground.bounds();
        let size = self.surface.size;
        let place = [0, 1].map(|i| {
            let last = (size[i] - 1) as f32;
            let place = ((at[i] - min[i]) / (max[i] - min[i]) * last).clamp(0.0, last);
            (place as usize, place - place.floor())
        });
        let [(x, along), (z, across)] = place;
        let pixel = |i: usize, j: usize| {
            let index = (z + j).min(size[1] - 1) * size[0] + (x + i).min(size[0] - 1);
            let found = self.surface.pixels.get(index).copied();
            found.unwrap_or_default().map(f32::from)
        };
        let [a, b, c, d] = [pixel(0, 0), pixel(1, 0), pixel(0, 1), pixel(1, 1)];
        [0, 1, 2].map(|i| {
            let (near, far) = (a[i] + along * (b[i] - a[i]), c[i] + along * (d[i] - c[i]));
            near + across * (far - near)
        })
    }
}
