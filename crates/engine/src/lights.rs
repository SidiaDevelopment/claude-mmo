//! Local lights: lanterns, windows, fires, portals and spells. What the game
//! says about them, and which of them there are in a frame. `render/lights.rs`
//! finds out which of them reach which part of the picture, and
//! `render/local_shadow.rs` draws their shadows.

use std::sync::{Arc, Weak};
use std::time::Duration;

use glam::Vec3;

use crate::Color;

/// Sharp shadows of local lights at most at the same time. `lights.wgsl` has the
/// same number.
pub(crate) const MOST_LIGHT_SHADOWS: u32 = 32;
/// The same for the plain ones, which all other lights have; see
/// `render/local_shadow.rs`. Also in `lights.wgsl`.
pub(crate) const MOST_PLAIN_SHADOWS: u32 = 128;

/// A light at a place, shining to all sides or as a [`Cone`]. Keep one with
/// [`Context::create_light`](crate::Context::create_light), or give it for one
/// frame with [`Context::draw_light`](crate::Context::draw_light).
/// `crates/engine/LIGHTS.md` has advice.
///
/// Take the closest of the ready ones and change it:
/// `PointLight { radius: 6.0, ..PointLight::lantern(position) }`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointLight {
    pub position: Vec3,
    pub color: Color,
    /// How bright a white surface is that faces the light at one metre, in the
    /// unit of [`Light::color`](crate::Light::color). It falls with the square
    /// of the distance.
    pub intensity: f32,
    /// Metres at which it has faded to nothing. The cost of a light grows with
    /// the part of the picture within its radius.
    pub radius: f32,
    /// About how large the thing is that shines, in metres: closer than this
    /// the light does not get much brighter any more.
    pub size: f32,
    /// Shines only into a cone.
    pub cone: Option<Cone>,
    /// Whether things throw shadows. Only the closest of these lights have sharp
    /// ones; see [`LocalLighting::shadows`]. Not for lights that exist for
    /// one frame only, or for flashes.
    pub shadows: bool,
    /// What is closer to the light than this throws no shadow: the housing of a
    /// lantern, the logs of a fire.
    pub shadow_start: f32,
    /// While it has no shadows of its own, it lights nothing above itself: a
    /// lantern far away does not shine through the roof that it hangs under.
    /// Only together with [`shadows`](Self::shadows), and not for a cone.
    pub capped: bool,
    /// It never moves. With [`ShadowQuality::still`](crate::ShadowQuality::still) its
    /// light and its shadows are worked out once, without flicker. Not for a cone.
    pub still: Option<Still>,
    pub flicker: Flicker,
}

/// For a [`PointLight`] that does not shine to all sides.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cone {
    /// Any length except zero.
    pub direction: Vec3,
    /// Degrees from the middle to where the light begins to fade...
    pub inner: f32,
    /// ...and to where it ends; at most 90.
    pub outer: f32,
}

/// Brightness that changes like that of a fire. It follows from the time alone:
/// the same time is always equally bright.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flicker {
    /// How much darker it gets at most, 0 to 1.
    pub amount: f32,
    /// Changes in a second, roughly.
    pub speed: f32,
    /// Lights with different numbers do not flicker together. Lights made with
    /// [`Context::create_light`](crate::Context::create_light) never do.
    pub seed: u32,
}

impl Flicker {
    pub const NONE: Self = Self {
        amount: 0.0,
        speed: 0.0,
        seed: 0,
    };
    /// An open fire.
    pub const FIRE: Self = Self {
        amount: 0.35,
        speed: 7.0,
        seed: 0,
    };
    /// A flame behind glass.
    pub const LANTERN: Self = Self {
        amount: 0.10,
        speed: 4.0,
        seed: 0,
    };

    /// Factor on the brightness at this time in seconds, from `1 - amount`
    /// to 1.
    pub fn at(&self, time: f64) -> f32 {
        let amount = self.amount.clamp(0.0, 1.0);
        let time = time * f64::from(self.speed);
        if !(amount > 0.0 && time.is_finite()) {
            return 1.0;
        }
        // A slow change with a quick one on top.
        let slow = noise(time * 0.37, self.seed);
        let quick = noise(time, self.seed ^ 0x5bd1_e995);
        1.0 - amount * (0.55 * slow + 0.45 * quick)
    }
}

/// 0 to 1, smooth, another random value at each whole number.
fn noise(at: f64, seed: u32) -> f32 {
    let value = |step: i64| {
        // The last steps of `splitmix64`.
        let mut n = (step as u64).wrapping_add(u64::from(seed).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((n ^ (n >> 31)) >> 40) as f32 / 16_777_215.0
    };
    let step = at.floor();
    let part = (at - step) as f32;
    let part = part * part * (3.0 - 2.0 * part);
    let (from, to) = (value(step as i64), value(step as i64 + 1));
    from + (to - from) * part
}

impl Default for PointLight {
    /// White, 1 at one metre, 8 metres far, without shadows.
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            color: Color::WHITE,
            intensity: 1.0,
            radius: 8.0,
            size: 0.2,
            cone: None,
            shadows: false,
            shadow_start: 0.3,
            capped: false,
            still: None,
            flicker: Flicker::NONE,
        }
    }
}

/// How many [`Still::group`]s there can be.
pub(crate) const STILL_GROUPS: usize = 2;

/// Lamps that are turned up and down together, so that nothing has to be worked out
/// again for that. They all have the colour of the first one of their group. Create
/// also those that are off, with an intensity of 0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Still {
    /// 0 or 1.
    pub group: usize,
    /// The [`intensity`](PointLight::intensity) when the group is fully on. What it is
    /// now, as a part of that, is the same for the whole group.
    pub full: f32,
}

impl PointLight {
    pub(crate) fn is_still(&self) -> bool {
        self.still.is_some() && self.cone.is_none()
    }

    /// A lantern in a street.
    pub fn lantern(position: Vec3) -> Self {
        Self {
            position,
            color: Color::linear(1.0, 0.50, 0.22),
            intensity: 8.0,
            radius: 12.0,
            size: 0.3,
            shadows: true,
            shadow_start: 0.45,
            capped: true,
            flicker: Flicker::LANTERN,
            ..Self::default()
        }
    }

    /// What falls out of a lit window; `outwards` is away from the wall. Place
    /// it a little in front of the glass.
    pub fn window(position: Vec3, outwards: Vec3) -> Self {
        Self {
            position,
            color: Color::linear(1.0, 0.56, 0.28),
            intensity: 2.5,
            radius: 6.0,
            size: 0.6,
            cone: Some(Cone {
                direction: outwards + Vec3::NEG_Y * 0.4,
                inner: 30.0,
                outer: 80.0,
            }),
            ..Self::default()
        }
    }

    /// A fire on the ground; `position` is about 0.7 metres above it. What is
    /// closer than 0.4 metres throws no shadow.
    pub fn campfire(position: Vec3) -> Self {
        Self {
            position,
            color: Color::linear(1.0, 0.36, 0.11),
            intensity: 11.0,
            radius: 14.0,
            size: 0.5,
            shadows: true,
            shadow_start: 0.4,
            flicker: Flicker::FIRE,
            ..Self::default()
        }
    }

    /// In a hand or on a wall. Without shadows, because who carries it would
    /// throw a large one.
    pub fn torch(position: Vec3) -> Self {
        Self {
            position,
            color: Color::linear(1.0, 0.40, 0.14),
            intensity: 4.0,
            radius: 9.0,
            size: 0.25,
            flicker: Flicker::FIRE,
            ..Self::default()
        }
    }

    /// Something large that glows by magic.
    pub fn portal(position: Vec3, color: Color) -> Self {
        Self {
            position,
            color,
            intensity: 8.0,
            radius: 12.0,
            size: 1.2,
            flicker: Flicker {
                amount: 0.15,
                speed: 1.5,
                seed: 0,
            },
            ..Self::default()
        }
    }

    /// A spell in flight, or, brighter, where it strikes.
    pub fn spell(position: Vec3, color: Color) -> Self {
        Self {
            position,
            color,
            intensity: 5.0,
            radius: 7.0,
            size: 0.3,
            ..Self::default()
        }
    }

    /// `None` if nothing of it would be seen.
    fn checked(mut self) -> Option<Self> {
        let [r, g, b, _] = self.color.to_array();
        let numbers = [r, g, b, self.intensity, self.radius, self.size];
        if !self.position.is_finite() || !numbers.iter().all(|n| n.is_finite()) {
            return None;
        }
        // Light that takes light away is not meant to exist.
        self.color = Color::linear(r.max(0.0), g.max(0.0), b.max(0.0));
        self.radius = self.radius.min(1000.0);
        self.size = self.size.clamp(0.01, 100.0);
        self.shadow_start = if self.shadow_start.is_finite() {
            self.shadow_start.clamp(0.02, (self.radius * 0.5).max(0.02))
        } else {
            0.3
        };
        self.cone = match self.cone {
            Some(cone) if cone.direction.is_finite() && cone.outer.is_finite() => {
                let outer = cone.outer.clamp(1.0, 90.0);
                Some(Cone {
                    direction: cone.direction.normalize_or(Vec3::NEG_Y),
                    inner: cone.inner.clamp(0.0, outer - 0.5).max(0.0),
                    outer,
                })
            }
            _ => None,
        };
        let light = self.intensity * (self.color.r + self.color.g + self.color.b);
        (light > 1e-4 && self.radius > 0.01).then_some(self)
    }
}

/// How local lights are drawn: for the options of the player. Set it with
/// [`Context::set_local_lighting`](crate::Context::set_local_lighting).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalLighting {
    /// How many lights may have sharp shadows at the same time, 0 to 32: of those
    /// with [`PointLight::shadows`] the ones closest to what the camera looks at.
    /// The others have soft ones, in which nobody who walks is. With 0 no light
    /// has any.
    pub shadows: u32,
    /// Texels along each side of a shadow map. A light has six, and all of them
    /// are kept: with many lights, take fewer texels.
    pub shadow_resolution: u32,
    /// Shadow maps that are drawn in one frame at most, beside a few with the
    /// player's own character, which never wait. What did not change is not drawn
    /// again; what is left over waits, the closer the shorter.
    pub shadow_updates: u32,
    /// How much daylight outshines local lights, 0 to 1. An eye gets used to the
    /// sun and does not notice a lantern at noon; the exposure stays the same,
    /// so it is the lights that get weaker. 0 for a map where that is wrong, such
    /// as rooms with a bright sky.
    pub daylight: f32,
    /// The light of the lamps that stand still ([`PointLight::still`]) is worked out once
    /// for the [`Surroundings`](crate::Surroundings) and only read after that, which costs
    /// far less than to add up every lamp for every pixel. They do not flicker then, nothing
    /// shines in their light, and who moves throws no shadow in it.
    pub still: bool,
}

impl Default for LocalLighting {
    fn default() -> Self {
        Self {
            shadows: 2,
            shadow_resolution: 512,
            shadow_updates: 8,
            daylight: 1.0,
            still: false,
        }
    }
}

impl LocalLighting {
    pub(crate) fn checked(self) -> Self {
        Self {
            shadows: self.shadows.min(MOST_LIGHT_SHADOWS),
            shadow_resolution: self.shadow_resolution.clamp(64, 2048),
            shadow_updates: self.shadow_updates.max(1),
            daylight: if self.daylight.is_finite() {
                self.daylight.clamp(0.0, 1.0)
            } else {
                1.0
            },
            still: self.still,
        }
    }
}

/// What the local lights of the previous frame were; see
/// [`Context::local_light_stats`](crate::Context::local_light_stats).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LocalLightStats {
    /// In the world.
    pub lights: usize,
    /// Those whose light may be in view.
    pub seen: usize,
    /// Entries in the lists of all cells of the view.
    pub entries: usize,
    /// Lights that have shadows.
    pub shadowed: usize,
    /// Shadow maps that were drawn.
    pub shadow_maps: usize,
    pub shadow_draw_calls: usize,
    /// Time of the graphics device for them, which is part of
    /// [`GpuTimes::shadows`](crate::GpuTimes::shadows).
    pub shadow_time: Duration,
    /// Sharp shadow maps in view that show something as it no longer is, because more
    /// had changed than may be drawn in a frame.
    pub waiting: usize,
    /// For how many frames the oldest of them has been wrong.
    pub oldest: u32,
    /// The same for those with somebody who walks where the camera is aimed at: the
    /// player's own character.
    pub oldest_own: u32,
}

/// A light that shines until this is dropped; see
/// [`Context::create_light`](crate::Context::create_light).
#[derive(Debug)]
pub struct LocalLight {
    id: u64,
    _alive: Arc<()>,
}

struct Kept {
    id: u64,
    /// Whether the game still has the [`LocalLight`].
    handle: Weak<()>,
    on: bool,
    light: PointLight,
}

struct Flash {
    light: PointLight,
    begin: f64,
    seconds: f32,
}

/// One light of a frame, with everything that depends on the time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ShiningLight {
    /// `None` for one that nobody can recognise in the next frame.
    pub id: Option<u64>,
    pub light: PointLight,
    /// Factor on its intensity.
    pub now: f32,
}

#[derive(Default)]
pub(crate) struct LightSystem {
    kept: Vec<Kept>,
    next_id: u64,
    flashes: Vec<Flash>,
    /// For this frame only.
    drawn: Vec<PointLight>,
    clock: f64,
    /// Instead of the clock.
    fixed: Option<f64>,
    pub settings: LocalLighting,
}

impl LightSystem {
    pub fn begin_frame(&mut self, clock: f64) {
        self.clock = clock;
        self.drawn.clear();
    }

    pub fn set_time(&mut self, time: Option<f64>) {
        self.fixed = time.filter(|t| t.is_finite());
    }

    fn now(&self) -> f64 {
        self.fixed.unwrap_or(self.clock)
    }

    /// Seconds that really pass, for blending.
    pub fn clock(&self) -> f64 {
        self.clock
    }

    pub fn create(&mut self, light: PointLight) -> LocalLight {
        self.next_id += 1;
        let alive = Arc::new(());
        self.kept.push(Kept {
            id: self.next_id,
            handle: Arc::downgrade(&alive),
            on: true,
            light,
        });
        LocalLight {
            id: self.next_id,
            _alive: alive,
        }
    }

    fn find(&mut self, light: &LocalLight) -> Option<&mut Kept> {
        // The ids only ever grow.
        let place = self.kept.binary_search_by_key(&light.id, |k| k.id).ok()?;
        self.kept.get_mut(place)
    }

    pub fn change(&mut self, light: &LocalLight, change: impl FnOnce(&mut PointLight)) {
        if let Some(kept) = self.find(light) {
            change(&mut kept.light);
        }
    }

    pub fn switch(&mut self, light: &LocalLight, on: bool) {
        if let Some(kept) = self.find(light) {
            kept.on = on;
        }
    }

    pub fn draw(&mut self, light: PointLight) {
        self.drawn.push(light);
    }

    pub fn flash(&mut self, light: PointLight, seconds: f32) {
        if seconds.is_finite() && seconds > 0.0 {
            self.flashes.push(Flash {
                light,
                begin: self.now(),
                seconds,
            });
        }
    }

    /// Forgets those that have ended. Call once for each frame, after the game.
    pub fn update(&mut self) {
        let now = self.now();
        self.kept.retain(|kept| kept.handle.strong_count() > 0);
        self.flashes
            .retain(|f| now - f.begin < f64::from(f.seconds));
    }

    pub fn len(&self) -> usize {
        self.kept.len() + self.flashes.len() + self.drawn.len()
    }

    /// Those that stand still, also while they are off: fully on, and which part of that
    /// they are now.
    pub fn still(&self) -> impl Iterator<Item = (PointLight, f32)> + '_ {
        let kept = self.kept.iter().filter(|kept| kept.on);
        kept.filter_map(|kept| {
            let mut light = kept.light;
            let still = light.still.filter(|s| s.group < STILL_GROUPS)?;
            light.intensity = still.full;
            let light = light.checked().filter(PointLight::is_still)?;
            let part = kept.light.intensity / still.full;
            Some((light, if part.is_finite() { part.max(0.0) } else { 0.0 }))
        })
    }

    /// All that shine in this frame.
    pub fn shining(&self) -> impl Iterator<Item = ShiningLight> + '_ {
        let now = self.now();
        let kept = self.kept.iter().filter(|kept| kept.on).map(|kept| {
            let mut light = kept.light;
            // Neighbours made in one go do not flicker together.
            light.flicker.seed = light
                .flicker
                .seed
                .wrapping_add((kept.id as u32).wrapping_mul(0x9e37_79b9));
            (Some(kept.id), light, 1.0)
        });
        let flashes = self.flashes.iter().filter_map(move |flash| {
            let part = (now - flash.begin) as f32 / flash.seconds;
            // Bright at once, then fading quickly and ending softly.
            let left = 1.0 - part;
            (0.0..1.0)
                .contains(&part)
                .then_some((None, flash.light, left * left))
        });
        let drawn = self.drawn.iter().map(|light| (None, *light, 1.0));
        kept.chain(flashes)
            .chain(drawn)
            .filter_map(move |(id, light, part)| {
                let light = light.checked()?;
                Some(ShiningLight {
                    id,
                    light,
                    now: part * light.flicker.at(now),
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flicker_follows_from_the_time_alone() {
        let fire = Flicker::FIRE;
        let at = |i: i32| f64::from(i) * 0.013;
        let values: Vec<f32> = (0..4000).map(|i| fire.at(at(i))).collect();
        assert!(values
            .iter()
            .enumerate()
            .all(|(i, v)| *v == fire.at(at(i as i32))));
        let (low, high) = values
            .iter()
            .fold((2.0f32, 0.0f32), |(l, h), v| (l.min(*v), h.max(*v)));
        assert!((0.65..0.75).contains(&low) && (0.9..=1.0).contains(&high));
        // No jumps.
        let step = values.windows(2).map(|w| (w[0] - w[1]).abs());
        assert!(step.fold(0.0, f32::max) < 0.05);
        let other = Flicker { seed: 1, ..fire };
        assert!((0..100).any(|i| (other.at(at(i)) - fire.at(at(i))).abs() > 0.1));
        assert_eq!(Flicker::NONE.at(3.0), 1.0);
        assert_eq!(fire.at(f64::NAN), 1.0);
    }

    #[test]
    fn a_still_light_is_known_while_it_is_off() {
        let mut lights = LightSystem::default();
        let lamp = PointLight {
            intensity: 0.0,
            still: Some(Still {
                group: 1,
                full: 4.0,
            }),
            ..PointLight::lantern(Vec3::ZERO)
        };
        let kept = lights.create(lamp);
        let _other = lights.create(PointLight::lantern(Vec3::X));
        assert_eq!(lights.shining().count(), 1);
        let still: Vec<_> = lights
            .still()
            .map(|(l, part)| (l.intensity, part))
            .collect();
        assert_eq!(still, [(4.0, 0.0)]);
        lights.change(&kept, |light| light.intensity = 2.0);
        assert_eq!(lights.still().next().unwrap().1, 0.5);
    }

    #[test]
    fn a_light_ends_with_its_handle() {
        let mut lights = LightSystem::default();
        let a = lights.create(PointLight::lantern(Vec3::X));
        let b = lights.create(PointLight::lantern(Vec3::Y));
        lights.change(&a, |light| light.position = Vec3::Z);
        lights.update();
        let places: Vec<_> = lights.shining().map(|l| l.light.position).collect();
        assert_eq!(places, [Vec3::Z, Vec3::Y]);
        lights.switch(&b, false);
        assert_eq!((lights.shining().count(), lights.len()), (1, 2));
        drop(a);
        lights.update();
        assert_eq!((lights.shining().count(), lights.len()), (0, 1));
        lights.switch(&b, true);
        assert_eq!(lights.shining().next().unwrap().light.position, Vec3::Y);
    }

    #[test]
    fn a_flash_fades_and_a_drawn_light_lasts_one_frame() {
        let mut lights = LightSystem::default();
        lights.set_time(Some(10.0));
        lights.flash(PointLight::default(), 0.5);
        lights.draw(PointLight::default());
        let shine = |lights: &LightSystem| lights.shining().map(|l| l.now).collect::<Vec<_>>();
        assert_eq!(shine(&lights), [1.0, 1.0]);
        lights.begin_frame(0.0);
        lights.set_time(Some(10.25));
        lights.update();
        assert_eq!(shine(&lights), [0.25]);
        lights.set_time(Some(10.5));
        lights.update();
        assert_eq!(lights.len(), 0);
    }

    #[test]
    fn broken_lights_do_no_harm() {
        let good = PointLight::default();
        for bad in [
            PointLight {
                position: Vec3::NAN,
                ..good
            },
            PointLight {
                intensity: f32::INFINITY,
                ..good
            },
            PointLight {
                radius: 0.0,
                ..good
            },
            PointLight {
                intensity: -1.0,
                ..good
            },
        ] {
            assert_eq!(bad.checked(), None);
        }
        let odd = PointLight {
            size: 0.0,
            shadow_start: f32::NAN,
            cone: Some(Cone {
                direction: Vec3::ZERO,
                inner: 200.0,
                outer: 120.0,
            }),
            ..good
        };
        let odd = odd.checked().unwrap();
        assert!(odd.size > 0.0 && odd.shadow_start > 0.0);
        let cone = odd.cone.unwrap();
        assert!(cone.inner < cone.outer && cone.outer <= 90.0);
        assert_eq!(cone.direction, Vec3::NEG_Y);
    }
}
