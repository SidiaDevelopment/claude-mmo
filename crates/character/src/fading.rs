//! Bodies that vanish bit by bit when the camera gets too close to them. The
//! engine draws nothing see-through, so they get holes instead: a fine grid of
//! dots, in a few steps from one hole in five dots to four.

use std::sync::Arc;

use engine::{Material, MeshData, TextureData};

/// The part of the surface that is left, step by step.
const LEFT: [f32; 5] = [0.85, 0.68, 0.5, 0.32, 0.15];
/// Dots along and across after which the grid repeats; each has another
/// moment to vanish, spread so that neighbours never go together.
const ORDER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
/// Dots along a whole texture, whatever its size.
const DOTS: u32 = 1024;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shown {
    Whole,
    /// Which of the [`steps`].
    Faded(usize),
    Nothing,
}

/// `part`: how much is to be seen, 0 to 1.
pub fn step(part: f32) -> Shown {
    if part >= 1.0 {
        return Shown::Whole;
    }
    let step = ((1.0 - part) * (LEFT.len() + 1) as f32) as usize;
    if step < LEFT.len() {
        Shown::Faded(step)
    } else {
        Shown::Nothing
    }
}

/// The same mesh with more and more holes. Only what has a texture gets them.
pub fn steps(mesh: &MeshData) -> impl Iterator<Item = MeshData> + '_ {
    let dotted: Vec<Material> = mesh
        .textured
        .iter()
        .map(|part| Material {
            texture: dotted(&part.material.texture),
            ..part.material.clone()
        })
        .collect();
    LEFT.iter().map(move |left| {
        let mut mesh = mesh.clone();
        for (part, material) in mesh.textured.iter_mut().zip(&dotted) {
            part.material = Material {
                alpha_cutoff: Some(1.0 - left),
                ..material.clone()
            };
        }
        mesh
    })
}

/// With an alpha that says when a dot vanishes.
fn dotted(texture: &TextureData) -> Arc<TextureData> {
    let (width, height) = texture.size();
    let dot = (width.max(height) / DOTS).max(1);
    let mut pixels = texture.pixels().to_vec();
    for (i, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let i = i as u32;
        let (x, y) = (i % width / dot % 4, i / width / dot % 4);
        pixel[3] = ORDER[y as usize][x as usize] * 16 + 8;
    }
    // It has as many pixels as before, so this cannot fail.
    TextureData::new(width, height, pixels).map_or_else(|_| TextureData::white(), Arc::new)
}

#[cfg(test)]
mod tests {
    use engine::Vec3;

    use super::*;

    #[test]
    fn it_vanishes_in_steps() {
        assert_eq!(step(1.0), Shown::Whole);
        assert_eq!(step(0.99), Shown::Faded(0));
        assert_eq!(step(0.5), Shown::Faded(3));
        assert_eq!(step(0.1), Shown::Nothing);
        assert_eq!(step(0.0), Shown::Nothing);
    }

    #[test]
    fn every_step_has_as_many_holes_as_it_should() {
        let texture = TextureData::new(8, 8, vec![200; 256]).unwrap();
        let cube = MeshData::cuboid(Vec3::ONE).textured(Material::new(Arc::new(texture)));
        for (mesh, left) in steps(&cube).zip(LEFT) {
            let material = &mesh.textured[0].material;
            let cutoff = material.alpha_cutoff.unwrap();
            let pixels = material.texture.pixels().as_chunks::<4>().0;
            assert!(
                pixels.iter().all(|p| p[..3] == [200; 3]),
                "its colours stay"
            );
            let stays = |p: &&[u8; 4]| f32::from(p[3]) / 255.0 >= cutoff;
            let share = pixels.iter().filter(stays).count() as f32 / pixels.len() as f32;
            assert!((share - left).abs() < 0.07, "{share} instead of {left}");
        }
    }
}
