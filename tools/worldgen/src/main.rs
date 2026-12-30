//! Makes `data/maps/world.map` with its pictures: one large map for the test of areas. The
//! old town lies in its corner by the sea; all else follows from `plan.rs` and a seed.
//!
//!   cargo run --release -p worldgen -- [--seed N] [--overview FOLDER] [data folder]
//!   cargo run --release -p maptool -- data          (finds the ways of the townsfolk)
//!
//! Everything in the file is made anew: what was changed in the editor is lost.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{anyhow, ensure, Context};
use gamedata::ids::{AreaId, MapId};
use gamedata::map::component::{Components, FOLDER};
use gamedata::map::file::{Area, Ground as GroundFile, MapFile, Water};
use gamedata::map::inland::Inland;
use gamedata::map::pictures::Pictures;
use gamedata::map::Draft;
use gamedata::{GameData, Shape, TerrainConfig};

mod ground;
mod maths;
mod monsters;
mod overview;
mod plan;
mod things;
mod town;

use ground::Ground;
use maths::P;
use plan::*;

fn main() -> anyhow::Result<()> {
    let (mut seed, mut folder, mut pictures) = (7u64, PathBuf::from("data"), None);
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        let mut value = || {
            arguments
                .next()
                .with_context(|| format!("{argument} needs a value"))
        };
        match argument.as_str() {
            "--seed" => seed = value()?.parse()?,
            "--overview" => pictures = Some(PathBuf::from(value()?)),
            _ => folder = PathBuf::from(argument),
        }
    }
    let start = Instant::now();
    let maps = folder.join("maps");
    let read = |key: &str| {
        let path = maps.join(format!("{key}.map"));
        let text = std::fs::read_to_string(&path).with_context(|| path.display().to_string())?;
        let mut draft = Draft::new(MapFile::parse(key, &text).map_err(anyhow::Error::msg)?);
        let read = draft.read_pictures(&maps, &TerrainConfig::default());
        read.map_err(anyhow::Error::msg)?;
        anyhow::Ok(draft)
    };
    let (old, meadow) = (read("town")?, read("meadow")?);
    let components = Components::load(&maps.join(FOLDER)).map_err(anyhow::Error::msg)?;
    let walked = old.terrain.as_ref().context("the town is flat")?.heights();
    let painted = old.painted.as_ref().context("the town has no pictures")?;

    let ground = Ground::new(seed, painted, walked);
    let (terrain, surface) = ground.finish()?;
    println!("ground: {} ms", start.elapsed().as_millis());

    let mut map = town::moved_to(&old.file, walked, terrain.heights());
    map.id = MapId(3);
    map.key = gamedata::areas::WORLD_KEY.into();
    map.name = "Stonebridge Wilds".into();
    map.safe = false;
    (map.min, map.max) = ([0.0; 2], [SIDE as f32; 2]);
    map.look.fog_start = 70.0;
    map.terrain = Some(GroundFile {
        min: ground::MIN.map(|v| v as f32),
        max: ground::MAX.map(|v| v as f32),
        low: ground::RANGE[0],
        high: ground::RANGE[1],
        water: terrain.water_level(),
    });
    // The wall, what is before the gate, and the harbour up to the end of the map.
    let corner = |x: f64, z: f64| [(TOWN[0] + x) as f32, (TOWN[1] + z) as f32];
    let ([west, north], [east, _]) = (corner(-72.0, -118.0), corner(72.0, 0.0));
    let south = SIDE as f32 - 0.5;
    map.areas.push(Area {
        id: AreaId(4),
        key: "stonebridge".into(),
        name: "Stonebridge".into(),
        shape: Shape::Polygon(vec![
            [west, north],
            [east, north],
            [east, south],
            [west, south],
        ]),
        safe: true,
    });
    quests(&mut map, &meadow.file)?;
    for river in &ground.rivers {
        let last = river.line.len() - 1;
        let points = (0..=last).step_by(3).chain((last % 3 != 0).then_some(last));
        let line = points.map(|i| {
            let [x, z] = river.line[i];
            [x, z, river.bed[i]].map(|v| ((v * 1000.0).round() / 1000.0) as f32)
        });
        map.waters.push(Water::Stream {
            line: line.collect(),
            // Up to where it meets the banks.
            width: (river.width + 2.0 * ground::DEPTH / ground::SLOPE) as f32,
            depth: ground::DEPTH as f32,
        });
    }
    for ((at, half), level) in LAKES.iter().zip(&ground.levels) {
        map.waters.push(Water::Pond {
            at: at.map(|v| v as f32),
            half: half.map(|v| v as f32),
            level: ((level * 1000.0).round() / 1000.0) as f32,
        });
    }

    let reach = monsters::Reach::new(&terrain, &Inland::of(&map.waters), map.spawn.at);
    map.spawners = monsters::spawners(seed, &ground, &reach);
    let mut builder = things::Builder::new(map, &components, &ground, seed);
    builder.places();
    builder.nature();
    let map = builder.finish()?;

    let mut draft = Draft::new(map);
    draft.terrain = Some(Arc::new(terrain));
    draft.painted = Some(Arc::new(surface));
    // Grass does not grow in what stands there. The town knows that already.
    let of_town = old.file.next;
    let terrain = draft.terrain.as_deref();
    let placed = draft.file.things.iter().filter(|t| t.n >= of_town);
    let placed = placed.flat_map(|t| gamedata::map::place::place(t, &components, terrain));
    let placed: Vec<_> = placed.collect();
    if let Some(painted) = &draft.painted {
        let after = gamedata::map::bare::follow(painted, [], &placed, [], &draft.file.waters);
        if let Some(after) = after {
            draft.painted = Some(Arc::new(after));
        }
    }

    std::fs::write(maps.join("world.map"), draft.file.to_text())?;
    let written = Pictures::of(&draft);
    let range = draft.file.terrain.as_ref();
    let done = written.write(&Pictures::default(), &maps, "world", range);
    done.map_err(|e| anyhow!(e))?;
    println!("written: {} ms", start.elapsed().as_millis());

    let sources = GameData::load_maps_to_repair(&folder)?;
    let world = sources
        .data
        .maps
        .by_key("world")
        .context("the world was not loaded")?;
    let dry = monsters::Reach::new(
        world.terrain.as_ref().context("the world is flat")?,
        &Inland::default(),
        world.spawn,
    );
    count(world, &reach, &dry);
    check(world, &reach)?;
    if let Some(folder) = pictures {
        std::fs::create_dir_all(&folder)?;
        overview::draw(world, [0.0; 2], SIDE, 3072, &folder.join("overview.png"))?;
        overview::draw(
            world,
            [0.0; 2],
            SIDE,
            1536,
            &folder.join("overview-small.png"),
        )?;
        overview::heights(world, &folder.join("heights.png"))?;
        for (name, min, side) in [
            ("town", [0.0, SIDE - 300.0], 300.0),
            ("corner-512-512", [412.0, 412.0], 200.0),
            ("corner-1024-1024", [924.0, 924.0], 200.0),
            ("corner-512-1024", [412.0, 924.0], 200.0),
            ("middleham", [600.0, 680.0], 240.0),
        ] {
            overview::draw(world, min, side, 1600, &folder.join(format!("{name}.png")))?;
        }
    }
    println!("done: {} ms", start.elapsed().as_millis());
    Ok(())
}

/// What the stories need of the old meadow: the camp of the crew with its signal fire, and
/// the den. They keep their numbers and keys, so that the same quests go on.
fn quests(map: &mut MapFile, meadow: &MapFile) -> anyhow::Result<()> {
    let of = |name: &str| {
        let place = PLACES.iter().find(|place| place.name == name);
        place
            .map(|p| p.at.map(|v| v as f32))
            .with_context(|| format!("there is no {name}"))
    };
    let (camp, den) = (of("Camp of the Crew")?, of("Greyfang's Den")?);
    for area in &meadow.areas {
        let mut area = area.clone();
        if let Shape::Circle { center, radius } = &mut area.shape {
            *center = if area.key == "crew_camp" { camp } else { den };
            *radius += 2.0;
        }
        map.areas.push(area);
    }
    for object in &meadow.objects {
        let mut object = object.clone();
        object.at = Some([camp[0] + 9.0, camp[1] + 8.0]);
        map.objects.push(object);
    }
    Ok(())
}

/// Whoever starts in the town must get everywhere on foot: over the bridges and the fords.
fn check(map: &gamedata::MapDef, reach: &monsters::Reach) -> anyhow::Result<()> {
    let places = PLACES.iter().map(|p| (p.name.to_owned(), p.at, p.radius));
    let fords = fords()
        .into_iter()
        .map(|f| ("a ford".to_owned(), f.at, 0.5));
    let herds = map.spawner.iter().map(|s| {
        let at = s.center.map(f64::from);
        ("a group of monsters".to_owned(), at, f64::from(s.radius))
    });
    for (name, at, radius) in places.chain(fords).chain(herds) {
        let share = reach.share(at, radius);
        ensure!(share > 0.6, "{name} at {at:?} cannot be reached: {share}");
    }
    Ok(())
}

/// Says what is in each area. `dry`: what could be reached if one could wade through any water.
fn count(map: &gamedata::MapDef, reach: &monsters::Reach, dry: &monsters::Reach) {
    let Some(grid) = gamedata::areas::AreaGrid::of(map) else {
        return;
    };
    println!("area  things  solid  spawners  monsters  within 40 m of a line  reached  if water were no obstacle");
    for index in 0..grid.count() {
        let here = |x: f32, z: f32| grid.index_at(x, z) == index;
        let things = map
            .scene
            .things
            .iter()
            .filter(|t| here(t.at[0], t.at[2]))
            .count();
        let solid = map.obstacle.iter().filter(|o| {
            let (gamedata::Obstacle::Box { center, .. }
            | gamedata::Obstacle::Cylinder { center, .. }) = o;
            here(center[0], center[1])
        });
        let herds: Vec<_> = map
            .spawner
            .iter()
            .filter(|s| here(s.center[0], s.center[1]))
            .collect();
        let near = herds
            .iter()
            .filter(|s| grid.depth_inside(s.center[0], s.center[1]) <= 40.0);
        let ([x0, z0], _) = grid.rect(index);
        let places = (0..128 * 128).map(|i| {
            [
                f64::from(x0) + f64::from(i % 128) * 4.0 + 2.0,
                f64::from(z0) + f64::from(i / 128) * 4.0 + 2.0,
            ]
        });
        let places: Vec<P> = places.collect();
        let part = |reach: &monsters::Reach| {
            let there = places.iter().filter(|at| reach.contains(**at)).count();
            there as f64 * 100.0 / places.len() as f64
        };
        let (open, dry) = (part(reach), part(dry));
        println!(
            "{index:4}  {things:6}  {:5}  {:8}  {:8}  {:21}  {open:5.1} %  {dry:5.1} %",
            solid.count(),
            herds.len(),
            herds.iter().map(|s| s.count).sum::<u32>(),
            near.count(),
        );
    }
    let all: u32 = map.spawner.iter().map(|s| s.count).sum();
    println!("{all} monsters; metres from the gate, and how many there:");
    let away = |s: &gamedata::Spawner| maths::far(s.center.map(f64::from), GATE);
    for ring in 0..18 {
        let from = f64::from(ring) * 100.0;
        let of = |id| {
            let here = map.spawner.iter().filter(|s| s.monster.0 == id);
            let here = here.filter(|s| (from..from + 100.0).contains(&away(s)));
            here.map(|s| s.count).sum::<u32>()
        };
        let [wolves, boars, bandits, leaders] = [1, 2, 3, 4].map(of);
        println!(
            "{from:4}  {wolves:3} wolves  {boars:3} boars  {bandits:3} bandits  {leaders} leaders"
        );
    }
}
