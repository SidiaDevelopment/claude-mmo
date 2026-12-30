//! Which area of a large map a place belongs to.
//!
//! A large map is cut into areas, and each area is run by a core of its own. Everything that has
//! to know which core a place belongs to asks here, so the shape of the areas can change in one
//! place. For now the cut is a grid of equal rectangles over the playable rectangle of the map.

use crate::MapDef;

/// The key of the one map that is cut into areas, for the test.
pub const WORLD_KEY: &str = "world";

/// The overlap zone: a player keeps its core while it is not farther than this outside of the
/// area of that core, whatever it does. So whoever wiggles across a border, or walks along it,
/// does not go from core to core. After a handover the same holds the other way round.
///
/// These depths, the view distance and what a player walks while it is being handed over
/// have to fit into how far a core knows its neighbours; that is worked out from them in the
/// core (`sim/border`).
pub const KEEP: f32 = 20.0;
/// Somebody in a fight is kept up to here, and handed over when the fight is over.
pub const KEEP_FIGHTING: f32 = 60.0;
/// For so long after a handover there is no other, unless the player is farther outside
/// than [`KEEP_FIGHTING`].
pub const KEEP_AFTER_HANDOVER_SECS: u32 = 3;

/// How a map is cut into areas. Areas are numbered row by row: `index = row * columns + column`,
/// column along +x, row along +z.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AreaGrid {
    pub columns: u8,
    pub rows: u8,
    pub min: [f32; 2],
    pub max: [f32; 2],
}

impl AreaGrid {
    /// The cut of this map. None: the map is one piece and one core runs all of it.
    pub fn of(map: &MapDef) -> Option<Self> {
        (map.key == WORLD_KEY).then_some(Self {
            columns: 3,
            rows: 3,
            min: map.min,
            max: map.max,
        })
    }

    pub fn count(&self) -> u8 {
        self.columns * self.rows
    }

    /// The area this place belongs to. Places outside the map belong to the nearest area.
    pub fn index_at(&self, x: f32, z: f32) -> u8 {
        let column = Self::step(x, self.min[0], self.max[0], self.columns);
        let row = Self::step(z, self.min[1], self.max[1], self.rows);
        row * self.columns + column
    }

    /// The rectangle of an area, as (min, max) in [x, z].
    pub fn rect(&self, index: u8) -> ([f32; 2], [f32; 2]) {
        let (column, row) = (index % self.columns, index / self.columns);
        let width = (self.max[0] - self.min[0]) / f32::from(self.columns);
        let depth = (self.max[1] - self.min[1]) / f32::from(self.rows);
        let min = [
            self.min[0] + width * f32::from(column),
            self.min[1] + depth * f32::from(row),
        ];
        (min, [min[0] + width, min[1] + depth])
    }

    /// From a place to the nearest ground of an area, 0 within it.
    pub fn distance_to(&self, area: u8, x: f32, z: f32) -> f32 {
        let (min, max) = self.rect(area);
        let beyond = |v: f32, min: f32, max: f32| (min - v).max(v - max).max(0.0);
        beyond(x, min[0], max[0]).hypot(beyond(z, min[1], max[1]))
    }

    /// How far inside its own area a place is: the distance to the nearest edge shared with
    /// another area. Edges of the map itself do not count.
    pub fn depth_inside(&self, x: f32, z: f32) -> f32 {
        let index = self.index_at(x, z);
        let (min, max) = self.rect(index);
        let (column, row) = (index % self.columns, index / self.columns);
        let mut depth = f32::INFINITY;
        if column > 0 {
            depth = depth.min(x - min[0]);
        }
        if column + 1 < self.columns {
            depth = depth.min(max[0] - x);
        }
        if row > 0 {
            depth = depth.min(z - min[1]);
        }
        if row + 1 < self.rows {
            depth = depth.min(max[1] - z);
        }
        depth
    }

    /// The areas, other than its own, that have ground within `reach` of this place.
    pub fn near(&self, x: f32, z: f32, reach: f32) -> Vec<u8> {
        let own = self.index_at(x, z);
        let mut found = Vec::new();
        for dz in [-reach, 0.0, reach] {
            for dx in [-reach, 0.0, reach] {
                let (px, pz) = (x + dx, z + dz);
                if px < self.min[0] || px > self.max[0] || pz < self.min[1] || pz > self.max[1] {
                    continue;
                }
                let index = self.index_at(px, pz);
                if index != own && !found.contains(&index) {
                    found.push(index);
                }
            }
        }
        found
    }

    fn step(value: f32, min: f32, max: f32, parts: u8) -> u8 {
        let share = ((value - min) / (max - min)).clamp(0.0, 0.999_999);
        (share * f32::from(parts)) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::AreaGrid;

    fn grid() -> AreaGrid {
        AreaGrid {
            columns: 3,
            rows: 3,
            min: [0.0, 0.0],
            max: [1536.0, 1536.0],
        }
    }

    #[test]
    fn places_fall_into_their_area() {
        let grid = grid();
        assert_eq!(grid.index_at(10.0, 10.0), 0);
        assert_eq!(grid.index_at(600.0, 10.0), 1);
        assert_eq!(grid.index_at(10.0, 600.0), 3);
        assert_eq!(grid.index_at(1535.0, 1535.0), 8);
        assert_eq!(grid.index_at(-50.0, 9999.0), 6);
    }

    #[test]
    fn near_a_corner_three_other_areas_are_near() {
        let grid = grid();
        assert_eq!(grid.near(500.0, 500.0, 80.0).len(), 3);
        assert!(grid.near(256.0, 256.0, 80.0).is_empty());
        assert!((grid.depth_inside(500.0, 256.0) - 12.0).abs() < 0.01);
        assert_eq!(grid.distance_to(0, 500.0, 500.0), 0.0);
        assert!((grid.distance_to(4, 509.0, 508.0) - 5.0).abs() < 0.01);
    }
}
