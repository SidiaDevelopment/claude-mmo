//! The pictures of the ground of a map as something that is worked on: every state of them
//! is cheap to keep and to compare with another, however large the map is, and only what was
//! changed is ever copied.
//!
//! A state is the pictures as they were read, and squares of them that are others now. States
//! share the squares in which they are the same.

use std::path::Path;
use std::sync::Arc;

use super::file::Ground;
use super::painted::Painted;
use super::Draft;
use crate::terrain::rounded;
use crate::{Heightfield, Terrain};

/// Places along each side of a square.
const SIDE: usize = 64;

/// A square of a picture, row by row. None: as it was read.
type Square<T> = Option<Arc<Vec<T>>>;

#[derive(Clone, Debug, Default)]
struct Tile {
    walked: Square<f32>,
    drawn: Square<f32>,
    surface: Square<[u8; 3]>,
}

/// The heights where one walks, and the ground as it is drawn with what covers it.
#[derive(Clone, Debug, Default)]
pub struct Pictures {
    /// As they were read.
    terrain: Option<Arc<Terrain>>,
    painted: Option<Arc<Painted>>,
    /// Rows of squares. Empty: nothing was changed.
    tiles: Arc<Vec<Tile>>,
}

/// Pictures in one piece, for whoever goes over all of them.
#[derive(Clone, Debug, Default)]
pub struct Flat {
    pub terrain: Option<Arc<Terrain>>,
    pub painted: Option<Arc<Painted>>,
}

impl Flat {
    /// Whether it can be written into without copying it: nobody else has a share in it, or
    /// only in what is as it was read.
    pub fn is_free(&self, of: &Pictures) -> bool {
        fn alone<T>(mine: &Option<Arc<T>>, read: &Option<Arc<T>>) -> bool {
            same(mine, read)
                || mine
                    .as_ref()
                    .is_none_or(|mine| Arc::strong_count(mine) == 1)
        }
        alone(&self.terrain, &of.terrain) && alone(&self.painted, &of.painted)
    }

    /// Whether it was copied from what was read, see [`Self::copied`].
    pub fn is_own(&self, of: &Pictures, heights: bool) -> bool {
        (of.painted.is_none() || !same(&self.painted, &of.painted))
            && (!heights || !same(&self.terrain, &of.terrain))
    }

    /// The same as something of its own: writing into it copies nothing then.
    pub fn copied(&self, heights: bool) -> Self {
        fn copy<T: Clone>(of: &Option<Arc<T>>) -> Option<Arc<T>> {
            of.as_deref().map(|of| Arc::new(of.clone()))
        }
        Self {
            terrain: if heights {
                copy(&self.terrain)
            } else {
                self.terrain.clone()
            },
            painted: copy(&self.painted),
        }
    }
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

/// The same for each picture alone.
#[derive(Clone, Copy, Default)]
struct Differences {
    walked: Option<Cells>,
    drawn: Option<Cells>,
    cover: Option<Cells>,
    grass: Option<Cells>,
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

impl From<Differences> for Changes {
    fn from(of: Differences) -> Self {
        Self {
            heights: join(of.walked, of.drawn),
            cover: of.cover,
            grass: of.grass,
            all: false,
        }
    }
}

fn same<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// The places of a square: its first column and row, and those behind its last.
fn span(size: [usize; 2], tile: usize) -> ([usize; 2], [usize; 2]) {
    let across = size[0].div_ceil(SIDE);
    let first = [tile % across * SIDE, tile / across * SIDE];
    (first, [0, 1].map(|i| (first[i] + SIDE).min(size[i])))
}

/// The number of the square that a place is in, and its place there.
fn inside(size: [usize; 2], [i, j]: [usize; 2]) -> (usize, usize) {
    let across = size[0].div_ceil(SIDE);
    (j / SIDE * across + i / SIDE, j % SIDE * SIDE + i % SIDE)
}

/// A square to write into.
fn own<'a, T: Copy + Default>(
    square: &'a mut Square<T>,
    read: &[T],
    size: [usize; 2],
    tile: usize,
) -> &'a mut [T] {
    let square = square.get_or_insert_with(|| {
        let (first, end) = span(size, tile);
        let mut places = vec![T::default(); SIDE * SIDE];
        for j in first[1]..end[1] {
            let row = &read[j * size[0] + first[0]..j * size[0] + end[0]];
            places[(j - first[1]) * SIDE..][..row.len()].copy_from_slice(row);
        }
        Arc::new(places)
    });
    Arc::make_mut(square).as_mut_slice()
}

/// A row of a square, as it is now.
fn row<'a, T>(
    square: &'a Square<T>,
    read: &'a [T],
    size: [usize; 2],
    tile: usize,
    j: usize,
) -> &'a [T] {
    let (first, end) = span(size, tile);
    match square {
        Some(square) => &square[(j - first[1]) * SIDE..][..end[0] - first[0]],
        None => &read[j * size[0] + first[0]..j * size[0] + end[0]],
    }
}

/// Where a square differs in two states with the same pictures below them.
fn apart<T: PartialEq>(
    [old, new]: [&Square<T>; 2],
    read: &[T],
    size: [usize; 2],
    tile: usize,
    differ: impl Fn(&T, &T) -> bool,
) -> Option<Cells> {
    if same(old, new) {
        return None;
    }
    let (first, end) = span(size, tile);
    let mut found = None;
    for j in first[1]..end[1] {
        let [old, new] = [old, new].map(|square| row(square, read, size, tile, j));
        let differences = (0..old.len()).filter(|i| differ(&old[*i], &new[*i]));
        for i in differences {
            found = join(found, Some(Cells::of([first[0] + i, j])));
        }
    }
    found
}

/// Writes a square into a picture in one piece.
fn lay<T: Copy>(into: &mut [T], square: &Square<T>, read: &[T], size: [usize; 2], tile: usize) {
    let (first, end) = span(size, tile);
    for j in first[1]..end[1] {
        let row = row(square, read, size, tile, j);
        into[j * size[0] + first[0]..][..row.len()].copy_from_slice(row);
    }
}

const NONE: &Tile = &Tile {
    walked: None,
    drawn: None,
    surface: None,
};

impl Pictures {
    pub fn new(terrain: Option<Arc<Terrain>>, painted: Option<Arc<Painted>>) -> Self {
        Self {
            terrain,
            painted,
            tiles: Arc::default(),
        }
    }

    pub fn of(draft: &Draft) -> Self {
        Self::new(draft.terrain.clone(), draft.painted.clone())
    }

    /// Whether both are the very same, without looking into them.
    pub fn is(&self, other: &Self) -> bool {
        self.is_read_as(other) && Arc::ptr_eq(&self.tiles, &other.tiles)
    }

    /// Whether both came from the same pictures.
    fn is_read_as(&self, other: &Self) -> bool {
        same(&self.terrain, &other.terrain) && same(&self.painted, &other.painted)
    }

    pub fn has_heights(&self) -> bool {
        self.terrain.is_some()
    }

    pub fn is_painted(&self) -> bool {
        self.painted.is_some()
    }

    /// Where the places are that all of the pictures have in common. Its heights are those
    /// that were read: see [`Self::height_at`] for those of now.
    pub fn grid(&self) -> Option<&Heightfield> {
        self.terrain.as_deref().map(Terrain::heights)
    }

    fn size(&self) -> [usize; 2] {
        self.grid().map_or([0; 2], Heightfield::size)
    }

    fn tile(&self, tile: usize) -> &Tile {
        self.tiles.get(tile).unwrap_or(NONE)
    }

    /// How high it is at a place of the grid where one walks. Beyond the last place: there.
    pub fn walked(&self, at: [usize; 2]) -> f32 {
        let Some(grid) = self.grid() else {
            return 0.0;
        };
        let size = grid.size();
        let at = [0, 1].map(|i| at[i].min(size[i] - 1));
        let (tile, place) = inside(size, at);
        match &self.tile(tile).walked {
            Some(square) => square[place],
            None => grid.sample(at[0], at[1]),
        }
    }

    /// The same of the ground that is drawn. Without a picture of it: where one walks.
    pub fn drawn(&self, at: [usize; 2]) -> f32 {
        let Some(painted) = &self.painted else {
            return self.walked(at);
        };
        let size = painted.ground.size();
        let at = [0, 1].map(|i| at[i].min(size[i] - 1));
        let (tile, place) = inside(size, at);
        match &self.tile(tile).drawn {
            Some(square) => square[place],
            None => painted.ground.sample(at[0], at[1]),
        }
    }

    /// What covers a place of the grid.
    pub fn pixel(&self, at: [usize; 2]) -> Option<[u8; 3]> {
        let painted = self.painted.as_ref()?;
        let size = painted.ground.size();
        let (tile, place) = inside(size, at);
        Some(match &self.tile(tile).surface {
            Some(square) => square[place],
            None => painted.surface.pixels[at[1] * size[0] + at[0]],
        })
    }

    /// How high it is where one walks. 0 on a map without heights.
    pub fn height_at(&self, x: f32, z: f32) -> f32 {
        let grid = self.grid();
        grid.map_or(0.0, |grid| grid.height_by(x, z, |i, j| self.walked([i, j])))
    }

    /// The same of the ground as it is drawn.
    pub fn drawn_at(&self, x: f32, z: f32) -> f32 {
        let grid = self.grid();
        grid.map_or(0.0, |grid| grid.height_by(x, z, |i, j| self.drawn([i, j])))
    }

    fn tile_mut(&mut self, tile: usize) -> &mut Tile {
        let count = self.size().map(|side| side.div_ceil(SIDE));
        let tiles = Arc::make_mut(&mut self.tiles);
        if tiles.is_empty() {
            tiles.resize(count[0] * count[1], Tile::default());
        }
        &mut tiles[tile]
    }

    /// Another height where one walks, as a picture with this range can hold it.
    pub fn set_walked(&mut self, at: [usize; 2], height: f32, range: [f32; 2]) {
        if let Some(terrain) = self.terrain.clone() {
            let size = terrain.heights().size();
            let (tile, place) = inside(size, at);
            let square = &mut self.tile_mut(tile).walked;
            own(square, terrain.heights().samples(), size, tile)[place] = rounded(height, range);
        }
    }

    pub fn set_drawn(&mut self, at: [usize; 2], height: f32, range: [f32; 2]) {
        if let Some(painted) = self.painted.clone() {
            let size = painted.ground.size();
            let (tile, place) = inside(size, at);
            let square = &mut self.tile_mut(tile).drawn;
            own(square, painted.ground.samples(), size, tile)[place] = rounded(height, range);
        }
    }

    pub fn set_pixel(&mut self, at: [usize; 2], pixel: [u8; 3]) {
        if let Some(painted) = self.painted.clone() {
            let size = painted.ground.size();
            let (tile, place) = inside(size, at);
            let square = &mut self.tile_mut(tile).surface;
            own(square, &painted.surface.pixels, size, tile)[place] = pixel;
        }
    }

    /// None: they cannot be compared place by place.
    fn differences(&self, after: &Self) -> Option<Differences> {
        if self.is_read_as(after) {
            return Some(self.differences_of_tiles(after));
        }
        let (old, new) = (self.flat(), after.flat());
        let (a, b) = (old.terrain?, new.terrain?);
        if a.heights().bounds() != b.heights().bounds()
            || a.heights().size() != b.heights().size()
            || a.water_level() != b.water_level()
            || old.painted.is_some() != new.painted.is_some()
        {
            return None;
        }
        let columns = a.heights().size()[0];
        let heights = |old: &Heightfield, new: &Heightfield| {
            difference(old.samples(), new.samples(), columns, |a, b| a != b)
        };
        let mut found = Differences::default();
        if !Arc::ptr_eq(&a, &b) {
            found.walked = heights(a.heights(), b.heights());
        }
        if let (Some(old), Some(new)) = (&old.painted, &new.painted) {
            if !Arc::ptr_eq(old, new) {
                found.drawn = heights(&old.ground, &new.ground);
                let (old, new) = (&old.surface.pixels, &new.surface.pixels);
                found.cover = difference(old, new, columns, |a, b| a[..2] != b[..2]);
                found.grass = difference(old, new, columns, |a, b| a[2] != b[2]);
            }
        }
        Some(found)
    }

    fn differences_of_tiles(&self, after: &Self) -> Differences {
        let mut found = Differences::default();
        if Arc::ptr_eq(&self.tiles, &after.tiles) {
            return found;
        }
        let size = self.size();
        for tile in 0..self.tiles.len().max(after.tiles.len()) {
            let (old, new) = (self.tile(tile), after.tile(tile));
            if let Some(terrain) = &self.terrain {
                let read = terrain.heights().samples();
                let walked = apart([&old.walked, &new.walked], read, size, tile, |a, b| a != b);
                found.walked = join(found.walked, walked);
            }
            if let Some(painted) = &self.painted {
                let read = painted.ground.samples();
                let drawn = apart([&old.drawn, &new.drawn], read, size, tile, |a, b| a != b);
                found.drawn = join(found.drawn, drawn);
                let read = &painted.surface.pixels;
                let both = [&old.surface, &new.surface];
                let cover = apart(both, read, size, tile, |a, b| a[..2] != b[..2]);
                found.cover = join(found.cover, cover);
                let grass = apart(both, read, size, tile, |a, b| a[2] != b[2]);
                found.grass = join(found.grass, grass);
            }
        }
        found
    }

    /// How the other one, which comes after this one, differs from it. Takes only as long
    /// as much was changed, unless one of them was read from other files.
    pub fn changes(&self, after: &Self) -> Changes {
        let found = self.differences(after).map(Changes::from);
        found.unwrap_or(Changes {
            all: true,
            ..Changes::default()
        })
    }

    /// The pictures in one piece. Copies all of them if something was changed.
    pub fn flat(&self) -> Flat {
        let mut flat = Flat {
            terrain: self.terrain.clone(),
            painted: self.painted.clone(),
        };
        let read = Self::new(self.terrain.clone(), self.painted.clone());
        self.lay_into(&mut flat, &read);
        flat
    }

    /// Brings pictures in one piece up to date that show another state now. Only the squares
    /// in which they differ are written, as long as nobody else has a share in `flat`.
    pub fn lay_into(&self, flat: &mut Flat, shown: &Self) {
        if !self.is_read_as(shown) {
            *flat = self.flat();
            return;
        }
        if Arc::ptr_eq(&self.tiles, &shown.tiles) {
            return;
        }
        let size = self.size();
        let tiles = || {
            let count = self.tiles.len().max(shown.tiles.len());
            (0..count).map(|tile| (tile, self.tile(tile), shown.tile(tile)))
        };
        if let (Some(terrain), Some(read)) = (&mut flat.terrain, &self.terrain) {
            for (tile, new, _) in tiles().filter(|(_, a, b)| !same(&a.walked, &b.walked)) {
                let into = Arc::make_mut(terrain).heights_mut().samples_mut();
                lay(into, &new.walked, read.heights().samples(), size, tile);
            }
        }
        if let (Some(painted), Some(read)) = (&mut flat.painted, &self.painted) {
            for (tile, new, old) in tiles() {
                if !same(&new.drawn, &old.drawn) {
                    let into = Arc::make_mut(painted).ground.samples_mut();
                    lay(into, &new.drawn, read.ground.samples(), size, tile);
                }
                if !same(&new.surface, &old.surface) {
                    let into = &mut Arc::make_mut(painted).surface.pixels;
                    lay(into, &new.surface, &read.surface.pixels, size, tile);
                }
            }
        }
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
        let known = there.differences(self);
        let walked = known.is_some_and(|d| d.walked.is_none());
        let drawn = known.is_some_and(|d| d.drawn.is_none());
        let surface = known.is_some_and(|d| join(d.cover, d.grass).is_none());
        let path = |ending: &str| folder.join(format!("{key}.{ending}.png"));
        // A map without them does not differ from itself.
        let stays = |is_there: bool, ending: &str| is_there && path(ending).exists();
        let flat = self.flat();
        let (terrain, painted) = (flat.terrain.as_deref(), flat.painted.as_deref());
        let write = |ending: &str, png: Option<Result<Vec<u8>, String>>| {
            let path = path(ending);
            let written = match png.transpose()? {
                Some(png) => std::fs::write(&path, png),
                None if path.exists() => std::fs::remove_file(&path),
                None => Ok(()),
            };
            written.map_err(|e| format!("{}: {e}", path.display()))
        };
        let write = &write;
        std::thread::scope(|scope| {
            let mut all = Vec::new();
            if !stays(walked && terrain.is_some(), "height") {
                let png = move || terrain.map(|t| t.heights().to_png(range));
                all.push(scope.spawn(move || write("height", png())));
            }
            if !stays(drawn && painted.is_some(), "ground") {
                let png = move || painted.map(|p| p.ground.to_png(range));
                all.push(scope.spawn(move || write("ground", png())));
            }
            if !stays(surface && painted.is_some(), "surface") {
                let png = move || painted.map(|p| p.surface.to_png());
                all.push(scope.spawn(move || write("surface", png())));
            }
            let mut all = all.into_iter();
            all.try_for_each(|one| match one.join() {
                Ok(written) => written,
                Err(panic) => std::panic::resume_unwind(panic),
            })
        })
    }
}

impl Draft {
    /// Copies the pictures if something of them was changed: nothing for the window.
    pub fn set_pictures(&mut self, pictures: &Pictures) {
        let flat = pictures.flat();
        self.terrain = flat.terrain;
        self.painted = flat.painted;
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

    const RANGE: [f32; 2] = [0.0, 20.0];
    /// More than one square, and none of them whole at the ends.
    const SIZE: [usize; 2] = [150, 70];

    fn pictures() -> Pictures {
        let count = SIZE[0] * SIZE[1];
        let heights: Vec<f32> = (0..count).map(|i| i as f32 / 65535.0 * 20.0).collect();
        let max = [SIZE[0] as f32 - 1.0, SIZE[1] as f32 - 1.0];
        let field = Heightfield::new([0.0; 2], max, SIZE, heights).unwrap();
        let pixels = (0..count).map(|i| [i as u8, (i / 2) as u8, 255 - i as u8]);
        let surface = Surface::of(SIZE, pixels.collect());
        Pictures::new(
            Some(Arc::new(Terrain::new(
                field.clone(),
                None,
                &TerrainConfig::default(),
            ))),
            Some(Arc::new(Painted {
                ground: field,
                surface,
            })),
        )
    }

    /// The same as if they had been read like this.
    fn read_again(pictures: &Pictures) -> Pictures {
        let flat = pictures.flat();
        let deep = |flat: Flat| {
            let terrain = flat.terrain.map(|t| Arc::new((*t).clone()));
            Pictures::new(terrain, flat.painted.map(|p| Arc::new((*p).clone())))
        };
        deep(flat)
    }

    #[test]
    fn what_differs_is_found() {
        let old = pictures();
        assert!(old.changes(&old.clone()).is_empty());
        let mut new = old.clone();
        new.set_pixel([3, 2], [200, 2, 5]);
        let was = old.pixel([140, 69]).unwrap();
        new.set_pixel([140, 69], [was[0], was[1], was[2] ^ 1]);
        let changes = old.changes(&new);
        assert_eq!(changes.cover, Some(Cells::of([3, 2])));
        assert_eq!(
            changes.grass,
            Some(Cells::of([3, 2]).with(Cells::of([140, 69])))
        );
        assert_eq!((changes.heights, changes.all), (None, false));
        new.set_walked([70, 6], 9.0, RANGE);
        let changes = old.changes(&new);
        assert_eq!(changes.heights, Some(Cells::of([70, 6])));
        assert!((new.walked([70, 6]) - 9.0).abs() < 1e-3);
        assert_eq!(old.walked([70, 6]), old.grid().unwrap().sample(70, 6));
        assert_eq!(new.drawn([70, 6]), old.drawn([70, 6]));
        // Pictures that were read anew are compared place by place.
        assert_eq!(old.changes(&read_again(&new)), changes);
        assert!(read_again(&new).changes(&new).is_empty());
        // Written back it is as before, though it is another square.
        let height = old.walked([70, 6]);
        new.set_walked([70, 6], height, RANGE);
        assert_eq!(old.changes(&new).heights, None);
        // Pictures that were not there before.
        let bare = Pictures::new(old.terrain.clone(), None);
        assert!(old.changes(&bare).all && bare.changes(&old).all);
    }

    #[test]
    fn pictures_in_one_piece_follow_the_squares() {
        let first = pictures();
        let mut states = vec![first.clone()];
        for i in 0..12 {
            let mut next = states[i].clone();
            let at = [(i * 47) % SIZE[0], (i * 31) % SIZE[1]];
            match i % 3 {
                0 => next.set_walked(at, i as f32, RANGE),
                1 => next.set_drawn(at, i as f32, RANGE),
                _ => next.set_pixel(at, [i as u8; 3]),
            }
            states.push(next);
        }
        let mut flat = first.flat();
        let mut shown = first;
        // There and back, also over several at once.
        for i in [1, 2, 3, 7, 12, 5, 6, 0, 12] {
            states[i].lay_into(&mut flat, &shown);
            shown = states[i].clone();
            let whole = shown.flat();
            assert_eq!(flat.terrain, whole.terrain);
            assert_eq!(flat.painted, whole.painted);
            let heights = whole.terrain.unwrap();
            for at in [[0.0, 0.0], [47.3, 30.7], [63.5, 63.5], [149.0, 69.0]] {
                let [x, z] = at;
                assert_eq!(shown.height_at(x, z), heights.heights().height_at(x, z));
            }
        }
        // Nobody else has a share in it: it is not copied again.
        let before = Arc::as_ptr(flat.terrain.as_ref().unwrap());
        states[1].lay_into(&mut flat, &shown);
        assert_eq!(before, Arc::as_ptr(flat.terrain.as_ref().unwrap()));
    }

    #[test]
    fn what_is_written_is_read_again_the_same() {
        let old = pictures();
        let field = old.grid().unwrap();
        let (min, max) = field.bounds();
        let png = field.to_png(RANGE).unwrap();
        let read = Heightfield::from_png(&png, min, max, RANGE).unwrap();
        assert_eq!(read, *field);
        let surface = &old.painted.as_ref().unwrap().surface;
        let read = Surface::from_png(&surface.to_png().unwrap()).unwrap();
        assert_eq!(read, *surface);
        // Any height becomes one that the picture can hold.
        let mut rounded = old.clone();
        rounded.set_walked([3, 3], 0.123_456, RANGE);
        let flat = rounded.flat().terrain.unwrap();
        let png = flat.heights().to_png(RANGE).unwrap();
        let read = Heightfield::from_png(&png, min, max, RANGE);
        assert_eq!(read.unwrap(), *flat.heights());
        assert!((rounded.walked([3, 3]) - 0.123_456).abs() < 2e-4);
    }
}
