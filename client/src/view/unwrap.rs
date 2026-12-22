//! Lays the sides of a mesh made of upright and level rectangles next to each
//! other on a square, without overlap: the second set of texture coordinates,
//! for a light map.

use engine::{MeshData, Vec2, Vec3};

/// Free space around each piece in metres, so that light does not leak from
/// one piece into the next.
pub const PADDING: f32 = 0.1;
/// Pieces are not joined to something longer than this.
const LONGEST: f32 = 16.0;

#[derive(Clone, Copy)]
struct Rect {
    lo: Vec2,
    hi: Vec2,
}

impl Rect {
    fn join(self, other: Self) -> Self {
        Self {
            lo: self.lo.min(other.lo),
            hi: self.hi.max(other.hi),
        }
    }

    fn size(self) -> Vec2 {
        self.hi - self.lo
    }

    /// Whether the two have a piece of an edge in common, not just a corner.
    fn touches(self, other: Self) -> bool {
        let common = self.hi.min(other.hi) - self.lo.max(other.lo);
        common.min_element() > -1e-3 && common.max_element() > 1e-2
    }
}

/// Coordinates of a point in the plane that its side lies in.
fn flat(position: Vec3, normal: Vec3) -> Vec2 {
    if normal.y.abs() > 0.5 {
        Vec2::new(position.x, position.z)
    } else if normal.x.abs() > 0.5 {
        Vec2::new(position.z, -position.y)
    } else {
        Vec2::new(position.x, -position.y)
    }
}

/// Sets `lightmap_uv` of a mesh in which every four vertices are a rectangle
/// that looks along an axis. Sides that continue each other stay together, so
/// that the light has no seams there. Returns how many metres of surface 0..1
/// covers, the same in both directions.
pub fn unwrap(mesh: &mut MeshData) -> f32 {
    let quads: Vec<(Vec3, f32, Rect)> = mesh
        .vertices
        .as_chunks::<4>()
        .0
        .iter()
        .map(|quad| {
            let normal = Vec3::from(quad[0].normal);
            let corners = quad.map(|v| flat(v.position.into(), normal));
            let first = Rect {
                lo: corners[0],
                hi: corners[0],
            };
            let rect = corners
                .iter()
                .fold(first, |r, c| r.join(Rect { lo: *c, hi: *c }));
            (normal, normal.dot(quad[0].position.into()), rect)
        })
        .collect();

    // Each piece knows its rectangles.
    let mut pieces: Vec<(Vec<usize>, Rect)> = Vec::new();
    let mut used = vec![false; quads.len()];
    for first in 0..quads.len() {
        if used[first] {
            continue;
        }
        used[first] = true;
        let (normal, plane, mut around) = quads[first];
        let mut members = vec![first];
        let mut next = 0;
        while let Some(&member) = members.get(next) {
            next += 1;
            for (i, (n, p, rect)) in quads.iter().enumerate().skip(first + 1) {
                let same_plane = *n == normal && (p - plane).abs() < 1e-3;
                if used[i] || !same_plane || !rect.touches(quads[member].2) {
                    continue;
                }
                let joined = around.join(*rect);
                if joined.size().max_element() <= LONGEST {
                    used[i] = true;
                    around = joined;
                    members.push(i);
                }
            }
        }
        pieces.push((members, around));
    }

    let outer = |piece: &(Vec<usize>, Rect)| piece.1.size() + 2.0 * PADDING;
    // Rows of similar height waste little. Stable, so always the same order.
    pieces.sort_by(|a, b| outer(b).y.total_cmp(&outer(a).y));
    let area: f32 = pieces.iter().map(|p| outer(p).element_product()).sum();
    let widest = pieces.iter().map(|p| outer(p).x).fold(0.0, f32::max);
    let mut side = area.sqrt().max(widest).max(0.1);
    let places = loop {
        if let Some(places) = in_rows(pieces.iter().map(outer), side) {
            break places;
        }
        side *= 1.02;
    };
    for ((members, around), place) in pieces.iter().zip(places) {
        for member in members {
            let normal = quads[*member].0;
            for vertex in &mut mesh.vertices[member * 4..member * 4 + 4] {
                let inside = flat(vertex.position.into(), normal) - around.lo;
                vertex.lightmap_uv = ((place + PADDING + inside) / side).to_array();
            }
        }
    }
    side
}

/// Places rectangles from left to right in rows, or `None` if they need more
/// than a square of this size.
fn in_rows(sizes: impl Iterator<Item = Vec2>, side: f32) -> Option<Vec<Vec2>> {
    let mut at = Vec2::ZERO;
    let mut row = 0.0f32;
    let mut places = Vec::new();
    for size in sizes {
        if at.x + size.x > side {
            at = Vec2::new(0.0, at.y + row);
            row = 0.0;
        }
        if at.x + size.x > side || at.y + size.y > side {
            return None;
        }
        places.push(at);
        at.x += size.x;
        row = row.max(size.y);
    }
    Some(places)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The light map area of each rectangle of the mesh.
    fn areas(mesh: &MeshData) -> Vec<Rect> {
        let quads = mesh.vertices.as_chunks::<4>().0.iter();
        quads
            .map(|quad| {
                let uv = quad.map(|v| Vec2::from(v.lightmap_uv));
                Rect {
                    lo: uv.iter().fold(uv[0], |a, b| a.min(*b)),
                    hi: uv.iter().fold(uv[0], |a, b| a.max(*b)),
                }
            })
            .collect()
    }

    /// Fails if two rectangles share a part of the light map.
    pub fn assert_no_overlap(mesh: &MeshData) {
        let areas = areas(mesh);
        for (i, a) in areas.iter().enumerate() {
            assert!(a.lo.min_element() >= 0.0 && a.hi.max_element() <= 1.0);
            assert!(a.size().min_element() > 0.0, "empty: {i}");
            for (j, b) in areas.iter().enumerate().skip(i + 1) {
                let common = a.hi.min(b.hi) - a.lo.max(b.lo);
                assert!(common.min_element() < 1e-5, "{i} and {j} overlap");
            }
        }
    }

    #[test]
    fn neighbours_stay_together() {
        // Two halves of one floor, and another one higher up.
        let mut mesh = MeshData::default();
        for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)] {
            mesh.push_quad([
                Vec3::new(x, y, 1.0),
                Vec3::new(x + 1.0, y, 1.0),
                Vec3::new(x + 1.0, y, 0.0),
                Vec3::new(x, y, 0.0),
            ]);
        }
        let metres = unwrap(&mut mesh);
        assert_no_overlap(&mesh);
        let areas = areas(&mesh);
        assert!((areas[0].hi.x - areas[1].lo.x).abs() < 1e-5);
        assert!((areas[0].size() * metres - 1.0).length() < 1e-4);
        let apart = (areas[2].lo - areas[0].lo).abs().max_element();
        assert!(apart * metres > 1.0 + PADDING);
    }
}
