//! Smoke from the chimneys and the fires of the map that is being shown.

use ids::MapId;
use std::sync::{Mutex, PoisonError};

use engine::{Context, Emitter, Mat4, ParticleStyle, SpawnArea, Vec3};

/// What rises somewhere all the time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rising {
    Smoke,
    /// Of a hearth.
    Flames,
    /// Of a forge.
    Sparks,
}

/// Shared by all maps, because only one of them is shown at a time.
#[derive(Default)]
pub struct Chimneys {
    /// The map whose chimneys smoke.
    smoking: Mutex<Option<Smoking>>,
}

struct Smoking {
    map: MapId,
    /// They may be elsewhere now.
    stale: bool,
    emitters: Vec<(Rising, Vec3, Emitter)>,
}

impl Chimneys {
    /// It rises at other places now.
    pub fn forget(&self) {
        let mut smoking = self.smoking.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(smoking) = &mut *smoking {
            smoking.stale = true;
        }
    }

    /// Call every frame. `places`: what comes out where.
    pub fn show(&self, ctx: &mut Context, map: MapId, places: &[(Rising, Vec3)], on: bool) {
        let mut smoking = self.smoking.lock().unwrap_or_else(PoisonError::into_inner);
        let shown = smoking.as_ref().map(|smoking| smoking.map);
        if shown == on.then_some(map) && !smoking.as_ref().is_some_and(|s| s.stale) {
            return;
        }
        // What rises where it did goes on.
        let mut old = smoking.take().filter(|_| shown == on.then_some(map));
        let mut old = old.take().map_or_else(Vec::new, |old| old.emitters);
        if shown != on.then_some(map) {
            // Also what fights have left behind: it belongs to the other map.
            ctx.clear_particles();
        }
        if on {
            let styles = [Rising::Smoke, Rising::Flames, Rising::Sparks].map(|r| (r, style(r)));
            let emitters = places.iter().filter_map(|(rising, at)| {
                if let Some(i) = old.iter().position(|(r, a, _)| (r, a) == (rising, at)) {
                    return Some(old.swap_remove(i));
                }
                let (_, style) = styles.iter().find(|(kind, _)| kind == rising)?;
                let emitter = ctx.create_emitter(style, Mat4::from_translation(*at));
                Some((*rising, *at, emitter))
            });
            *smoking = Some(Smoking {
                map,
                stale: false,
                emitters: emitters.collect(),
            });
        }
    }
}

fn style(rising: Rising) -> ParticleStyle {
    match rising {
        Rising::Smoke => smoke(),
        Rising::Flames => ParticleStyle {
            rate: 26.0,
            area: SpawnArea::Disc(0.16),
            size: [0.42, 0.14],
            ..ParticleStyle::fire()
        },
        // Now and then one, not as from a blow.
        Rising::Sparks => ParticleStyle {
            rate: 5.0,
            life: 0.5..1.3,
            spread: 40.0,
            speed: 1.0..2.6,
            gravity: 1.6,
            ..ParticleStyle::sparks()
        },
    }
}

/// Of a small fire: thinner than the engine's.
fn smoke() -> ParticleStyle {
    let smoke = ParticleStyle::smoke();
    ParticleStyle {
        rate: 6.0,
        area: SpawnArea::Disc(0.2),
        size: [0.35, 1.9],
        color: smoke.color.map(|c| engine::Color { a: c.a * 0.7, ..c }),
        ..smoke
    }
}
