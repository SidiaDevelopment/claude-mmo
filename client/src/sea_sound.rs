//! The sound of the sea: three loops, each as loud as the listener is near to
//! where it comes from. How loud follows from the place alone, so nothing has to
//! be switched on or off when somebody walks to the beach.
//!
//! They are recordings of real water, see `assets/sounds/CREDITS.md`. Their
//! lengths differ, each begins somewhere else every time, and each gets a little
//! louder and quieter by itself, so together they never repeat.

use std::f32::consts::TAU;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use engine::{Context, Loop, Shore, Sound, SoundError, Vec2, Vec3};

/// How rough the sea is that the volumes were chosen for.
const CALM: f32 = 0.35;
/// With the volume of the sound effects at its highest. The sea is background:
/// at the waterline and on the pier all of it together is about 8 dB quieter
/// than the town was with its first, generated sounds. The files are all equally loud.
const VOLUMES: Heard = Heard {
    surf: 0.22,
    sea: 0.11,
    lapping: 0.18,
};
/// Metres from the waterline from which on nothing of the sea is heard. That is
/// between the town's square and the opening in its wall.
const SILENT: f32 = 30.0;
/// Up to here the surf is at its loudest.
const AT_THE_SURF: f32 = 3.0;
/// And the sea; on the water it is everywhere.
const AT_THE_SEA: f32 = 6.0;
/// From there on, so many metres inland make it 8.7 dB quieter: hardly to be
/// heard any more at the opening of the wall, 11 m from the nearest water.
const FADES: f32 = 5.0;
/// How far from the pier's posts and the boats the lapping is heard.
const LAPPING: f32 = 7.0;
/// How loud it is where the pier leaves the sand, seen from its end.
const SHALLOW: f32 = 0.3;
/// Each loop wanders this far up and down, in decibels, ...
const DRIFT: f32 = 1.5;
/// ... in two swings of this many seconds that hardly ever meet again.
const SWINGS: (f32, f32) = (47.0, 29.3);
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
    pier: Option<(Vec2, Vec2)>,
    boats: Vec<Vec2>,
}

impl Earshot {
    /// `depth`: how deep the calm water is at a place, negative on land.
    /// Looked at between the corners `area`. `pier`: from its land end to the
    /// other.
    pub fn new(
        depth: impl Fn(Vec2) -> f32,
        area: (Vec2, Vec2),
        pier: Option<(Vec2, Vec2)>,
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
        let over_water = |(land, end): (Vec2, Vec2)| {
            let mut part = (0..=20).map(|i| land.lerp(end, i as f32 / 20.0));
            let shallow = part.find(|at| depth(*at) >= 0.0);
            (shallow.unwrap_or(end), end)
        };
        Self {
            waterline,
            pier: pier.map(over_water),
            boats,
        }
    }

    pub fn of_shore(
        shore: &Shore,
        area: (Vec2, Vec2),
        pier: Option<(Vec2, Vec2)>,
        boats: Vec<Vec2>,
    ) -> Self {
        Self::new(|at| shore.depth_at(at.x, at.y), area, pier, boats)
    }

    /// `wet`: the listener is over the water. `sea_state`: as in the engine's
    /// water, 0 to 1.
    pub fn heard(&self, at: Vec2, wet: bool, sea_state: f32) -> Heard {
        let shore = self.nearest(at).map_or(f32::INFINITY, |p| p.distance(at));
        let surf = fading(shore, AT_THE_SURF);
        let sea = if wet { 1.0 } else { fading(shore, AT_THE_SEA) };
        // On the way out the water below gets deeper and the posts longer.
        let pier = self.pier.map_or(0.0, |(from, to)| {
            let length = (to - from).length_squared().max(0.01);
            let along = ((at - from).dot(to - from) / length).clamp(0.0, 1.0);
            let near = nearness(at.distance(from.lerp(to, along)), 2.0, LAPPING);
            near * (SHALLOW + (1.0 - SHALLOW) * along)
        });
        let boats = self.boats.iter();
        let boats = boats.map(|b| nearness(at.distance(*b), 2.5, LAPPING));
        let rough = strength(sea_state);
        Heard {
            surf: surf * rough,
            sea: sea * rough,
            lapping: boats.fold(pier, f32::max) * rough,
        }
    }

    /// The point of the waterline next to a place.
    pub fn nearest(&self, at: Vec2) -> Option<Vec2> {
        let distance = |p: &Vec2| p.distance_squared(at);
        let points = self.waterline.iter().copied();
        points.min_by(|a, b| distance(a).total_cmp(&distance(b)))
    }
}

/// 1 up to `full`, then quieter by as many decibels with every metre, which the
/// ear takes for even; 0 from [`SILENT`] on.
fn fading(distance: f32, full: f32) -> f32 {
    let left = |distance: f32| (-(distance - full).max(0.0) / FADES).exp();
    let end = left(SILENT);
    ((left(distance) - end) / (1.0 - end)).max(0.0)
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

/// How far a loop is from its usual loudness after some seconds. `begin`: where
/// it was at first, 0 to 1.
pub fn drift(seconds: f32, begin: f32) -> f32 {
    let swing = |length: f32, begin: f32| (TAU * (seconds / length + begin)).sin();
    let decibels = 0.55 * swing(SWINGS.0, begin) + 0.45 * swing(SWINGS.1, begin * 3.7);
    10.0f32.powf(DRIFT * decibels / 20.0)
}

/// From 0 to 1, somewhere else for each `which` and every time.
pub fn anywhere(which: u32) -> f32 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_or(0, |passed| passed.subsec_micros());
    let mixed = (now ^ (which << 24)).wrapping_mul(0x9E37_79B9);
    (mixed >> 8) as f32 / (1u32 << 24) as f32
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
    /// Since the sea began to be heard, in seconds; `None` while there is none.
    passed: Option<f32>,
    /// Of surf, sea and lapping, for [`drift`].
    begins: [f32; 3],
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
            passed: None,
            begins: [0.0; 3],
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
            self.passed = None;
            return Vec::new();
        };
        let passed = match self.passed {
            Some(before) => before + seconds,
            None => {
                self.begin();
                0.0
            }
        };
        self.passed = Some(passed);
        self.follow(coast, seconds);
        self.log(ears);
        let shore = Some(ears + Vec3::new(self.side.x, 0.0, self.side.y));
        let parts = [
            (&self.surf, self.now.surf * VOLUMES.surf, shore),
            (&self.sea, self.now.sea * VOLUMES.sea, None),
            (&self.lapping, self.now.lapping * VOLUMES.lapping, None),
        ];
        let mut begins = self.begins.iter();
        let parts = parts.map(|(sound, part, from)| Loop {
            sound,
            volume: part * drift(passed, begins.next().copied().unwrap_or(0.0)) * volume,
            from,
        });
        parts.into()
    }

    /// Lets each of them start at another place than the last time.
    fn begin(&mut self) {
        let sounds = [&mut self.surf, &mut self.sea, &mut self.lapping];
        for ((which, sound), begin) in (0..).zip(sounds).zip(&mut self.begins) {
            *begin = anywhere(which);
            *sound = sound.starting_at(*begin * sound.duration());
        }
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
        if changes.iter().any(|c| c.abs() > 0.05) {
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
        let pier = Some((Vec2::new(8.0, 48.0), Vec2::new(8.0, 70.0)));
        Earshot::new(depth, area, pier, vec![Vec2::new(5.1, 64.6)])
    }

    fn at(coast: &Earshot, x: f32, z: f32) -> Heard {
        coast.heard(Vec2::new(x, z), z > 55.0, CALM)
    }

    #[test]
    fn silent_in_the_square_and_louder_all_the_way_to_the_water() {
        let coast = coast();
        for (x, z) in [(0.0, 0.0), (10.0, 10.0), (-30.0, -20.0), (0.0, 16.0)] {
            assert_eq!(at(&coast, x, z), Heard::default(), "{x} {z}");
        }
        let mut last = Heard::default();
        for step in 0..=220 {
            let now = at(&coast, 8.0, 10.0 + step as f32 * 0.2);
            assert!(now.surf >= last.surf && now.sea >= last.sea);
            // Nothing jumps, not even at a run.
            assert!(now.surf - last.surf < 0.045 && now.sea - last.sea < 0.045);
            last = now;
        }
        let gate = at(&coast, 8.0, 40.0);
        // Hardly to be heard at the opening of the wall.
        assert!((0.02..0.25).contains(&gate.surf), "{gate:?}");
        assert!((0.02..0.35).contains(&gate.sea), "{gate:?}");
        assert_eq!(gate.lapping, 0.0);
    }

    #[test]
    fn each_is_loudest_at_its_own_place() {
        let coast = coast();
        let (water, end) = (at(&coast, 8.0, 55.0), at(&coast, 8.0, 70.0));
        assert_eq!((water.surf, water.sea, end.sea), (1.0, 1.0, 1.0));
        assert!(end.surf < 0.6 && end.surf > 0.05, "{end:?}");
        assert!(end.lapping > 0.95 && water.lapping < 0.5, "{water:?}");
        // Only at the pier and the boats, not on the beach beside them.
        for (x, z) in [(-35.0, 54.0), (18.0, 54.0), (0.0, 54.0), (8.0, 45.0)] {
            assert_eq!(at(&coast, x, z).lapping, 0.0, "{x} {z}");
        }
        assert!(at(&coast, 5.1, 66.0).lapping > 0.95);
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

    /// With the height map that the water is drawn with.
    #[test]
    fn the_towns_beach_is_heard_from_its_waterline() {
        let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/models");
        let picture = std::fs::read(models.join("beach.height.png")).unwrap();
        let text = std::fs::read_to_string(models.join("beach.height.json")).unwrap();
        let about: serde_json::Value = serde_json::from_str(&text).unwrap();
        let number = |v: &serde_json::Value| v.as_f64().unwrap() as f32;
        let edge = Vec2::new(0.0, 40.0);
        let corner = |v: &serde_json::Value| Vec2::new(number(&v[0]), number(&v[1])) + edge;
        let range = (number(&about["height_min"]), number(&about["height_max"]));
        let level = number(&about["water_level"]);
        let corners = (corner(&about["min"]), corner(&about["max"]));
        let shore = Shore::from_height_map(&picture, corners, range, level).unwrap();
        let area = (Vec2::new(-100.0, 40.0), Vec2::new(100.0, 100.0));
        let pier = Some((Vec2::new(8.0, 48.0), Vec2::new(8.0, 70.0)));
        let coast = Earshot::of_shore(&shore, area, pier, vec![Vec2::new(5.1, 64.6)]);
        // Every point of the line is where the calm water ends, bays and spit too.
        assert!(coast.waterline.len() > 200);
        for p in &coast.waterline {
            assert!(shore.depth_at(p.x, p.y).abs() < 0.35, "{p}");
        }
        let heard = |x: f32, z: f32| {
            let heard = coast.heard(Vec2::new(x, z), shore.depth_at(x, z) >= 0.0, CALM);
            println!("{x} {z}: {heard:?}");
            heard
        };
        for (x, z) in [(0.0, 0.0), (8.0, 14.0), (-14.0, 12.0), (14.0, 12.0)] {
            assert_eq!(heard(x, z), Heard::default(), "{x} {z}");
        }
        let gate = heard(8.0, 40.0);
        assert!(gate.surf > 0.02 && gate.surf < 0.25, "{gate:?}");
        assert!(gate.sea < 0.4, "{gate:?}");
        for z in [48.0, 52.0, 55.0, 60.0, 65.0] {
            heard(8.0, z);
        }
        let end = heard(8.0, 70.0);
        assert!(
            end.lapping > 0.95 && end.sea == 1.0 && end.surf < 0.6,
            "{end:?}"
        );
    }

    #[test]
    fn the_loudness_wanders_slowly_and_not_far() {
        let mut last = drift(0.0, 0.3);
        for step in 1..20_000 {
            let now = drift(step as f32 / 60.0, 0.3);
            assert!((0.84..1.19).contains(&now), "{now}");
            assert!((now - last).abs() < 0.001);
            last = now;
        }
        for which in 0..3 {
            assert!((0.0..1.0).contains(&anywhere(which)));
        }
        assert_ne!(anywhere(0), anywhere(1));
    }

    #[test]
    fn a_coast_without_water_is_silent() {
        let area = (Vec2::ZERO, Vec2::splat(10.0));
        let dry = Earshot::new(|_| -1.0, area, Some((Vec2::ZERO, Vec2::ZERO)), Vec::new());
        let heard = dry.heard(Vec2::splat(50.0), false, CALM);
        assert_eq!(heard, Heard::default());
        assert!(dry.nearest(Vec2::ZERO).is_none());
    }
}
