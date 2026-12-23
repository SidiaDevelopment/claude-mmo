//! The sound of the sea: three loops, each as loud as the listener is near to
//! where it comes from. How loud follows from the place alone, so nothing has to
//! be switched on or off when somebody walks to the beach.

use std::path::Path;

use engine::{Context, Loop, Shore, Sound, SoundError, Vec2, Vec3};

/// How rough the sea is that the volumes were chosen for.
const CALM: f32 = 0.35;
/// With the volume of the sound effects at its highest. Together, and with the
/// sound of the town, they stay below what a loudspeaker can do.
const VOLUMES: Heard = Heard {
    surf: 0.6,
    sea: 0.4,
    lapping: 0.4,
};
/// Metres from the waterline from which on nothing of the sea is heard: the
/// edge of the town's square.
const SILENT: f32 = 38.0;
/// Up to here the surf is at its loudest.
const AT_THE_SURF: f32 = 3.0;
/// And the sea; on the water it is everywhere.
const AT_THE_SEA: f32 = 10.0;
/// How far from the pier and the boats the lapping is heard.
const LAPPING: f32 = 12.0;
/// How loud it is where the pier leaves the sand, seen from its end.
const SHALLOW: f32 = 0.35;
/// Changes are done to two thirds after this many seconds.
const SMOOTH: f32 = 0.5;
/// How far to the side sounds are heard: sounds this near, in metres, are not
/// quite on one side. The surf is as wide as the beach.
const ASIDE: f32 = 2.0;

/// One number for each of the loops.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Heard {
    /// Waves on the sand.
    pub surf: f32,
    /// The open water.
    pub sea: f32,
    /// Water against posts and hulls.
    pub lapping: f32,
}

/// Where a coast can be heard from.
pub struct Earshot {
    /// Points on the waterline, about a metre apart.
    waterline: Vec<Vec2>,
    /// The part of the pier over water, from the sand to its end.
    pier: (Vec2, Vec2),
    boats: Vec<Vec2>,
}

impl Earshot {
    /// `depth`: how deep the calm water is at a place, negative on land.
    /// Looked at between the corners `area`. `pier`: from its land end to the
    /// other.
    pub fn new(
        depth: impl Fn(Vec2) -> f32,
        area: (Vec2, Vec2),
        pier: (Vec2, Vec2),
        boats: Vec<Vec2>,
    ) -> Self {
        let steps = (area.1 - area.0).max(Vec2::ZERO).as_uvec2();
        let wet = |x: u32, z: u32| depth(area.0 + Vec2::new(x as f32, z as f32)) >= 0.0;
        let mut waterline = Vec::new();
        for x in 0..=steps.x {
            for z in 0..=steps.y {
                let here = wet(x, z);
                // Also across: a bay can have sides that run out to sea.
                if z < steps.y && here != wet(x, z + 1) {
                    waterline.push(area.0 + Vec2::new(x as f32, z as f32 + 0.5));
                }
                if x < steps.x && here != wet(x + 1, z) {
                    waterline.push(area.0 + Vec2::new(x as f32 + 0.5, z as f32));
                }
            }
        }
        let (land, end) = pier;
        let part = (0..=20).map(|i| land.lerp(end, i as f32 / 20.0));
        let shallow = part.into_iter().find(|at| depth(*at) >= 0.0);
        Self {
            waterline,
            pier: (shallow.unwrap_or(end), end),
            boats,
        }
    }

    pub fn of_shore(
        shore: &Shore,
        area: (Vec2, Vec2),
        pier: (Vec2, Vec2),
        boats: Vec<Vec2>,
    ) -> Self {
        Self::new(|at| shore.depth_at(at.x, at.y), area, pier, boats)
    }

    /// `wet`: the listener is over the water. `sea_state`: as in the engine's
    /// water, 0 to 1.
    pub fn heard(&self, at: Vec2, wet: bool, sea_state: f32) -> Heard {
        let shore = self.nearest(at).map_or(f32::INFINITY, |p| p.distance(at));
        let surf = nearness(shore, AT_THE_SURF, SILENT);
        let sea = if wet {
            1.0
        } else {
            nearness(shore, AT_THE_SEA, SILENT)
        };
        // On the way out the water below gets deeper and the posts longer.
        let (from, to) = self.pier;
        let length = (to - from).length_squared().max(0.01);
        let along = ((at - from).dot(to - from) / length).clamp(0.0, 1.0);
        let pier = nearness(at.distance(from.lerp(to, along)), 1.5, LAPPING);
        let boats = self.boats.iter();
        let boats = boats.map(|b| nearness(at.distance(*b), 2.5, LAPPING));
        let rough = strength(sea_state);
        Heard {
            surf: surf * surf * rough,
            sea: sea * rough,
            lapping: boats.fold(pier * (SHALLOW + (1.0 - SHALLOW) * along), f32::max) * rough,
        }
    }

    /// The point of the waterline next to a place.
    pub fn nearest(&self, at: Vec2) -> Option<Vec2> {
        let distance = |p: &Vec2| p.distance_squared(at);
        let points = self.waterline.iter().copied();
        points.min_by(|a, b| distance(a).total_cmp(&distance(b)))
    }
}

/// 1 up to `full`, 0 from `silent` on, without a corner in between.
fn nearness(distance: f32, full: f32, silent: f32) -> f32 {
    let x = ((silent - distance) / (silent - full)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// 1 on a calm day; a storm is louder, and without waves the water still moves.
fn strength(sea_state: f32) -> f32 {
    let part = if sea_state.is_finite() {
        (sea_state / CALM).max(0.0)
    } else {
        1.0
    };
    (0.4 + 0.6 * part).min(1.6)
}

/// What is heard of a coast at one place.
#[derive(Debug, Clone, Copy)]
pub struct AtSea {
    pub heard: Heard,
    /// From the listener to the nearest point of the waterline.
    pub to_shore: Vec2,
}

impl AtSea {
    /// As loud as the sea is in this weather, instead of on a calm day.
    pub fn in_weather(mut self, sea_state: f32) -> Self {
        let factor = strength(sea_state) / strength(CALM);
        let heard = &mut self.heard;
        for part in [&mut heard.surf, &mut heard.sea, &mut heard.lapping] {
            *part *= factor;
        }
        self
    }
}

pub struct SeaSounds {
    surf: Sound,
    sea: Sound,
    lapping: Sound,
    /// What is heard now; follows what should be.
    now: Heard,
    side: Vec2,
    logged: Heard,
}

impl SeaSounds {
    pub fn load(ctx: &Context, sounds: &Path) -> Result<Self, SoundError> {
        let load = |name: &str| ctx.load_sound(sounds.join(format!("ambient_{name}.wav")));
        Ok(Self {
            surf: load("surf")?,
            sea: load("sea")?,
            lapping: load("lapping")?,
            now: Heard::default(),
            side: Vec2::ZERO,
            logged: Heard::default(),
        })
    }

    /// The loops of this frame. Call it every frame, with `None` where there is no
    /// sea: then there are none. `ears`: where [`engine::Audio::set_listener`] has
    /// been told.
    pub fn loops(
        &mut self,
        seconds: f32,
        coast: Option<AtSea>,
        ears: Vec3,
        volume: f32,
    ) -> Vec<Loop<'_>> {
        let Some(coast) = coast else {
            if self.now != Heard::default() {
                tracing::debug!("the sea is no longer heard");
                self.logged = Heard::default();
            }
            self.now = Heard::default();
            self.side = Vec2::ZERO;
            return Vec::new();
        };
        self.follow(coast, seconds);
        self.log(ears);
        let shore = Some(ears + Vec3::new(self.side.x, 0.0, self.side.y));
        let parts = [
            (&self.surf, self.now.surf * VOLUMES.surf, shore),
            (&self.sea, self.now.sea * VOLUMES.sea, None),
            (&self.lapping, self.now.lapping * VOLUMES.lapping, None),
        ];
        let parts = parts.map(|(sound, part, from)| Loop {
            sound,
            volume: part * volume,
            from,
        });
        parts.into()
    }

    fn follow(&mut self, coast: AtSea, seconds: f32) {
        let part = 1.0 - (-seconds.max(0.0) / SMOOTH).exp();
        let step = |now: &mut f32, then: f32| *now += (then - *now) * part;
        step(&mut self.now.surf, coast.heard.surf);
        step(&mut self.now.sea, coast.heard.sea);
        step(&mut self.now.lapping, coast.heard.lapping);
        // At the waterline itself it is on no side.
        let side = coast.to_shore * (ASIDE / coast.to_shore.length().max(3.0 * ASIDE));
        self.side += (side - self.side) * part;
    }

    /// For scripts, which nobody hears.
    fn log(&mut self, ears: Vec3) {
        let (a, b) = (self.now, self.logged);
        let changes = [a.surf - b.surf, a.sea - b.sea, a.lapping - b.lapping];
        if changes.iter().any(|c| c.abs() > 0.1) {
            self.logged = self.now;
            let Heard { surf, sea, lapping } = self.now;
            let Vec2 { x: side, y: ahead } = self.side;
            let (x, z) = (ears.x, ears.z);
            tracing::debug!(x, z, surf, sea, lapping, side, ahead, "the sea is heard");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A coast like that of the town, with a bay in it.
    fn coast() -> Earshot {
        let depth = |at: Vec2| {
            let bay = if (-30.0..-10.0).contains(&at.x) {
                6.0
            } else {
                0.0
            };
            (at.y + bay - 55.0) * 0.1
        };
        let area = (Vec2::new(-60.0, 40.0), Vec2::new(60.0, 100.0));
        let pier = (Vec2::new(8.0, 48.0), Vec2::new(8.0, 70.0));
        Earshot::new(depth, area, pier, vec![Vec2::new(5.1, 64.6)])
    }

    fn at(coast: &Earshot, x: f32, z: f32) -> Heard {
        coast.heard(Vec2::new(x, z), z > 55.0, CALM)
    }

    #[test]
    fn silent_in_the_square_and_louder_all_the_way_to_the_water() {
        let coast = coast();
        for (x, z) in [(0.0, 0.0), (10.0, 10.0), (-30.0, -20.0), (0.0, 12.0)] {
            assert_eq!(at(&coast, x, z), Heard::default(), "{x} {z}");
        }
        let mut last = Heard::default();
        for step in 0..=220 {
            let now = at(&coast, 8.0, 10.0 + step as f32 * 0.2);
            assert!(now.surf >= last.surf && now.sea >= last.sea);
            // Nothing jumps, not even at a run.
            assert!(now.surf - last.surf < 0.02 && now.sea - last.sea < 0.02);
            last = now;
        }
        let gate = at(&coast, 8.0, 40.0);
        assert!((0.15..0.7).contains(&gate.surf), "{gate:?}");
        assert!((0.5..1.0).contains(&gate.sea), "{gate:?}");
        assert_eq!(gate.lapping, 0.0);
    }

    #[test]
    fn each_is_loudest_at_its_own_place() {
        let coast = coast();
        let (water, end) = (at(&coast, 8.0, 55.0), at(&coast, 8.0, 70.0));
        assert_eq!((water.surf, water.sea, end.sea), (1.0, 1.0, 1.0));
        assert!(end.surf < 0.6 && end.surf > 0.1, "{end:?}");
        assert!(end.lapping > 0.95 && water.lapping < 0.5, "{water:?}");
        // The beach is far from the pier.
        assert_eq!(at(&coast, -35.0, 54.0).lapping, 0.0);
        // In the bay the water is nearer, also at its side.
        assert!(at(&coast, -20.0, 45.0).surf > at(&coast, 30.0, 45.0).surf);
        let side = coast.nearest(Vec2::new(-32.0, 52.0)).unwrap();
        assert!(side.x > -32.0 && side.y < 55.0, "{side}");
    }

    #[test]
    fn rougher_water_is_louder_within_limits() {
        assert!((strength(CALM) - 1.0).abs() < 1e-6);
        assert!(strength(0.0) > 0.0 && strength(0.0) < strength(0.2));
        assert!(strength(0.6) > 1.0);
        assert_eq!(strength(9.0), 1.6);
        assert!(strength(f32::NAN).is_finite());
    }

    #[test]
    fn a_coast_without_water_is_silent() {
        let area = (Vec2::ZERO, Vec2::splat(10.0));
        let dry = Earshot::new(|_| -1.0, area, (Vec2::ZERO, Vec2::ZERO), Vec::new());
        let heard = dry.heard(Vec2::splat(50.0), false, CALM);
        assert_eq!(heard, Heard::default());
        assert!(dry.nearest(Vec2::ZERO).is_none());
    }
}
