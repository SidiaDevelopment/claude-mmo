//! Previews of the layered magic circles for looking at, not for the game:
//! the four layers of each design laid on top of each other, coloured like
//! fire on a dark ground, with the letter of the design in the corner.

use std::path::Path;

use anyhow::Context;
use engine::Vec2;

use super::runes::{layers, LETTERS};
use super::sdf::{segment, Ink, CRISP};
use super::{Paint, Picture};

/// Width of one design on the sheet, three to a row.
const CELL: u32 = 800;
/// Width of the picture of a single design.
const SINGLE: u32 = 1024;

/// The capital letters A to F as lines in a box from 0 to 1, +Y up.
const CAPITALS: [&[&[[f32; 2]]]; 6] = [
    &[
        &[[0.0, 0.0], [0.5, 1.0], [1.0, 0.0]],
        &[[0.2, 0.4], [0.8, 0.4]],
    ],
    &[&[
        [0.0, 0.5],
        [0.6, 0.5],
        [0.85, 0.63],
        [0.85, 0.87],
        [0.6, 1.0],
        [0.0, 1.0],
        [0.0, 0.0],
        [0.65, 0.0],
        [0.92, 0.13],
        [0.92, 0.37],
        [0.6, 0.5],
    ]],
    &[&[
        [0.92, 0.8],
        [0.65, 1.0],
        [0.3, 1.0],
        [0.0, 0.72],
        [0.0, 0.28],
        [0.3, 0.0],
        [0.65, 0.0],
        [0.92, 0.2],
    ]],
    &[&[
        [0.0, 0.0],
        [0.0, 1.0],
        [0.5, 1.0],
        [0.9, 0.72],
        [0.9, 0.28],
        [0.5, 0.0],
        [0.0, 0.0],
    ]],
    &[
        &[[0.85, 1.0], [0.0, 1.0], [0.0, 0.0], [0.85, 0.0]],
        &[[0.0, 0.5], [0.6, 0.5]],
    ],
    &[
        &[[0.85, 1.0], [0.0, 1.0], [0.0, 0.0]],
        &[[0.0, 0.5], [0.6, 0.5]],
    ],
];

/// All four layers of a design in one picture, and its letter top left.
fn composite(design: usize) -> Paint {
    let layers = layers(design);
    Box::new(move |uv| {
        let circle = layers
            .iter()
            .map(|layer| (layer.paint)(uv))
            .fold(0.0, f32::max);
        // The letter: 0.05 wide and 0.08 high, in the corner no circle reaches.
        let in_box = Vec2::new((uv.x - 0.04) / 0.05, (0.12 - uv.y) / 0.08);
        let mut ink = Ink::new(in_box);
        for line in CAPITALS[design] {
            for pair in line.windows(2) {
                ink.stroke(segment(in_box, pair[0].into(), pair[1].into()), 0.07);
            }
        }
        // The halo of [`CRISP`] is made for the scale of a whole picture.
        let letter = if ink.light(CRISP) > 0.99 { 1.0 } else { 0.0 };
        circle.max(letter)
    })
}

/// Orange-red light on a dark ground, white where it is brightest.
fn fire(value: u8) -> [u8; 3] {
    const GROUND: [f32; 3] = [0.035, 0.03, 0.05];
    let v = f32::from(value) / 255.0;
    let light = [(v * 1.2).min(1.0), v.powf(1.7) * 0.6, v.powi(4) * 0.3];
    [0, 1, 2].map(|c| ((GROUND[c] + (1.0 - GROUND[c]) * light[c]) * 255.0).round() as u8)
}

fn png(width: u32, height: u32, rgb: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgb)?;
    writer.finish()?;
    Ok(file)
}

fn write(folder: &Path, name: &str, bytes: &[u8]) -> anyhow::Result<()> {
    let path = folder.join(name);
    std::fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;
    println!("{}", path.display());
    Ok(())
}

/// Writes `rune_a.png` to `rune_f.png` and `sheet.png` (all six, three to a
/// row) into `folder`.
pub fn write_rune_sheet(folder: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(folder).with_context(|| format!("creating {}", folder.display()))?;
    let (columns, rows) = (3, 2);
    let (width, height) = (CELL * columns, CELL * rows);
    let mut sheet = vec![0u8; (width * height * 3) as usize];
    for (design, letter) in LETTERS.iter().enumerate() {
        let single = Picture::new("preview", SINGLE, SINGLE, composite(design)).render();
        let rgb: Vec<u8> = single.iter().flat_map(|&v| fire(v)).collect();
        write(
            folder,
            &format!("rune_{letter}.png"),
            &png(SINGLE, SINGLE, &rgb)?,
        )?;

        let cell = Picture::new("preview", CELL, CELL, composite(design)).render();
        let (left, top) = (
            design as u32 % columns * CELL,
            design as u32 / columns * CELL,
        );
        for (i, &value) in cell.iter().enumerate() {
            let (x, y) = (left + i as u32 % CELL, top + i as u32 / CELL);
            let at = ((y * width + x) * 3) as usize;
            sheet[at..at + 3].copy_from_slice(&fire(value));
        }
    }
    write(folder, "sheet.png", &png(width, height, &sheet)?)
}
