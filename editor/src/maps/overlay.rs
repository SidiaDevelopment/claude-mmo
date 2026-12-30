//! What is drawn over the scene: what blocks, marks, spots, areas and all else that has no
//! model of its own.

use engine::egui::{Align2, Color32, FontId, Painter, Rect, Shape as Drawn, Stroke};
use engine::{Vec2, Vec3};
use gamedata::areas::AreaGrid;
use gamedata::map::component::{MarkKind, Solid};
use gamedata::map::edit::Entry;
use gamedata::map::file::MapFile;
use gamedata::map::problem::At;
use gamedata::map::ways::Ways;
use gamedata::{Obstacle, People, Stay};
use ids::PersonId;

use super::acts;
use super::doc::Item;
use super::gizmo::{pos, square};
use super::lines::Lines;
use super::names::{self, Sort};
use super::shapes::{self, Grip, Place};
use super::stage::{corners, Stage};
use super::store::Store;

/// What is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Overlays {
    pub blocks: bool,
    pub marks: bool,
    pub spots: bool,
    pub areas: bool,
    pub spawners: bool,
    pub portals: bool,
    pub npcs: bool,
    pub objects: bool,
    pub waters: bool,
    pub ways: bool,
    pub names: bool,
    pub grid: bool,
    pub cores: bool,
}

impl Default for Overlays {
    fn default() -> Self {
        Self {
            blocks: false,
            marks: false,
            spots: false,
            areas: true,
            spawners: true,
            portals: true,
            npcs: true,
            objects: true,
            waters: false,
            ways: false,
            names: true,
            grid: false,
            cores: false,
        }
    }
}

impl Overlays {
    /// Each with its name, what it is for, and its short name for scripts.
    pub fn all(&mut self) -> [(&mut bool, &'static str, &'static str, &'static str); 13] {
        [
            (
                &mut self.blocks,
                "What blocks",
                "Where nobody can walk (red), and what only the people of the map walk around \
                 (yellow)",
                "blocks",
            ),
            (
                &mut self.marks,
                "Places of instances",
                "Doors, seats and places to work that belong to instances",
                "marks",
            ),
            (
                &mut self.spots,
                "Spots",
                "Where people do something",
                "spots",
            ),
            (&mut self.areas, "Areas", "Areas that stories know", "areas"),
            (
                &mut self.spawners,
                "Monsters",
                "Where monsters appear",
                "monsters",
            ),
            (
                &mut self.portals,
                "Portals",
                "Portals, and where players appear",
                "portals",
            ),
            (
                &mut self.npcs,
                "NPCs",
                "Those who always stand there",
                "npcs",
            ),
            (
                &mut self.objects,
                "Objects of stories",
                "What a story can ask to use",
                "objects",
            ),
            (
                &mut self.waters,
                "Water and bridges",
                "Streams, ponds and bridges",
                "water",
            ),
            (
                &mut self.ways,
                "Ways of the people",
                "Where people walk, as of the last time the map was saved",
                "ways",
            ),
            (&mut self.names, "Names", "The names beside them", "names"),
            (
                &mut self.grid,
                "Grid",
                "The grid that places snap to",
                "grid",
            ),
            (
                &mut self.cores,
                "Server areas",
                "The parts of a large map that a core each runs, with their numbers",
                "cores",
            ),
        ]
    }

    fn shows(&self, sort: Sort) -> bool {
        match sort {
            Sort::Area => self.areas,
            Sort::Spawner => self.spawners,
            Sort::Portal => self.portals,
            Sort::Npc => self.npcs,
            Sort::Object => self.objects,
            Sort::Spot => self.spots,
            Sort::Person => false,
            Sort::Wall => self.blocks,
            Sort::Water | Sort::Bridge => self.waters,
        }
    }
}

pub const CHOSEN: Color32 = Color32::from_rgb(255, 178, 64);
/// Unlike anything on the ground or among the entries.
const CORES: Color32 = Color32::from_rgb(255, 105, 220);
const HARD: Color32 = Color32::from_rgb(235, 72, 60);
const SOFT: Color32 = Color32::from_rgb(240, 200, 60);
const MARK: Color32 = Color32::from_rgb(120, 220, 230);

pub fn color(sort: Sort) -> Color32 {
    match sort {
        Sort::Area => Color32::from_rgb(110, 190, 255),
        Sort::Spawner => Color32::from_rgb(255, 110, 100),
        Sort::Portal => Color32::from_rgb(190, 130, 255),
        Sort::Npc => Color32::from_rgb(120, 225, 130),
        Sort::Object => Color32::from_rgb(255, 215, 110),
        Sort::Spot => Color32::from_rgb(120, 230, 215),
        Sort::Person => Color32::from_rgb(235, 235, 235),
        Sort::Wall => HARD,
        Sort::Water => Color32::from_rgb(90, 160, 255),
        Sort::Bridge => Color32::from_rgb(205, 160, 110),
    }
}

/// A sign on the map that can be clicked.
#[derive(Clone, Debug)]
pub struct Icon {
    pub item: Item,
    pub at: Vec2,
}

/// Half the size of a sign, in points.
pub const ICON: f32 = 11.0;
/// Outlines are this high above the ground, so that grass does not hide where they are.
const ABOVE: f32 = 0.06;
/// Below this many points a metre monsters are only dots.
const CROWDED: f32 = 1.6;
/// Beyond this many points a metre names are shown.
const NAMED: f32 = 7.0;

pub struct View<'a> {
    pub store: &'a Store,
    pub map: &'a MapFile,
    pub stage: &'a Stage,
    pub show: &'a Overlays,
    pub chosen: &'a [Item],
    /// The people as they were last checked, with their ways.
    pub walkers: Option<(&'a People, &'a Ways)>,
    /// Where everybody is at the hour that is shown, and who is on the way.
    pub folk: Vec<(PersonId, Place, bool)>,
    /// Metres between the lines of the grid.
    pub grid: f32,
}

/// Where the sign of an entry is. The marks of instances have already been looked up.
pub fn place_of(stage: &Stage, entry: &Entry) -> Option<Place> {
    if let Some(at) = shapes::place(entry) {
        return Some(at);
    }
    match entry {
        Entry::Spot(e) => {
            let (n, mark) = (e.of?, e.mark.as_deref()?);
            acts::places(stage, n, mark).first().map(|(at, _)| *at)
        }
        Entry::Object(e) => {
            let thing = stage.placed(e.of?).first()?;
            Some([thing.at[0], thing.at[2]])
        }
        Entry::Person(e) => {
            let home = e.home.as_ref()?;
            let (n, mark) = (home.of?, home.mark.as_deref()?);
            acts::places(stage, n, mark).first().map(|(at, _)| *at)
        }
        _ => None,
    }
}

fn yaw_of(stage: &Stage, entry: &Entry) -> Option<f32> {
    match entry {
        Entry::Spot(e) if e.at.is_none() => {
            let (n, mark) = (e.of?, e.mark.as_deref()?);
            acts::places(stage, n, mark).first().map(|(_, yaw)| *yaw)
        }
        Entry::Object(e) if e.at.is_none() => Some(stage.placed(e.of?).first()?.yaw + e.yaw),
        Entry::Thing(_) => None,
        _ => shapes::yaw_of(entry),
    }
}

impl View<'_> {
    fn on(&self, at: Place, above: f32) -> Vec3 {
        self.stage.on(at) + Vec3::Y * above
    }

    fn along(&self, points: &[Place]) -> Vec<Vec3> {
        points.iter().map(|at| self.on(*at, ABOVE)).collect()
    }

    /// Draws all that is under the signs, and says where the signs are.
    pub fn draw(&self, lines: &mut Lines) -> Vec<Icon> {
        if self.show.grid {
            self.grid(lines);
        }
        if self.show.ways {
            self.ways(lines);
        }
        if self.show.blocks {
            self.blocks(lines);
        }
        if self.show.marks {
            self.marks(lines);
        }
        for (person, at, walks) in &self.folk {
            let color = of_person(person.0);
            self.stand(
                lines,
                *at,
                None,
                0.35,
                color,
                if *walks { 3.5 } else { 2.0 },
            );
            let top = self.on(*at, 1.7);
            lines.line(self.on(*at, ABOVE), top, 2.5, color);
        }
        let mut icons = Vec::new();
        let lens = lines.lens();
        let icon = |icons: &mut Vec<Icon>, item: Item, at: Vec3| {
            if let Some(mut at) = lens.on_window(at) {
                // Two at the same place stand over each other.
                let covers = |icons: &[Icon], at: Vec2| {
                    icons
                        .iter()
                        .any(|one: &Icon| one.at.distance(at) < ICON * 1.6)
                };
                for _ in 0..4 {
                    if covers(icons, at) {
                        at.y -= ICON * 2.2;
                    }
                }
                icons.push(Icon { item, at });
            }
        };
        for sort in Sort::ALL {
            for at in sort.items(self.map) {
                let item = Item::Of(at);
                let chosen = self.chosen.contains(&item);
                if !chosen && !self.show.shows(sort) {
                    continue;
                }
                let Some(entry) = self.map.entry(at) else {
                    continue;
                };
                // A large map has hundreds of them.
                if let (Entry::Spawner(spawner), false) = (&entry, chosen) {
                    let place = self.on(spawner.at, 0.5);
                    let extent = spawner.radius * lens.scale_at(place);
                    let Some(at) = lens.on_window(place) else {
                        continue;
                    };
                    let room = Vec2::splat(extent + 60.0);
                    if at.cmplt(-room).any() || at.cmpgt(lens.window + room).any() {
                        continue;
                    }
                    if lens.scale_at(place) < CROWDED {
                        icons.push(Icon { item, at });
                        continue;
                    }
                }
                self.entry(lines, sort, &entry, chosen);
                if let Some(place) = place_of(self.stage, &entry) {
                    icon(&mut icons, item, self.on(place, 0.5));
                }
            }
        }
        let spawn = self.chosen.contains(&Item::Spawn);
        if self.show.portals || spawn {
            let (at, radius) = (self.map.spawn.at, self.map.spawn.radius);
            let color = if spawn { CHOSEN } else { Color32::WHITE };
            lines.path(&self.along(&shapes::circle(at, radius)), 2.0, color);
            icon(&mut icons, Item::Spawn, self.on(at, 0.5));
        }
        for item in self.chosen {
            if let Item::Of(At::Thing(n)) = item {
                self.thing(lines, *n);
            }
        }
        // What is held over the map has the next number.
        self.thing(lines, self.map.next);
        self.edge(lines);
        if self.show.cores {
            self.cores(lines);
        }
        icons
    }

    /// The end of the map.
    fn edge(&self, lines: &mut Lines) {
        let (min, max) = (self.map.min, self.map.max);
        let middle = [0, 1].map(|i| (min[i] + max[i]) / 2.0);
        let half = [0, 1].map(|i| (max[i] - min[i]) / 2.0);
        let around = shapes::outline(&shapes::corners(middle, half, 0.0), true, 4.0);
        let color = Color32::from_white_alpha(70);
        lines.dashed(&self.along(&around), 2.0, color);
    }

    /// Where one core hands over to the next.
    fn cores(&self, lines: &mut Lines) {
        let Some(areas) = AreaGrid::of(&self.stage.def) else {
            return;
        };
        for index in 0..areas.count() {
            let (min, max) = areas.rect(index);
            // Each border once: the edge of the map is none.
            let sides = [
                (min[0] > areas.min[0]).then_some([min, [min[0], max[1]]]),
                (min[1] > areas.min[1]).then_some([min, [max[0], min[1]]]),
            ];
            for ends in sides.into_iter().flatten() {
                let points = self.along(&shapes::outline(&ends, false, 4.0));
                lines.path(&points, 5.0, Color32::from_black_alpha(120));
                lines.path(&points, 2.5, CORES);
            }
        }
    }

    /// The numbers of the areas of the cores: in the middle of each from far away, and
    /// beside its border from near.
    pub fn core_numbers(&self, painter: &Painter, lines: &Lines) {
        let areas = AreaGrid::of(&self.stage.def).filter(|_| self.show.cores);
        let Some(areas) = areas else {
            return;
        };
        let lens = lines.lens();
        let target = [lens.camera.target.x, lens.camera.target.z];
        let here = areas.index_at(target[0], target[1]);
        for index in 0..areas.count() {
            let (min, max) = areas.rect(index);
            let middle = [0, 1].map(|i| (min[i] + max[i]) / 2.0);
            let is_far = lens.scale_at(self.on(middle, 0.0)) * (max[0] - min[0]) < 900.0;
            let at = if is_far || index == here {
                middle
            } else {
                [0, 1].map(|i| target[i].clamp(min[i] + 6.0, max[i] - 6.0))
            };
            let at = self.on(at, 1.0);
            if let Some(at) = lens.on_window(at) {
                label(painter, at, &format!("Area {index}"), CORES);
            }
        }
    }

    fn grid(&self, lines: &mut Lines) {
        // Only around what is looked at, and not finer than can be seen.
        let middle = lines.lens().camera.target;
        let far = lines.lens().scale_at(middle);
        let mut step = self.grid.max(0.05);
        while step * far < 14.0 {
            step *= 2.0;
        }
        let half = (step * 24.0).min(200.0);
        let from = [middle.x, middle.z].map(|v| ((v - half) / step).ceil() as i32);
        let to = [middle.x, middle.z].map(|v| ((v + half) / step).floor() as i32);
        let color = Color32::from_white_alpha(46);
        for axis in 0..2 {
            for i in from[axis]..=to[axis] {
                let line = [from[1 - axis] as f32 * step, to[1 - axis] as f32 * step];
                let ends = line.map(|along| {
                    let mut at = [i as f32 * step; 2];
                    at[1 - axis] = along;
                    at
                });
                let points = shapes::outline(&ends, false, (step * 2.0).max(1.0));
                lines.path(&self.along(&points), 1.2, color);
            }
        }
    }

    /// Too far away to be seen as more than a dot: a large map has tens of thousands of them.
    fn is_tiny(&self, lines: &Lines, at: Place, extent: f32) -> bool {
        lines.lens().scale_at(self.on(at, 0.0)) * extent < 1.0
    }

    fn blocks(&self, lines: &mut Lines) {
        for blocker in &self.stage.blockers {
            let (Obstacle::Box { center, .. } | Obstacle::Cylinder { center, .. }) =
                &blocker.obstacle;
            let extent = match &blocker.obstacle {
                Obstacle::Box { half_extents, .. } => half_extents[0].max(half_extents[1]),
                Obstacle::Cylinder { radius, .. } => *radius,
            };
            if self.is_tiny(lines, *center, extent) {
                continue;
            }
            let color = if blocker.soft { SOFT } else { HARD };
            let (around, height) = match &blocker.obstacle {
                Obstacle::Box {
                    center,
                    half_extents,
                    height,
                    rotation,
                } => (
                    shapes::corners(*center, *half_extents, *rotation).to_vec(),
                    *height,
                ),
                Obstacle::Cylinder {
                    center,
                    radius,
                    height,
                } => {
                    let pieces = 12;
                    let around = (0..pieces).map(|i| {
                        let turn = std::f32::consts::TAU * i as f32 / pieces as f32;
                        let (sin, cos) = turn.sin_cos();
                        [center[0] + radius * sin, center[1] + radius * cos]
                    });
                    (around.collect(), *height)
                }
            };
            let bottom: Vec<Vec3> = around.iter().map(|at| self.on(*at, 0.03)).collect();
            let Some(first) = bottom.first() else {
                continue;
            };
            let far = lines.lens().scale_at(*first);
            lines.fill(&bottom, color.gamma_multiply(0.38));
            // Not taller than what is seen of it far away: only its place on the ground.
            if far * height < 5.0 {
                continue;
            }
            // What blocks is level on top, however the ground lies.
            let base = bottom.iter().map(|at| at.y).fold(f32::INFINITY, f32::min);
            let top: Vec<Vec3> = bottom
                .iter()
                .map(|at| Vec3::new(at.x, base + height, at.z))
                .collect();
            lines.fill(&top, color.gamma_multiply(0.14));
            lines.block(&bottom, &top, 1.6, color.gamma_multiply(0.9));
        }
    }

    fn marks(&self, lines: &mut Lines) {
        for placed in &self.stage.def.scene.things {
            if placed.component.marks.is_empty()
                || self.is_tiny(lines, [placed.at[0], placed.at[2]], 0.5)
            {
                continue;
            }
            for mark in &placed.component.marks {
                for spot in placed.spots(mark) {
                    let color = match mark.kind {
                        MarkKind::Door => Color32::from_rgb(225, 170, 110),
                        MarkKind::Seat => Color32::from_rgb(200, 170, 255),
                        MarkKind::Work => MARK,
                    };
                    self.stand(lines, spot.at, Some(spot.yaw), 0.22, color, 1.8);
                    let from = Vec3::from(placed.at);
                    let to = self.on(spot.at, ABOVE);
                    if from.distance(to) < 40.0 {
                        lines.line(from, to, 1.0, color.gamma_multiply(0.5));
                    }
                }
            }
        }
    }

    /// A ring where somebody stands, with an arrow where they look.
    fn stand(
        &self,
        lines: &mut Lines,
        at: Place,
        yaw: Option<f32>,
        radius: f32,
        color: Color32,
        width: f32,
    ) {
        let ring: Vec<Place> = (0..=16)
            .map(|i| shapes::around([at[0], at[1] + radius], at, i as f32 * 22.5))
            .collect();
        lines.path(&self.along(&ring), width, color);
        if let Some(yaw) = yaw {
            let ahead = |far: f32, turn: f32| {
                let to = shapes::around([at[0], at[1] + far], at, yaw + turn);
                self.on(to, ABOVE)
            };
            let tip = ahead(radius * 2.6, 0.0);
            lines.triangle(
                [tip, ahead(radius * 1.35, 38.0), ahead(radius * 1.35, -38.0)],
                color,
            );
        }
    }

    fn ways(&self, lines: &mut Lines) {
        let Some((_, ways)) = self.walkers else {
            return;
        };
        for way in &ways.lines {
            let color = of_person(way.person.0);
            let points = shapes::outline(&way.line, false, 3.0);
            lines.path(&self.along(&points), 2.2, color);
        }
    }

    fn entry(&self, lines: &mut Lines, sort: Sort, entry: &Entry, chosen: bool) {
        let usual = color(sort);
        let color = if chosen { CHOSEN } else { usual };
        let width = if chosen { 3.0 } else { 2.2 };
        let around = self.along(&shapes::outline_of(entry));
        match entry {
            Entry::Area(_) => {
                lines.path(&around, width, color);
                // A low curtain: it says where inside is, also from the street.
                let far = around.first().map_or(0.0, |at| lines.lens().scale_at(*at));
                if far > 2.0 {
                    for pair in around.windows(2) {
                        let up = Vec3::Y * 1.2;
                        let wall = [pair[0], pair[1], pair[1] + up, pair[0] + up];
                        lines.fill(&wall, color.gamma_multiply(0.13));
                    }
                }
            }
            Entry::Spawner(_) | Entry::Portal(_) => {
                lines.path(&around, width, color);
                lines.fill(&around, color.gamma_multiply(0.10));
            }
            Entry::Wall(solid) => {
                let height = match solid {
                    Solid::Box { height, .. } | Solid::Cylinder { height, .. } => *height,
                };
                let up = Vec3::Y * height;
                let top: Vec<Vec3> = around.iter().map(|at| *at + up).collect();
                lines.path(&around, width, color);
                lines.path(&top, width, color);
                let every = (around.len() / 4).max(1);
                for (from, to) in around.iter().zip(&top).step_by(every) {
                    lines.line(*from, *to, width * 0.7, color);
                }
            }
            Entry::Water(_) | Entry::Bridge(_) => lines.path(&around, width, color),
            Entry::Spot(spot) => {
                let places = match (&spot.at, spot.of, spot.mark.as_deref()) {
                    (Some(at), ..) => {
                        let all = [*at].into_iter().chain(spot.beside.iter().copied());
                        all.map(|at| (at, spot.yaw)).collect()
                    }
                    (None, Some(n), Some(mark)) => acts::places(self.stage, n, mark),
                    _ => Vec::new(),
                };
                for (at, yaw) in places {
                    self.stand(lines, at, Some(yaw), 0.35, color, width);
                    let thing = spot.of.and_then(|n| self.stage.placed(n).first());
                    if let Some(thing) = thing {
                        let to = Vec3::from(thing.at) + Vec3::Y;
                        lines.line(self.on(at, ABOVE), to, 1.5, color.gamma_multiply(0.7));
                    }
                }
            }
            Entry::Npc(_) | Entry::Object(_) => {
                if let Some(at) = place_of(self.stage, entry) {
                    let yaw = yaw_of(self.stage, entry);
                    self.stand(lines, at, yaw, 0.45, color, width);
                }
            }
            Entry::Person(person) => {
                // Only seen while chosen: the home, and the ways of the day.
                let home = place_of(self.stage, entry);
                if let Some(home) = home {
                    self.stand(lines, home, None, 0.45, color, width);
                }
                let place = |key: &str| {
                    if key == super::days::HOME {
                        return home;
                    }
                    let spot = self.map.spots.iter().find(|spot| spot.key == key)?;
                    place_of(self.stage, &Entry::Spot(spot.clone()))
                };
                let known = self.walkers.and_then(|(people, ways)| {
                    people.persons.get(person.id).map(|person| (person, ways))
                });
                let stay = |key: &str| {
                    if key == super::days::HOME {
                        return Some(Stay::Home);
                    }
                    let spot = self.map.spots.iter().find(|spot| spot.key == key)?;
                    Some(Stay::Spot(spot.id))
                };
                let before = person.day.iter().cycle().skip(person.day.len().max(1) - 1);
                for (last, hour) in before.zip(&person.day) {
                    let Some((from, to)) = place(&last.spot).zip(place(&hour.spot)) else {
                        continue;
                    };
                    if from == to {
                        continue;
                    }
                    let way = known.and_then(|(person, ways)| {
                        ways.between(person, stay(&last.spot)?, stay(&hour.spot)?)
                    });
                    if let Some(way) = way {
                        let points = shapes::outline(&way, false, 2.0);
                        lines.path(&self.along(&points), 2.6, color);
                        self.stand(lines, to, None, 0.25, color, width);
                        continue;
                    }
                    // Straight, as long as the way is not known.
                    let points = shapes::outline(&[from, to], false, 1.0);
                    lines.dashed(&self.along(&points), 2.0, color.gamma_multiply(0.8));
                    self.stand(lines, to, None, 0.25, color, width);
                }
            }
            Entry::Thing(_) => {}
        }
    }

    /// The box around a chosen instance: only its corners, so that it stays visible itself.
    fn thing(&self, lines: &mut Lines, n: u32) {
        if self.stage.placed(n).is_empty() {
            return;
        }
        let mut edges = |place: engine::Mat4, low: Vec3, high: Vec3| {
            let at: Vec<Vec3> = corners(low, high)
                .map(|at| place.transform_point3(at))
                .collect();
            for (a, b) in EDGES {
                let (from, to) = (at[a], at[b]);
                if lines.lens().scale_at(from) * from.distance(to) < 40.0 {
                    lines.line(from, to, 1.8, CHOSEN);
                    continue;
                }
                lines.line(from, from.lerp(to, 0.24), 2.2, CHOSEN);
                lines.line(to, to.lerp(from, 0.24), 2.2, CHOSEN);
            }
        };
        let boxes = self.stage.scenery().map(|scenery| scenery.boxes(n));
        let boxes = boxes.unwrap_or_default();
        if boxes.is_empty() {
            if let Some((low, high)) = self.stage.bounds(n) {
                edges(engine::Mat4::IDENTITY, low, high);
            }
        }
        for (place, low, high) in boxes {
            edges(place, low, high);
        }
    }

    /// The signs, over everything else, and the names beside them.
    pub fn signs(&self, painter: &Painter, lines: &Lines, icons: &[Icon], hover: Option<Item>) {
        let mut said = Vec::new();
        // Names do not lie on each other, and on no sign.
        let mut taken: Vec<Rect> = icons
            .iter()
            .map(|icon| Rect::from_center_size(pos(icon.at), both(ICON * 2.0)))
            .collect();
        for icon in icons {
            let sort = match icon.item {
                Item::Spawn => None,
                Item::Of(at) => Sort::of(at),
            };
            let chosen = self.chosen.contains(&icon.item);
            let color = if chosen {
                CHOSEN
            } else {
                sort.map_or(Color32::WHITE, color)
            };
            let over = hover == Some(icon.item);
            let place = match icon.item {
                Item::Spawn => Some(self.map.spawn.at),
                Item::Of(at) => {
                    let entry = self.map.entry(at);
                    entry.and_then(|entry| place_of(self.stage, &entry))
                }
            };
            let scale = place.map_or(0.0, |at| lines.lens().scale_at(self.on(at, 0.0)));
            let near = scale > NAMED;
            // From far away the many spots and monsters would cover the map.
            let is_dot = match sort {
                Some(Sort::Spot) => !near,
                Some(Sort::Spawner) => scale < CROWDED,
                _ => false,
            };
            if chosen || over || !is_dot {
                sign(painter, icon.at, sort, color, over);
            } else {
                let line = Stroke::new(1.0, Color32::from_black_alpha(160));
                painter.circle(pos(icon.at), 3.5, color, line);
            }
            if self.show.names && near || chosen || over {
                let name = names::item(self.store, self.map, icon.item);
                // The arrows are beside what is chosen.
                let up = if chosen { ICON * 2.0 } else { 0.0 };
                let at = icon.at + Vec2::new(ICON + 5.0, -up);
                let width = name.chars().count() as f32 * 6.5;
                let around = pos(at - Vec2::new(0.0, 8.0));
                let around = Rect::from_min_size(around, engine::egui::vec2(width, 16.0));
                if chosen || over || !taken.iter().any(|one| one.intersects(around)) {
                    taken.push(around);
                    said.push((at, name, color));
                }
            }
        }
        for (at, name, color) in said {
            label(painter, at, &name, color);
        }
    }
}

fn both(side: f32) -> engine::egui::Vec2 {
    engine::egui::Vec2::splat(side)
}

const EDGES: [(usize, usize); 12] = [
    (0, 1),
    (2, 3),
    (4, 5),
    (6, 7),
    (0, 2),
    (1, 3),
    (4, 6),
    (5, 7),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];

/// Words over the scene, on a dark ground.
pub fn label(painter: &Painter, left: Vec2, text: &str, color: Color32) {
    let font = FontId::proportional(12.5);
    let words = painter.layout_no_wrap(text.to_owned(), font, color);
    let at = pos(left) - engine::egui::vec2(0.0, words.size().y * 0.5);
    let back = Rect::from_min_size(at, words.size()).expand2(engine::egui::vec2(4.0, 1.0));
    painter.rect_filled(back, 3.0, Color32::from_black_alpha(150));
    painter.galley(at, words, color);
}

fn of_person(number: u16) -> Color32 {
    // Far apart around the wheel of colours, however many there are.
    let hue = (f32::from(number) * 0.618_034).fract();
    engine::egui::ecolor::Hsva::new(hue, 0.62, 1.0, 0.9).into()
}

fn sign(painter: &Painter, at: Vec2, sort: Option<Sort>, color: Color32, over: bool) {
    let middle = pos(at);
    let radius = if over { ICON + 1.5 } else { ICON };
    painter.circle(
        middle,
        radius,
        Color32::from_rgba_unmultiplied(18, 19, 22, 225),
        Stroke::new(1.8, color),
    );
    picture(painter, middle, sort, color);
}

/// The small picture of a sort of entry. None: where players appear.
pub fn picture(painter: &Painter, c: engine::egui::Pos2, sort: Option<Sort>, color: Color32) {
    use engine::egui::vec2;
    let line = Stroke::new(1.6, color);
    match sort {
        None => {
            // A flag.
            painter.line_segment([c + vec2(-3.0, -5.5), c + vec2(-3.0, 5.5)], line);
            let cloth = vec![
                c + vec2(-3.0, -5.5),
                c + vec2(5.0, -2.8),
                c + vec2(-3.0, 0.0),
            ];
            painter.add(Drawn::convex_polygon(cloth, color, Stroke::NONE));
        }
        Some(Sort::Area) => {
            let around = [
                c + vec2(-4.5, -3.0),
                c + vec2(1.0, -5.0),
                c + vec2(5.0, 1.0),
                c + vec2(-1.0, 4.8),
                c + vec2(-4.5, -3.0),
            ];
            painter.extend(Drawn::dashed_line(&around, line, 2.6, 1.8));
        }
        Some(Sort::Spawner) => {
            // A paw.
            painter.circle_filled(c + vec2(0.0, 2.2), 3.1, color);
            for (x, y) in [(-4.3, -0.8), (-1.7, -3.8), (1.7, -3.8), (4.3, -0.8)] {
                painter.circle_filled(c + vec2(x, y), 1.5, color);
            }
        }
        Some(Sort::Portal) => {
            painter.circle_stroke(c, 4.6, line);
            painter.circle_filled(c, 1.8, color);
        }
        Some(Sort::Npc | Sort::Person) => {
            painter.circle_filled(c + vec2(0.0, -2.8), 2.3, color);
            let body = Rect::from_min_max(c + vec2(-3.6, 0.6), c + vec2(3.6, 5.2));
            painter.rect_filled(body, 2.4, color);
        }
        Some(Sort::Object) => {
            let font = FontId::proportional(13.0);
            painter.text(c, Align2::CENTER_CENTER, "!", font, color);
        }
        Some(Sort::Spot) => {
            // A pin.
            painter.circle_stroke(c + vec2(0.0, -1.6), 3.0, line);
            painter.line_segment([c + vec2(0.0, 1.4), c + vec2(0.0, 5.6)], line);
        }
        Some(Sort::Wall) => {
            for y in [-3.4, 0.0, 3.4] {
                painter.line_segment([c + vec2(-5.0, y), c + vec2(5.0, y)], line);
            }
            painter.line_segment([c + vec2(-1.5, -3.4), c + vec2(-1.5, 0.0)], line);
            painter.line_segment([c + vec2(2.0, 0.0), c + vec2(2.0, 3.4)], line);
        }
        Some(Sort::Water) => {
            for y in [-2.2, 2.2] {
                let wave = (0..=8).map(|i| {
                    let x = i as f32 * 1.25 - 5.0;
                    c + vec2(x, y + (x * 1.3).sin() * 1.3)
                });
                painter.add(Drawn::line(wave.collect(), line));
            }
        }
        Some(Sort::Bridge) => {
            let arch = (0..=8).map(|i| {
                let x = i as f32 * 1.25 - 5.0;
                c + vec2(x, 2.5 - (1.0 - (x / 5.0).powi(2)) * 4.0)
            });
            painter.add(Drawn::line(arch.collect(), line));
            painter.line_segment([c + vec2(-5.0, -3.4), c + vec2(5.0, -3.4)], line);
        }
    }
}

/// The squares by which the shape of an entry is pulled.
pub fn grips(
    painter: &Painter,
    lines: &Lines,
    stage: &Stage,
    entry: &Entry,
    active: Option<Grip>,
    point: Option<usize>,
) {
    for (grip, at) in shapes::grips(entry) {
        let Some(at) = lines.lens().on_window(stage.on(at) + Vec3::Y * ABOVE) else {
            continue;
        };
        let held = active == Some(grip) || matches!(grip, Grip::Point(i) if point == Some(i));
        let color = if held { CHOSEN } else { Color32::WHITE };
        if matches!(grip, Grip::Between(_)) {
            painter.circle(
                pos(at),
                4.0,
                color.gamma_multiply(0.75),
                Stroke::new(1.0, Color32::from_black_alpha(160)),
            );
        } else {
            square(painter, at, 5.0, color);
        }
    }
}
