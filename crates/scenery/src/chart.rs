//! A map seen from straight above as a small picture, for the minimap. It is worked out
//! from the files of the map, so a new or changed map has one without anybody drawing it.
//! North (-Z) is at the top, east (+X) at the right.

use engine::Vec2;
use gamedata::map::component::{Behaviour, Solid};
use gamedata::map::file::Water;
use gamedata::map::place::Placed;
use gamedata::{sin_cos_degrees, MapDef, Obstacle};

use crate::ground;
use crate::layout::Layout;
use crate::parallel::all_side_by_side;

/// Pixels for each metre, unless the map is too large for that.
const FINE: f32 = 3.0;
/// The interface takes no larger pictures.
const MOST_PIXELS: f32 = 2048.0;
/// Metres shown around the part of the map where one can walk.
pub const MARGIN: f32 = 60.0;
/// So much higher than the ground, feet are on a bridge or a pier.
const DECK: f32 = 0.4;
/// Buildings are higher than this; what is lower is a wall, a well or a grave.
const ROOFED: f32 = 3.4;
/// Walls that are as good as buildings are higher than this.
const HIGH_WALL: f32 = 3.0;
const OUTLINE: f32 = 0.4;
/// With so many metres to a pixel single trees are only dots, and woods are coloured as a
/// whole.
const COARSE: f32 = 0.4;
/// The squares in which trees are counted for that, in metres.
const COPSE: f32 = 12.0;
/// Square metres to a tree: where the wood begins, and where it is thick.
const THIN: f32 = 230.0;
const THICK: f32 = 95.0;

pub(crate) type Rgb = [f32; 3];

const GRASS: Rgb = [104.0, 128.0, 70.0];
const FOREST: Rgb = [62.0, 84.0, 50.0];
const EARTH: Rgb = [158.0, 131.0, 92.0];
const COBBLES: Rgb = [176.0, 168.0, 152.0];
const SAND: Rgb = [212.0, 193.0, 146.0];
const SHALLOWS: Rgb = [96.0, 150.0, 164.0];
const DEEP: Rgb = [46.0, 88.0, 122.0];
const PLANKS: Rgb = [136.0, 102.0, 66.0];
const ROOF: Rgb = [158.0, 88.0, 62.0];
/// Under a roof, but open.
const OPEN_ROOF: Rgb = [186.0, 124.0, 92.0];
const STONE: Rgb = [138.0, 134.0, 126.0];
const WOOD: Rgb = [112.0, 84.0, 56.0];
const LEAVES: Rgb = [58.0, 98.0, 46.0];
const INK: Rgb = [44.0, 36.0, 30.0];

pub struct Chart {
    /// The corner in the north-west, [x, z].
    pub min: Vec2,
    /// In metres.
    pub size: Vec2,
    /// Columns and rows.
    pub pixels: [usize; 2],
    /// Row by row from the north.
    pub colors: Vec<[u8; 3]>,
}

impl Chart {
    pub fn of(map: &MapDef) -> Self {
        let (min, max) = (Vec2::from(map.min), Vec2::from(map.max));
        Self::between(map, min - MARGIN, max + MARGIN)
    }

    /// Of a part of a map: a large one is not fine as a whole.
    pub fn between(map: &MapDef, min: Vec2, max: Vec2) -> Self {
        let size = max - min;
        let scale = FINE.min(MOST_PIXELS / size.max_element());
        let pixels = [size.x, size.y].map(|side| ((side * scale) as usize).max(1));
        let step = size / Vec2::new(pixels[0] as f32, pixels[1] as f32);
        let layout = Layout::of(map);
        let woods = (step.x > COARSE).then(|| Woods::of(map));
        let mut marks = marks(map, |_| true);
        marks.retain(|mark| {
            let reach = mark.reach + step.max_element();
            (mark.center + reach).cmpgt(min).all() && (mark.center - reach).cmplt(max).all()
        });
        let rows: Vec<usize> = (0..pixels[1]).collect();
        let rows = all_side_by_side(&rows, |&row| {
            let z = min.y + (row as f32 + 0.5) * step.y;
            let near = |mark: &&Mark| (mark.center.y - z).abs() <= mark.reach + step.y;
            let place = |column: usize| Vec2::new(min.x + (column as f32 + 0.5) * step.x, z);
            let colors = (0..pixels[0]).map(|column| {
                let at = place(column);
                let wood = woods.as_ref().map_or(0.0, |woods| woods.at(at));
                ground_color(map, &layout, at, wood)
            });
            let mut colors: Vec<Rgb> = colors.collect();
            for mark in marks.iter().filter(near) {
                let column = |x: f32| ((x - min.x) / step.x).clamp(0.0, pixels[0] as f32) as usize;
                let reach = mark.reach + step.x;
                let columns = column(mark.center.x - reach)..column(mark.center.x + reach + step.x);
                for column in columns {
                    // Edges are soft over the width of a pixel.
                    let inside = (0.5 - mark.distance(place(column)) / step.x).clamp(0.0, 1.0);
                    colors[column] = mix(colors[column], mark.color, inside);
                }
            }
            let bytes = colors.iter().map(|c| c.map(|c| c.clamp(0.0, 255.0) as u8));
            bytes.collect::<Vec<_>>()
        });
        Self {
            min,
            size,
            pixels,
            colors: rows.concat(),
        }
    }

    /// Where a place of the map is on the picture: 0 to 1 from the left and from the top.
    pub fn part(&self, at: Vec2) -> Vec2 {
        (at - self.min) / self.size
    }
}

/// The same colours for whoever makes something else of them than a picture.
pub(crate) struct Drawing<'a> {
    map: &'a MapDef,
    layout: &'a Layout,
    marks: Vec<Mark>,
    woods: Woods,
}

impl<'a> Drawing<'a> {
    /// `is_wanted`: whether to draw what stands at a place.
    pub fn new(map: &'a MapDef, layout: &'a Layout, is_wanted: impl Fn(Vec2) -> bool) -> Self {
        Self {
            map,
            layout,
            marks: marks(map, is_wanted),
            woods: Woods::of(map),
        }
    }

    /// The corners of everything that lies on the ground, in the order of drawing.
    pub fn areas(&self) -> impl Iterator<Item = (Vec2, Vec2)> + '_ {
        let marks = self.marks.iter();
        marks.map(|mark| (mark.center - mark.reach, mark.center + mark.reach))
    }

    /// At a place, 0 to 255. `on`: the numbers of what may lie there, from low to high.
    /// `step`: metres to the next place.
    pub fn color(&self, at: Vec2, step: f32, on: &[usize]) -> Rgb {
        let ground = ground_color(self.map, self.layout, at, self.woods.at(at));
        on.iter().fold(ground, |color, i| {
            let mark = &self.marks[*i];
            let inside = (0.5 - mark.distance(at) / step).clamp(0.0, 1.0);
            mix(color, mark.color, inside)
        })
    }
}

fn mix(from: Rgb, to: Rgb, part: f32) -> Rgb {
    [0, 1, 2].map(|i| from[i] + (to[i] - from[i]) * part)
}

/// `wood`: from 0 to 1, how much of a wood is there.
fn ground_color(map: &MapDef, layout: &Layout, at: Vec2, wood: f32) -> Rgb {
    let height = layout.land.height(at);
    if let Some(terrain) = &map.terrain {
        let (min, max) = terrain.heights().bounds();
        let known = at.cmpge(min.into()).all() && at.cmple(max.into()).all();
        // Without pictures of the ground both are the same.
        if known && terrain.heights().height_at(at.x, at.y) > height + DECK {
            return PLANKS;
        }
        if let Some(level) = terrain.water_level().filter(|level| height < *level) {
            let depth = ((level - height) / 4.0).clamp(0.0, 1.0);
            return mix(SHALLOWS, DEEP, depth.sqrt());
        }
    }
    let outside = (Vec2::from(map.min) - at).max(at - Vec2::from(map.max));
    let outside = (outside.max_element() / 3.0).clamp(0.0, 1.0);
    let spots = layout.noise(at, 9.0, 51) - 0.5;
    let grass =
        mix(GRASS, FOREST, (outside * 0.85).max(wood * 0.9)).map(|c| c * (1.0 + 0.14 * spots));
    // They go beyond 0 and 1, for the shader that finds the edge between them.
    let [earth, stones] = ground::covers(layout, at).map(|cover| cover.clamp(0.0, 1.0));
    let mut color = mix(mix(grass, EARTH, earth), COBBLES, stones);
    if let Some(coast) = layout.coast {
        color = mix(
            color,
            SAND,
            ((at.y - coast.edge) / 2.0 + 0.5).clamp(0.0, 1.0),
        );
    }
    // Light from the north-west: slopes that rise to the south-east face it.
    let slope = layout.land.gradient_over(at, 1.0);
    let light = (1.0 + 0.4 * (slope.x + slope.y)).clamp(0.72, 1.25);
    color.map(|c| c * light)
}

/// Where trees stand close together.
struct Woods {
    min: Vec2,
    columns: usize,
    /// Trees in each square, those around it counted a little.
    counts: Vec<f32>,
}

impl Woods {
    fn of(map: &MapDef) -> Self {
        let min = Vec2::from(map.min) - MARGIN;
        let size = (Vec2::from(map.max) + MARGIN - min) / COPSE;
        let [columns, rows] = [size.x, size.y].map(|v| v.ceil().max(1.0) as usize);
        let mut counts = vec![0.0; columns * rows];
        for thing in &map.scene.things {
            let is_tree = thing.component.category == "plants"
                && thing.obstacles().any(|b| height(&b.obstacle) > 2.0);
            let at = (Vec2::new(thing.at[0], thing.at[2]) - min) / COPSE;
            let (i, j) = (at.x as usize, at.y as usize);
            if is_tree && at.min_element() >= 0.0 && i < columns && j < rows {
                counts[j * columns + i] += 1.0;
            }
        }
        // A quarter from each side, along x and then along z.
        for (step, count, lines) in [(1, columns, rows), (columns, rows, columns)] {
            let before = counts.clone();
            for line in 0..lines {
                let first = line * if step == 1 { columns } else { 1 };
                let of = |i: usize| before[first + i.min(count - 1) * step];
                for i in 0..count {
                    counts[first + i * step] =
                        of(i) * 0.5 + (of(i.saturating_sub(1)) + of(i + 1)) * 0.25;
                }
            }
        }
        Self {
            min,
            columns,
            counts,
        }
    }

    /// From 0, a meadow, to 1.
    fn at(&self, at: Vec2) -> f32 {
        let place = ((at - self.min) / COPSE - 0.5).max(Vec2::ZERO);
        let (i, j) = (place.x as usize, place.y as usize);
        let (i, j) = (
            i.min(self.columns - 1),
            j.min(self.counts.len() / self.columns - 1),
        );
        let part = (place - Vec2::new(i as f32, j as f32)).clamp(Vec2::ZERO, Vec2::ONE);
        let count = |di: usize, dj: usize| {
            let j = (j + dj).min(self.counts.len() / self.columns - 1);
            self.counts[j * self.columns + (i + di).min(self.columns - 1)]
        };
        let near = count(0, 0) * (1.0 - part.x) + count(1, 0) * part.x;
        let next = count(0, 1) * (1.0 - part.x) + count(1, 1) * part.x;
        let trees = (near * (1.0 - part.y) + next * part.y) / (COPSE * COPSE);
        ((trees - 1.0 / THIN) / (1.0 / THICK - 1.0 / THIN)).clamp(0.0, 1.0)
    }
}

/// Something on the ground.
struct Mark {
    shape: Shape,
    center: Vec2,
    /// Nothing of it is farther from the centre.
    reach: f32,
    color: Rgb,
}

enum Shape {
    Round(f32),
    /// Half its size, and the sine and cosine of its turn.
    Box(Vec2, (f32, f32)),
    Oval(Vec2),
    /// Half the way from end to end, and half the width.
    Line(Vec2, f32),
}

impl Mark {
    fn new(shape: Shape, center: Vec2, color: Rgb) -> Self {
        let reach = match &shape {
            Shape::Round(radius) => *radius,
            Shape::Box(half, _) => half.length(),
            Shape::Oval(half) => half.max_element(),
            Shape::Line(half, width) => half.length() + width,
        };
        Self {
            shape,
            center,
            reach,
            color,
        }
    }

    /// Metres to its edge, below 0 inside.
    fn distance(&self, at: Vec2) -> f32 {
        let off = at - self.center;
        match &self.shape {
            Shape::Round(radius) => off.length() - radius,
            Shape::Box(half, (sin, cos)) => {
                let own = Vec2::new(off.x * cos - off.y * sin, off.x * sin + off.y * cos);
                let beyond = own.abs() - *half;
                beyond.max(Vec2::ZERO).length() + beyond.max_element().min(0.0)
            }
            Shape::Oval(half) => ((off / *half).length() - 1.0) * half.min_element(),
            Shape::Line(half, width) => {
                let along = off.dot(*half) / half.length_squared().max(1e-6);
                off.distance(*half * along.clamp(-1.0, 1.0)) - width
            }
        }
    }
}

/// `wider`: by so many metres to every side.
fn blocks(obstacle: &Obstacle, wider: f32, color: Rgb) -> Mark {
    match *obstacle {
        Obstacle::Box {
            center,
            half_extents,
            rotation,
            ..
        } => {
            let half = Vec2::from(half_extents) + wider;
            let shape = Shape::Box(half, sin_cos_degrees(rotation));
            Mark::new(shape, center.into(), color)
        }
        Obstacle::Cylinder { center, radius, .. } => {
            Mark::new(Shape::Round(radius + wider), center.into(), color)
        }
    }
}

/// Everything that is drawn on the ground, what is on top last. `is_wanted`: whether to draw
/// what stands at a place.
fn marks(map: &MapDef, is_wanted: impl Fn(Vec2) -> bool) -> Vec<Mark> {
    let scene = &map.scene;
    let mut all = Vec::new();
    for water in &scene.waters {
        match water {
            Water::Stream { line, width, .. } => {
                let place = |[x, z, _]: [f32; 3]| Vec2::new(x, z);
                all.extend(line.windows(2).map(|ends| {
                    let (from, to) = (place(ends[0]), place(ends[1]));
                    let shape = Shape::Line((to - from) * 0.5, width * 0.5);
                    Mark::new(shape, (from + to) * 0.5, SHALLOWS)
                }));
            }
            Water::Pond { at, half, .. } => {
                let shape = Shape::Oval(Vec2::from(*half));
                all.push(Mark::new(shape, Vec2::from(*at), SHALLOWS));
            }
        }
    }
    for bridge in &scene.bridges {
        let (min, max) = (Vec2::from(bridge.min), Vec2::from(bridge.max));
        let shape = Shape::Box((max - min) * 0.5, (0.0, 1.0));
        all.push(Mark::new(shape, (min + max) * 0.5, PLANKS));
    }
    let (mut low, mut outlines, mut roofs, mut trees) = (vec![], vec![], vec![], vec![]);
    for thing in &scene.things {
        if !is_wanted(Vec2::new(thing.at[0], thing.at[2])) {
            continue;
        }
        let category = thing.component.category.as_str();
        let highest = thing.obstacles().map(|b| height(&b.obstacle));
        let is_house = category == "buildings" && highest.fold(0.0, f32::max) >= ROOFED;
        if is_house {
            // What is open under its roof blocks only where its posts are.
            if let Some(covered) = covered(thing) {
                outlines.push(blocks(&covered, OUTLINE, INK));
                roofs.push(blocks(&covered, 0.0, OPEN_ROOF));
            }
        }
        for blocker in thing.obstacles() {
            let obstacle = &blocker.obstacle;
            match category {
                _ if is_house => {
                    outlines.push(blocks(obstacle, OUTLINE, INK));
                    roofs.push(blocks(obstacle, 0.0, ROOF));
                }
                "plants" => {
                    // The crown is much wider than the trunk.
                    let crown = match obstacle {
                        Obstacle::Cylinder { height, .. } if *height > 2.0 => height * 0.32,
                        _ => 0.0,
                    };
                    trees.push(blocks(obstacle, crown, LEAVES));
                }
                _ if matches!(thing.behaviour, Some(Behaviour::Rock)) => {
                    low.push(blocks(obstacle, 0.0, STONE));
                }
                "buildings" | "nature" => low.push(blocks(obstacle, 0.0, STONE)),
                "fences" if height(obstacle) >= HIGH_WALL => {
                    outlines.push(blocks(obstacle, OUTLINE, INK));
                    roofs.push(blocks(obstacle, 0.0, STONE));
                }
                _ if blocker.soft => {}
                _ => low.push(blocks(obstacle, 0.0, WOOD)),
            }
        }
    }
    all.extend(low);
    all.extend(outlines);
    all.extend(roofs);
    all.extend(trees);
    all
}

fn height(obstacle: &Obstacle) -> f32 {
    let (Obstacle::Box { height, .. } | Obstacle::Cylinder { height, .. }) = obstacle;
    *height
}

/// The ground that a building covers.
fn covered(thing: &Placed) -> Option<Obstacle> {
    let [min, max] = thing.component.bare?.map(Vec2::from);
    let floor = Solid::Box {
        center: ((min + max) * 0.5).to_array(),
        half: ((max - min) * 0.5).to_array(),
        height: ROOFED,
        yaw: 0.0,
        soft: false,
        rigid: false,
    };
    let alone = Placed {
        solid: vec![floor],
        ..thing.clone()
    };
    let blocker = alone.obstacles().next();
    blocker.map(|b| b.obstacle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    fn color(chart: &Chart, x: f32, z: f32) -> Rgb {
        let part = chart.part(Vec2::new(x, z));
        let column = (part.x * chart.pixels[0] as f32) as usize;
        let row = (part.y * chart.pixels[1] as f32) as usize;
        chart.colors[row * chart.pixels[0] + column].map(f32::from)
    }

    fn is_like(a: Rgb, b: Rgb) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 45.0)
    }

    #[test]
    fn the_town_has_its_sea_square_houses_and_bridges() {
        let data = testing::data();
        let map = &data.maps["town"];
        let chart = Chart::of(map);
        assert_eq!(chart.colors.len(), chart.pixels[0] * chart.pixels[1]);
        let blue = |[r, _, b]: Rgb| b > r + 30.0;
        assert!(blue(color(&chart, -40.0, 100.0)), "the sea in the south");
        assert!(!blue(color(&chart, -40.0, 0.0)));
        assert!(blue(color(&chart, 38.0, 20.0)), "the pond");
        assert!(is_like(color(&chart, 2.0, -7.5), COBBLES), "the square");
        assert!(is_like(color(&chart, 29.0, -73.5), PLANKS), "a bridge");
        assert!(is_like(color(&chart, 7.0, 60.0), PLANKS), "the pier");
        let named = |name: &str| {
            let mut things = map.scene.things.iter();
            things.find(|t| t.component.name == name).unwrap().at
        };
        let [x, _, z] = named("tavern");
        assert!(is_like(color(&chart, x, z), ROOF), "the tavern");
    }

    #[test]
    fn a_turned_box_is_where_the_map_has_it() {
        // 90 degrees: its long side, along x, now lies along z.
        let wall = Obstacle::Box {
            center: [10.0, 5.0],
            half_extents: [4.0, 1.0],
            height: 2.0,
            rotation: 90.0,
        };
        let mark = blocks(&wall, 0.0, INK);
        assert!(mark.distance(Vec2::new(10.0, 8.5)) < 0.0);
        assert!((mark.distance(Vec2::new(13.0, 5.0)) - 2.0).abs() < 1e-3);
    }

    /// Writes the pictures for somebody to look at:
    /// `MMO_CHARTS=FOLDER cargo test -p scenery chart -- --ignored`
    #[test]
    #[ignore = "writes files"]
    fn write_the_charts() {
        let folder = std::path::PathBuf::from(std::env::var("MMO_CHARTS").unwrap());
        for map in testing::data().maps.iter() {
            let began = std::time::Instant::now();
            let chart = Chart::of(map);
            println!("{} {:?} {:?}", map.key, chart.pixels, began.elapsed());
            let [width, height] = chart.pixels;
            let mut file = format!("P6 {width} {height} 255\n").into_bytes();
            file.extend(chart.colors.as_flattened());
            std::fs::write(folder.join(format!("{}.ppm", map.key)), file).unwrap();
        }
    }
}
