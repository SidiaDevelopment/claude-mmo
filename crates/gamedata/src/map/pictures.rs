//! The pictures of the ground of a map as something that is worked on: what differs between
//! two states of them, the way back from a change, and writing them.

use std::path::Path;
use std::sync::Arc;

use super::file::Ground;
use super::painted::Painted;
use super::Draft;
use crate::{Heightfield, Terrain};

/// The heights where one walks, and the ground as it is drawn with what covers it.
#[derive(Clone, Debug, Default)]
pub struct Pictures {
    pub terrain: Option<Arc<Terrain>>,
    pub painted: Option<Arc<Painted>>,
}

/// Places of the grid from the first up to the last, both included: [column, row].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cells {
    pub first: [usize; 2],
    pub last: [usize; 2],
}

/// Where two states differ. None: nowhere.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// How high it is, walked or drawn.
    pub heights: Option<Cells>,
    /// Cobbles and earth.
    pub cover: Option<Cells>,
    /// Where grass grows, only.
    pub grass: Option<Cells>,
    /// There are pictures now where there were none, or others of another size.
    pub all: bool,
}

impl Cells {
    fn of(at: [usize; 2]) -> Self {
        Self {
            first: at,
            last: at,
        }
    }

    pub fn with(self, other: Self) -> Self {
        Self {
            first: [0, 1].map(|i| self.first[i].min(other.first[i])),
            last: [0, 1].map(|i| self.last[i].max(other.last[i])),
        }
    }

    fn width(&self) -> usize {
        self.last[0] + 1 - self.first[0]
    }

    fn len(&self) -> usize {
        self.width() * (self.last[1] + 1 - self.first[1])
    }

    /// The corners on the map, [x, z].
    pub fn area(&self, grid: &Heightfield) -> ([f32; 2], [f32; 2]) {
        let at = |[i, j]: [usize; 2]| grid.position(i, j);
        (at(self.first), at(self.last))
    }
}

fn join(a: Option<Cells>, b: Option<Cells>) -> Option<Cells> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.with(b)),
        (a, b) => a.or(b),
    }
}

/// Where two lists of rows differ.
fn difference<T: PartialEq>(
    old: &[T],
    new: &[T],
    columns: usize,
    differ: impl Fn(&T, &T) -> bool,
) -> Option<Cells> {
    let mut found: Option<Cells> = None;
    let rows = old.chunks(columns).zip(new.chunks(columns)).enumerate();
    for (j, (old, new)) in rows {
        // Most rows are equal, and that is seen quickly.
        if old == new {
            continue;
        }
        let differs = |i: &usize| differ(&old[*i], &new[*i]);
        let first = (0..old.len()).find(differs);
        let last = (0..old.len()).rev().find(differs);
        if let Some((first, last)) = first.zip(last) {
            found = join(
                found,
                Some(Cells::of([first, j]).with(Cells::of([last, j]))),
            );
        }
    }
    found
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Together with other changes of the same pictures.
    pub fn with(self, other: Self) -> Self {
        Self {
            heights: join(self.heights, other.heights),
            cover: join(self.cover, other.cover),
            grass: join(self.grass, other.grass),
            all: self.all || other.all,
        }
    }
}

impl Pictures {
    pub fn of(draft: &Draft) -> Self {
        Self {
            terrain: draft.terrain.clone(),
            painted: draft.painted.clone(),
        }
    }

    /// Whether both are the very same, without looking into them.
    pub fn is(&self, other: &Self) -> bool {
        fn same<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
            match (a, b) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
        }
        same(&self.terrain, &other.terrain) && same(&self.painted, &other.painted)
    }

    /// Where the places are that all of the pictures have in common.
    pub fn grid(&self) -> Option<&Heightfield> {
        self.terrain.as_deref().map(Terrain::heights)
    }

    /// How the other one, which comes after this one, differs from it.
    pub fn changes(&self, after: &Self) -> Changes {
        if self.is(after) {
            return Changes::default();
        }
        let all = Changes {
            all: true,
            ..Changes::default()
        };
        let (Some(old), Some(new)) = (&self.terrain, &after.terrain) else {
            return all;
        };
        if old.heights().bounds() != new.heights().bounds()
            || old.heights().size() != new.heights().size()
            || old.water_level() != new.water_level()
            || self.painted.is_some() != after.painted.is_some()
        {
            return all;
        }
        let columns = old.heights().size()[0];
        let heights = |old: &Heightfield, new: &Heightfield| {
            difference(old.samples(), new.samples(), columns, |a, b| a != b)
        };
        let mut changes = Changes::default();
        if !Arc::ptr_eq(old, new) {
            changes.heights = heights(old.heights(), new.heights());
        }
        if let (Some(old), Some(new)) = (&self.painted, &after.painted) {
            if !Arc::ptr_eq(old, new) {
                changes.heights = join(changes.heights, heights(&old.ground, &new.ground));
                let (old, new) = (&old.surface.pixels, &new.surface.pixels);
                changes.cover = difference(old, new, columns, |a, b| a[..2] != b[..2]);
                changes.grass = difference(old, new, columns, |a, b| a[2] != b[2]);
            }
        }
        changes
    }

    /// Writes them. A picture that the map has no more is deleted, and one that is as in
    /// `there`, which the folder has, stays as it is, byte by byte.
    pub fn write(
        &self,
        there: &Self,
        folder: &Path,
        key: &str,
        ground: Option<&Ground>,
    ) -> Result<(), String> {
        let range = ground.map_or([0.0, 1.0], |ground| [ground.low, ground.high]);
        let heights = |field: &Heightfield| field.to_png(range);
        let terrain = self.terrain.as_ref().map(|t| heights(t.heights()));
        let drawn = self.painted.as_ref().map(|p| heights(&p.ground));
        let surface = self.painted.as_ref().map(|p| p.surface.to_png());
        let same = |a: &Heightfield, b: &Heightfield| {
            (a.bounds(), a.size(), a.samples()) == (b.bounds(), b.size(), b.samples())
        };
        let walked = self.terrain.as_ref().zip(there.terrain.as_ref());
        let painted = self.painted.as_ref().zip(there.painted.as_ref());
        let is_there = [
            walked.is_some_and(|(a, b)| same(a.heights(), b.heights())),
            painted.is_some_and(|(a, b)| same(&a.ground, &b.ground)),
            painted.is_some_and(|(a, b)| a.surface.pixels == b.surface.pixels),
        ];
        let pictures = [("height", terrain), ("ground", drawn), ("surface", surface)];
        for ((ending, picture), is_there) in pictures.into_iter().zip(is_there) {
            let path = folder.join(format!("{key}.{ending}.png"));
            if is_there && path.exists() {
                continue;
            }
            let written = match picture.transpose()? {
                Some(png) => std::fs::write(&path, png),
                None if path.exists() => std::fs::remove_file(&path),
                None => Ok(()),
            };
            written.map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(())
    }
}

/// What it takes to get from one state of the pictures to another. Only what differs: a
/// person takes hundreds of steps, and the pictures of a town have half a million places.
#[derive(Clone, Debug)]
pub enum Patch {
    Whole(Pictures),
    Part {
        cells: Cells,
        walked: Option<Vec<f32>>,
        drawn: Option<Vec<f32>>,
        surface: Option<Vec<[u8; 3]>>,
    },
}

fn cut<T: Copy>(from: &[T], columns: usize, cells: &Cells) -> Vec<T> {
    let mut piece = Vec::with_capacity(cells.len());
    for j in cells.first[1]..=cells.last[1] {
        let row = &from[j * columns..(j + 1) * columns];
        piece.extend_from_slice(&row[cells.first[0]..=cells.last[0]]);
    }
    piece
}

fn paste<T: Copy>(into: &mut [T], columns: usize, cells: &Cells, piece: &[T]) {
    for (j, row) in (cells.first[1]..).zip(piece.chunks(cells.width())) {
        let start = j * columns + cells.first[0];
        into[start..start + row.len()].copy_from_slice(row);
    }
}

impl Patch {
    /// From `now` to `then`. None if they are the same.
    pub fn between(now: &Pictures, then: &Pictures) -> Option<Self> {
        let changes = now.changes(then);
        if changes.is_empty() {
            return None;
        }
        let surface = join(changes.cover, changes.grass);
        let cells = join(changes.heights, surface);
        let (Some(cells), Some(terrain), false) = (cells, &then.terrain, changes.all) else {
            return Some(Self::Whole(then.clone()));
        };
        let columns = terrain.heights().size()[0];
        let high = |field: &Heightfield| cut(field.samples(), columns, &cells);
        let painted = then.painted.as_ref();
        Some(Self::Part {
            cells,
            walked: changes.heights.map(|_| high(terrain.heights())),
            drawn: painted
                .filter(|_| changes.heights.is_some())
                .map(|p| high(&p.ground)),
            surface: painted
                .filter(|_| surface.is_some())
                .map(|p| cut(&p.surface.pixels, columns, &cells)),
        })
    }

    /// The pictures after it.
    pub fn apply(&self, to: &Pictures) -> Pictures {
        let (cells, walked, drawn, surface) = match self {
            Self::Whole(pictures) => return pictures.clone(),
            Self::Part {
                cells,
                walked,
                drawn,
                surface,
            } => (cells, walked, drawn, surface),
        };
        let mut after = to.clone();
        if let (Some(terrain), Some(walked)) = (&mut after.terrain, walked) {
            let columns = terrain.heights().size()[0];
            let heights = Arc::make_mut(terrain).heights_mut();
            paste(heights.samples_mut(), columns, cells, walked);
        }
        if let Some(painted) = after
            .painted
            .as_mut()
            .filter(|_| drawn.is_some() || surface.is_some())
        {
            let columns = painted.ground.size()[0];
            let painted = Arc::make_mut(painted);
            if let Some(drawn) = drawn {
                paste(painted.ground.samples_mut(), columns, cells, drawn);
            }
            if let Some(surface) = surface {
                paste(&mut painted.surface.pixels, columns, cells, surface);
            }
        }
        after
    }
}

impl Draft {
    pub fn set_pictures(&mut self, pictures: Pictures) {
        self.terrain = pictures.terrain;
        self.painted = pictures.painted;
    }
}

/// Pictures for a map whose ground follows from rules: as high as it is, and covered by what
/// `cover` says of each place.
pub fn painted_by(terrain: &Terrain, cover: impl Fn([f32; 2]) -> [f32; 3]) -> Painted {
    let ground = terrain.heights().clone();
    let [columns, rows] = ground.size();
    let places = (0..rows).flat_map(|j| (0..columns).map(move |i| (i, j)));
    let pixels = places.map(|(i, j)| {
        let [cobbles, earth, free] = cover(ground.position(i, j));
        super::painted::pixel(cobbles, earth, free)
    });
    let surface = super::painted::Surface::of([columns, rows], pixels.collect());
    Painted { ground, surface }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::painted::Surface;
    use crate::TerrainConfig;

    fn pictures() -> Pictures {
        let size = [9, 7];
        let heights: Vec<f32> = (0..63).map(|i| i as f32 / 65535.0 * 20.0).collect();
        let field = Heightfield::new([0.0; 2], [8.0, 6.0], size, heights).unwrap();
        let surface = Surface::of(size, (0..63).map(|i| [i, 2 * i, 255 - i]).collect());
        Pictures {
            terrain: Some(Arc::new(Terrain::new(
                field.clone(),
                None,
                &TerrainConfig::default(),
            ))),
            painted: Some(Arc::new(Painted {
                ground: field,
                surface,
            })),
        }
    }

    #[test]
    fn what_differs_is_found_and_can_be_taken_back() {
        let old = pictures();
        assert!(old.changes(&old.clone()).is_empty());
        let mut new = old.clone();
        let painted = Arc::make_mut(new.painted.as_mut().unwrap());
        painted.surface.pixels[2 * 9 + 3][0] = 200;
        painted.surface.pixels[4 * 9 + 5][2] = 1;
        let changes = old.changes(&new);
        assert_eq!(changes.cover, Some(Cells::of([3, 2])));
        assert_eq!(changes.grass, Some(Cells::of([5, 4])));
        assert_eq!((changes.heights, changes.all), (None, false));
        let terrain = Arc::make_mut(new.terrain.as_mut().unwrap());
        terrain.heights_mut().samples_mut()[6 * 9 + 1] = 9.0;
        let changes = old.changes(&new);
        assert_eq!(changes.heights, Some(Cells::of([1, 6])));

        let back = Patch::between(&new, &old).unwrap();
        let again = Patch::between(&old, &new).unwrap();
        assert!(matches!(back, Patch::Part { .. }));
        assert!(back.apply(&new).changes(&old).is_empty());
        assert!(again.apply(&old).changes(&new).is_empty());

        // Pictures that were not there before.
        new.painted = None;
        assert!(old.changes(&new).all);
        let back = Patch::between(&new, &old).unwrap();
        assert!(back.apply(&new).is(&old));
    }

    #[test]
    fn what_is_written_is_read_again_the_same() {
        let old = pictures();
        let range = [0.0, 20.0];
        let field = old.grid().unwrap();
        let png = field.to_png(range).unwrap();
        let read = Heightfield::from_png(&png, [0.0; 2], [8.0, 6.0], range).unwrap();
        assert_eq!(read, *field);
        let surface = &old.painted.as_ref().unwrap().surface;
        let read = Surface::from_png(&surface.to_png().unwrap()).unwrap();
        assert_eq!(read, *surface);
        // Any height becomes one that the picture can hold.
        let mut rounded = field.clone();
        rounded.set(3 * 9 + 3, 0.123_456, range);
        let read =
            Heightfield::from_png(&rounded.to_png(range).unwrap(), [0.0; 2], [8.0, 6.0], range);
        assert_eq!(read.unwrap(), rounded);
        assert!((rounded.sample(3, 3) - 0.123_456).abs() < 2e-4);
    }
}
