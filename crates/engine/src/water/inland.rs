//! Fresh water at heights of its own: streams and ponds, besides the sea.

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3};

use crate::ModelError;

/// Triangles that are looked for on the screen together.
const PIECE: usize = 96;

/// A point on the surface of [`InlandWater`].
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub struct InlandVertex {
    /// In the world.
    pub position: Vec3,
    /// Metres along the way the water flows and across it: where ripples and foam are.
    pub along: Vec2,
    /// Where the water flows to in the world, along X and Z; length 1, also where it
    /// stands still.
    pub way: Vec2,
    /// 0 stands still, 1 flows as fast as somebody strolls.
    pub flow: f32,
    /// How white it is, from 0 to 1: rapids.
    pub white: f32,
}

/// Streams and ponds: a mesh that is drawn with [`Water`](crate::Water), whose
/// quality it has. It has no waves and wets nothing. Where the ground comes near to
/// the surface it fades away, so let it reach a little into its banks.
#[derive(Debug, Clone)]
pub struct InlandWater {
    vertices: Vec<InlandVertex>,
    indices: Vec<u32>,
    /// Corners of the boxes around its pieces.
    pieces: Vec<(Vec3, Vec3)>,
}

impl InlandWater {
    /// `indices`: triangles, counter-clockwise from above.
    pub fn new(vertices: Vec<InlandVertex>, indices: Vec<u32>) -> Result<Self, ModelError> {
        let invalid = |reason: &str| Err(ModelError::InvalidMesh(reason.into()));
        if indices.is_empty() || !indices.len().is_multiple_of(3) {
            return invalid("a stream or pond needs triangles");
        }
        let finite = |v: &InlandVertex| bytemuck::cast_ref::<_, [f32; 9]>(v).map(f32::is_finite);
        if !vertices.iter().all(|v| finite(v) == [true; 9]) {
            return invalid("a stream or pond has a number that is not finite");
        }
        let mut pieces = Vec::new();
        for piece in indices.chunks(PIECE * 3) {
            let mut around = (Vec3::INFINITY, Vec3::NEG_INFINITY);
            for index in piece {
                let Some(vertex) = vertices.get(*index as usize) else {
                    return invalid("a stream or pond refers to a vertex it does not have");
                };
                around = (around.0.min(vertex.position), around.1.max(vertex.position));
            }
            pieces.push(around);
        }
        Ok(Self {
            vertices,
            indices,
            pieces,
        })
    }

    pub fn vertices(&self) -> &[InlandVertex] {
        &self.vertices
    }

    pub fn indices(&self) -> &[u32] {
        &self.indices
    }

    pub(crate) fn pieces(&self) -> &[(Vec3, Vec3)] {
        &self.pieces
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_shapes_are_refused() {
        let vertex = |x: f32, z: f32| InlandVertex {
            position: Vec3::new(x, 1.0, z),
            along: Vec2::new(x, z),
            way: Vec2::X,
            flow: 1.0,
            white: 0.0,
        };
        let corners = vec![vertex(0.0, 0.0), vertex(0.0, 2.0), vertex(3.0, 0.0)];
        let water = InlandWater::new(corners.clone(), vec![0, 1, 2]).unwrap();
        let around = (Vec3::new(0.0, 1.0, 0.0), Vec3::new(3.0, 1.0, 2.0));
        assert_eq!(water.pieces(), [around]);
        assert!(InlandWater::new(corners.clone(), vec![0, 1, 3]).is_err());
        assert!(InlandWater::new(corners.clone(), vec![0, 1]).is_err());
        let mut broken = corners;
        broken[1].flow = f32::NAN;
        assert!(InlandWater::new(broken, vec![0, 1, 2]).is_err());
    }
}
