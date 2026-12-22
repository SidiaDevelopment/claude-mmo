//! `bots thin`: the thinnest path through the whole backend.

use std::time::Duration;

use anyhow::{ensure, Context, Result};
use collision::distance;
use gamedata::{MapDef, Obstacle};
use protocol::{Vec3, TICK_DT};

use crate::backend::Backend;
use crate::bot::Bot;
use crate::view::WorldView;

const WALK_METRES: f32 = 6.0;
const TOTAL_LIMIT: Duration = Duration::from_secs(60);

pub async fn run(backend: &'static Backend) -> Result<()> {
    tokio::time::timeout(TOTAL_LIMIT, scenario(backend))
        .await
        .with_context(|| format!("not finished after {} s", TOTAL_LIMIT.as_secs()))??;
    println!("OK");
    Ok(())
}

async fn scenario(backend: &'static Backend) -> Result<()> {
    let (mut walker, mut watcher) = tokio::try_join!(enter(backend), enter(backend))?;
    println!(
        "{} and {} logged in and entered the world (round trip to the gateway {} ms)",
        walker.name,
        watcher.name,
        walker.rtt().as_millis()
    );

    let seen = |name: String| move |view: &WorldView| view.player(&name).map(|p| p.position);
    walker
        .wait_until("the other bot to appear", seen(watcher.name.clone()))
        .await?;
    let seen_from = watcher
        .wait_until("the other bot to appear", seen(walker.name.clone()))
        .await?;
    println!("each sees the other");

    let me = walker.me()?;
    let map = backend
        .data
        .maps
        .get(&me.map)
        .with_context(|| format!("map {:?} is not in the data", me.map))?;
    let player = &backend.data.game.player;
    let dir = open_direction(map, me.position, WALK_METRES + 1.0, player.radius)
        .context("no free straight path of a few metres around the spawn point")?;
    let steps = (WALK_METRES / (player.move_speed * TICK_DT))
        .round()
        .max(1.0);
    let expected = steps * player.move_speed * TICK_DT;
    let walk = walker.walk(dir, steps as u32).await?;

    let walked = distance(walk.from, walk.to);
    println!(
        "{} walked {walked:.2} m of {expected:.2} m, confirmed in {} position updates",
        walker.name, walk.position_changes
    );
    // The server may drop inputs that arrive in a burst, so a little less is
    // fine; more than the speed allows never is.
    ensure!(
        walked >= expected * 0.6,
        "the walker moved only {walked:.2} m instead of {expected:.2} m"
    );
    ensure!(
        walked <= expected + 0.05,
        "the walker moved {walked:.2} m, more than the possible {expected:.2} m"
    );
    ensure!(
        walk.position_changes >= 3,
        "the walker's position jumped instead of advancing step by step"
    );

    // The entry for the very last step may be lost and is not repeated, so
    // the watcher may end up a step or two behind.
    let name = walker.name.clone();
    let near_end = |view: &WorldView| {
        let entity = view.player(&name)?;
        (distance(entity.position, walk.to) <= 1.0)
            .then_some((entity.position, entity.position_changes))
    };
    watcher
        .wait_until("the walker's movement", near_end)
        .await?;
    watcher.idle(Duration::from_millis(500)).await?; // The rest of the walk.
    let (seen_to, changes) =
        near_end(&watcher.view).context("the watcher lost sight of the walker")?;
    println!(
        "{} saw it move {:.2} m in {changes} position updates, ending {:.2} m from the confirmed position",
        watcher.name,
        distance(seen_from, seen_to),
        distance(seen_to, walk.to)
    );
    ensure!(
        changes >= 3,
        "the watcher saw the walker jump instead of moving step by step"
    );

    walker.leave_world().await?;
    watcher
        .wait_until("the walker to disappear", |view| {
            view.player(&name).is_none().then_some(())
        })
        .await?;
    watcher.leave_world().await?;
    walker.disconnect().await;
    watcher.disconnect().await;
    println!("both left");
    Ok(())
}

async fn enter(backend: &'static Backend) -> Result<Bot> {
    let mut bot = Bot::join(backend).await?;
    let character = bot.create_character().await?;
    ensure!(
        character.name == bot.name,
        "asked for character {} but got {}",
        bot.name,
        character.name
    );
    bot.enter_world().await?;
    Ok(bot)
}

/// A direction in which a player can walk `length` metres in a straight line
/// without touching an obstacle or the edge of the map.
pub fn open_direction(map: &MapDef, from: Vec3, length: f32, radius: f32) -> Option<[f32; 2]> {
    let margin = radius + 0.1;
    let free = |x: f32, z: f32| {
        let inside = x - margin > map.min[0]
            && x + margin < map.max[0]
            && z - margin > map.min[1]
            && z + margin < map.max[1];
        inside
            && map.obstacle.iter().all(|obstacle| match obstacle {
                Obstacle::Box {
                    center,
                    half_extents,
                    ..
                } => {
                    let dx = ((x - center[0]).abs() - half_extents[0]).max(0.0);
                    let dz = ((z - center[1]).abs() - half_extents[1]).max(0.0);
                    dx.hypot(dz) > margin
                }
                Obstacle::Cylinder { center, radius, .. } => {
                    (x - center[0]).hypot(z - center[1]) > radius + margin
                }
            })
    };
    (0..16)
        .map(|i| (i as f32 * std::f32::consts::TAU / 16.0).sin_cos())
        .map(|(x, z)| [x, z])
        .find(|dir| {
            let samples = (length / 0.1).ceil() as u32;
            (0..=samples).all(|i| {
                let along = length * i as f32 / samples as f32;
                free(from.x + dir[0] * along, from.z + dir[1] * along)
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_around_obstacles_and_edges() {
        let mut map = MapDef {
            key: "m".into(),
            name: "M".into(),
            min: [-10.0, -10.0],
            max: [10.0, 10.0],
            spawn: [0.0, 0.0],
            spawn_radius: 0.0,
            obstacle: vec![],
            spawner: vec![],
            safe: false,
            portal: vec![],
            npc: vec![],
        };
        let origin = Vec3::default();
        assert_eq!(open_direction(&map, origin, 5.0, 0.4), Some([0.0, 1.0]));
        // A wall on the +z side.
        map.obstacle.push(Obstacle::Box {
            center: [0.0, 3.0],
            half_extents: [10.0, 0.5],
            height: 1.0,
        });
        let dir = open_direction(&map, origin, 5.0, 0.4).unwrap();
        assert!(dir[1] * 5.0 < 2.1, "{dir:?} leads into the wall");
        assert_eq!(open_direction(&map, origin, 50.0, 0.4), None);
    }
}
