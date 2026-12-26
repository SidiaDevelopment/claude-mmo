//! Prepares the maps of a [`Detail`] for the graphics device: all of them are
//! made into one picture, whatever their sizes, and that one is kept as two
//! pictures of two numbers each, which can be compressed.

use super::texture::Mips;
use crate::color::srgb_to_linear;
use crate::import::Form;
use crate::{Detail, TextureData};

/// Below this, highlights become points that flicker.
const SMOOTHEST: f32 = 0.08;

/// The last number for each place.
pub(super) enum Last {
    Metallic,
    /// Of the height map; without one, how bright this colour is, or nothing.
    Height(Option<LinearColor>),
}

/// A colour texture whose brightness stands in for a height map.
pub(super) struct LinearColor(pub std::sync::Arc<TextureData>);

/// Direction to the right and up, roughness, and [`Last`]. The first two are
/// stored with 0 at 128.
pub(super) fn pack(detail: &Detail, last: &Last) -> Mips {
    let normal = detail.normal.as_ref();
    let shine = detail.metallic_roughness.as_deref();
    let height = match last {
        Last::Metallic => None,
        Last::Height(_) => detail.height.as_ref().map(|h| &*h.texture),
    };
    let bright = match last {
        Last::Height(Some(color)) if height.is_none() => Some(&*color.0),
        _ => None,
    };
    let sources = [normal.map(|n| &*n.texture), shine, height, bright];
    let (width, height_) = sources
        .iter()
        .flatten()
        .fold((1, 1), |(w, h), t| (w.max(t.size().0), h.max(t.size().1)));
    let mut pixels = Vec::with_capacity(width as usize * height_ as usize * 4);
    for y in 0..height_ {
        for x in 0..width {
            let read = |texture: Option<&TextureData>| {
                texture.map(|t| sample(t, (x, y), (width, height_)))
            };
            let [right, up] = match (normal, read(sources[0])) {
                (Some(normal), Some(color)) => {
                    let [r, g, b, _] = color.map(|c| (c - 128.0) / 127.0);
                    let (right, up) = (r * normal.scale, g * normal.scale);
                    let length = (right * right + up * up + b * b).sqrt().max(1e-3);
                    [right / length, up / length]
                }
                _ => [0.0; 2],
            };
            let shine = read(shine).unwrap_or([255.0; 4]);
            let roughness = detail.roughness * shine[1] / 255.0;
            let last = match last {
                Last::Metallic => detail.metallic * shine[2] / 255.0,
                Last::Height(_) => match (read(height), read(bright)) {
                    (Some(height), _) => height[0] / 255.0,
                    (None, Some([r, g, b, _])) => {
                        let [r, g, b] = [r, g, b].map(|c| srgb_to_linear(c / 255.0));
                        (0.3 * r + 0.6 * g + 0.1 * b).sqrt()
                    }
                    (None, None) => 0.0,
                },
            };
            pixels.extend(encode(right, up, roughness.max(SMOOTHEST), last));
        }
    }
    let mut mips = Mips::build((width, height_), pixels, halve);
    mips.keep = sources.iter().flatten().all(|texture| texture.is_sound());
    mips
}

/// The picture of [`pack`] as two: the direction, and the roughness with the
/// last number. Compressed in one, each number would leave its blocks in
/// the others, and they would show in the light.
pub(super) fn split(packed: &Mips) -> [Mips; 2] {
    let pixels = packed.pixels.as_chunks::<4>().0;
    let part = |from: usize| Mips {
        size: packed.size,
        count: packed.count,
        pixels: pixels.iter().flat_map(|p| [p[from], p[from + 1]]).collect(),
        form: Form::Rg,
        keep: packed.keep,
    };
    [part(0), part(2)]
}

fn encode(right: f32, up: f32, roughness: f32, last: f32) -> [u8; 4] {
    let part = |c: f32| (c * 255.0).round() as u8;
    let direction = |c: f32| (c * 127.0 + 128.0).round() as u8;
    [direction(right), direction(up), part(roughness), part(last)]
}

/// The place of pixel `at` of a picture with the size `of` in another one,
/// which repeats.
fn sample(texture: &TextureData, at: (u32, u32), of: (u32, u32)) -> [f32; 4] {
    let (width, height) = texture.size();
    let pixels = texture.pixels().as_chunks::<4>().0;
    let pixel = |x: u32, y: u32| pixels[(y * width + x) as usize].map(f32::from);
    if (width, height) == of {
        return pixel(at.0, at.1);
    }
    // The two neighbours in one direction and how close the second one is.
    let place = |at: u32, of: u32, size: u32| {
        let place = (at as f32 + 0.5) * size as f32 / of as f32 - 0.5;
        let first = (place.floor() as i64).rem_euclid(i64::from(size)) as u32;
        (first, (first + 1) % size, place - place.floor())
    };
    let (x0, x1, fx) = place(at.0, of.0, width);
    let (y0, y1, fy) = place(at.1, of.1, height);
    let corners = [pixel(x0, y0), pixel(x1, y0), pixel(x0, y1), pixel(x1, y1)];
    std::array::from_fn(|c| {
        let [a, b, d, e] = corners.map(|corner| corner[c]);
        let (top, bottom) = (a + (b - a) * fx, d + (e - d) * fx);
        top + (bottom - top) * fy
    })
}

/// Half as large. Bumps that get too small to be seen make the surface rougher
/// instead; otherwise distant ground would glitter.
fn halve(pixels: &[u8], (width, height): (u32, u32)) -> Vec<u8> {
    let pixels = pixels.as_chunks::<4>().0;
    let (w, h) = (width as usize, height as usize);
    let mut half = Vec::with_capacity(pixels.len() + 4);
    for y in 0..(h / 2).max(1) {
        let rows = [y * 2 * w, (y * 2 + 1).min(h - 1) * w];
        for x in 0..(w / 2).max(1) {
            let columns = [x * 2, (x * 2 + 1).min(w - 1)];
            let (mut direction, mut spread, mut last) = ([0.0f32; 3], 0.0, 0.0);
            for row in rows {
                for column in columns {
                    let [r, u, rough, l] = pixels[row + column].map(f32::from);
                    let (r, u) = ((r - 128.0) / 127.0, (u - 128.0) / 127.0);
                    let out = (1.0 - r * r - u * u).max(0.0).sqrt();
                    for (sum, c) in direction.iter_mut().zip([r, u, out]) {
                        *sum += c / 4.0;
                    }
                    spread += (rough / 255.0).powi(4) / 4.0;
                    last += l / (4.0 * 255.0);
                }
            }
            let [r, u, out] = direction;
            let length = (r * r + u * u + out * out).sqrt().max(1e-3);
            // The more the directions differ, the shorter their average.
            // Rounding alone also shortens it a little.
            let differ = (1.0 / length - 1.0 - 2e-4).max(0.0);
            let roughness = (spread + differ).min(1.0).sqrt().sqrt();
            half.extend(encode(r / length, u / length, roughness, last));
        }
    }
    half
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{HeightMap, NormalMap};

    fn picture(side: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Arc<TextureData> {
        let pixels = (0..side * side).flat_map(|i| pixel(i % side, i / side));
        Arc::new(TextureData::new(side, side, pixels.collect()).unwrap())
    }

    fn first(mips: &Mips) -> [u8; 4] {
        mips.pixels.as_chunks::<4>().0[0]
    }

    #[test]
    fn nothing_given_is_flat_and_matte() {
        let mips = pack(&Detail::default(), &Last::Metallic);
        assert_eq!(
            (mips.size, &mips.pixels[..]),
            ((1, 1), &[128, 128, 255, 0][..])
        );
    }

    #[test]
    fn maps_of_different_sizes_become_one() {
        let detail = Detail {
            normal: Some(NormalMap {
                texture: picture(4, |_, _| [128, 128, 255, 255]),
                scale: 2.0,
            }),
            roughness: 0.5,
            metallic: 1.0,
            metallic_roughness: Some(picture(2, |_, _| [0, 200, 255, 255])),
            height: None,
        };
        let mips = pack(&detail, &Last::Metallic);
        assert_eq!((mips.size, mips.count), ((4, 4), 3));
        for pixel in mips.pixels.as_chunks::<4>().0 {
            assert_eq!(*pixel, [128, 128, 100, 255]);
        }
    }

    #[test]
    fn the_two_pictures_have_all_four_numbers() {
        let detail = Detail {
            normal: Some(NormalMap {
                texture: picture(2, |x, y| [100 + x as u8, 150 + y as u8, 255, 255]),
                scale: 1.0,
            }),
            roughness: 0.5,
            metallic: 1.0,
            ..Detail::default()
        };
        let packed = pack(&detail, &Last::Metallic);
        let [lean, rest] = split(&packed);
        assert_eq!((lean.size, lean.count, rest.count), ((2, 2), 2, 2));
        let (lean, rest) = (
            lean.pixels.as_chunks::<2>().0,
            rest.pixels.as_chunks::<2>().0,
        );
        assert_eq!(lean.len(), 5);
        for (i, pixel) in packed.pixels.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!([lean[i], rest[i]].concat(), pixel);
        }
    }

    #[test]
    fn distant_bumps_make_it_rougher() {
        // Leaning to the left and to the right in turn.
        let bumps = |lean: u8| Detail {
            normal: Some(NormalMap {
                texture: picture(8, move |x, _| {
                    [[128 - lean, 128 + lean][x as usize % 2], 128, 230, 255]
                }),
                scale: 1.0,
            }),
            roughness: 0.3,
            ..Detail::default()
        };
        let last = |lean| {
            let mips = pack(&bumps(lean), &Last::Metallic);
            assert_eq!(first(&mips)[2], 77);
            *mips.pixels.as_chunks::<4>().0.last().unwrap()
        };
        let (flat, small, large) = (last(0), last(20), last(70));
        assert!(flat[2].abs_diff(77) <= 1);
        assert!(small[2] > 77 + 10 && large[2] > small[2] + 20);
        assert!(large[0].abs_diff(128) <= 1);
    }

    #[test]
    fn height_is_the_map_or_the_brightness() {
        let color = || LinearColor(picture(1, |_, _| [255; 4]));
        let mut detail = Detail::default();
        let height = |detail: &Detail, color| first(&pack(detail, &Last::Height(color)))[3];
        assert_eq!(height(&detail, None), 0);
        assert_eq!(height(&detail, Some(color())), 255);
        detail.height = Some(HeightMap {
            texture: picture(1, |_, _| [77, 0, 0, 255]),
            metres: 0.1,
            level: 0.5,
        });
        assert_eq!(height(&detail, Some(color())), 77);
    }
}
