//! Where the points of an effect are in the preview. There is no game here, so
//! they are made up: the caster stands at the origin and looks along +Z, the
//! target is a few metres in front, and a blade swings by itself. Everything
//! follows from the effect and its time alone, so that any moment can be shown
//! again.

use engine::{Quat, Vec3};
use vfx::{Effect, Point, Points};

/// Metres from the caster to the target, along +Z.
pub const TARGET_DISTANCE: f32 = 12.0;
/// Metres from the base of the blade to its tip.
pub const BLADE_LENGTH: f32 = 1.0;

/// The shoulder the blade turns around.
const PIVOT: Vec3 = Vec3::new(0.0, 1.3, 0.3);
/// From the pivot to the base of the blade: an arm.
const ARM: f32 = 0.55;
/// Degrees to each side of straight ahead.
const HALF_ARC: f32 = 105.0;
/// Seconds that a sweep takes at least, and takes if the effect has no trail.
const SHORTEST_SWEEP: f64 = 0.1;
const USUAL_SWEEP: f64 = 0.35;

pub fn target() -> Vec3 {
    Vec3::new(0.0, 0.0, TARGET_DISTANCE)
}

/// When the blade of the preview swings: from the caster's left to its right
/// while the trails of the effect are shown, so that all of a trail is seen
/// whenever its author lets it begin. In an effect that loops it swings back
/// afterwards and is where it began when the effect begins again.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Swing {
    /// Seconds after the beginning of the effect at which the sweep begins...
    start: f64,
    /// ...and how long it takes.
    sweep: f64,
    /// The length of an effect that loops: the swing repeats with it.
    period: Option<f64>,
}

impl Swing {
    pub fn of(effect: &Effect) -> Self {
        let ribbons = effect
            .layers
            .iter()
            .filter(|layer| layer.enabled && matches!(layer.kind, vfx::LayerKind::Ribbon(_)));
        let spans = ribbons.map(|layer| (layer.start, layer.start + layer.length));
        let span = spans.reduce(|(from, to), (start, end)| (from.min(start), to.max(end)));
        let (from, to) = span.unwrap_or((0.0, USUAL_SWEEP.min(effect.length)));
        let mut swing = Self {
            start: from,
            sweep: (to - from).max(SHORTEST_SWEEP),
            period: None,
        };
        if effect.looping {
            // Time is left to swing back: half of the round at least.
            swing.sweep = swing.sweep.min(effect.length * 0.5);
            swing.period = Some(effect.length);
        }
        swing
    }

    /// How far the sweep is, from 0 (at the caster's left, +X) to 1 (at its right).
    fn part(&self, time: f64) -> f32 {
        let time = if time.is_finite() { time } else { 0.0 };
        let smooth = |part: f64| {
            let part = part.clamp(0.0, 1.0);
            (part * part * (3.0 - 2.0 * part)) as f32
        };
        match self.period {
            None => smooth((time - self.start) / self.sweep),
            Some(period) => {
                let phase = (time - self.start).rem_euclid(period);
                if phase < self.sweep {
                    smooth(phase / self.sweep)
                } else {
                    1.0 - smooth((phase - self.sweep) / (period - self.sweep))
                }
            }
        }
    }

    /// The base and the tip of the blade at this time: a wide, slightly
    /// slanted arc at the height of the chest.
    pub fn blade(&self, time: f64) -> (Point, Point) {
        let angle = ((self.part(time) * 2.0 - 1.0) * HALF_ARC).to_radians();
        // From high at the left to low at the right.
        let along = Vec3::new(-angle.sin(), -0.22 * angle.sin(), angle.cos()).normalize();
        let turn = Quat::from_rotation_arc(Vec3::Y, along);
        let base = PIVOT + along * ARM;
        (
            Point::new(base, turn),
            Point::new(base + along * BLADE_LENGTH, turn),
        )
    }
}

/// Whether the effect wants a blade.
pub fn has_blade(effect: &Effect) -> bool {
    let named = |name: &str| effect.points.iter().any(|point| point == name);
    named("blade_base") || named("blade_tip")
}

/// Puts every point that the effect names where it is at this time.
pub fn place(effect: &Effect, time: f64, points: &mut Points) {
    points.set("origin", Point::at(Vec3::ZERO));
    let (base, tip) = Swing::of(effect).blade(time);
    for name in &effect.points {
        let point = match name.as_str() {
            "target" => Point::at(target()),
            "blade_base" => base,
            "blade_tip" => tip,
            _ => Point::at(Vec3::ZERO),
        };
        points.set(name, point);
    }
}

pub fn points(effect: &Effect, time: f64) -> Points {
    let mut points = Points::at(Vec3::ZERO);
    place(effect, time, &mut points);
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effect(text: &str) -> Effect {
        let (effect, problems) = Effect::parse(text, None);
        effect.unwrap_or_else(|| panic!("{:?}", problems.errors))
    }

    /// A trail from 0.2 s to 0.4 s, as the game's blow has it.
    const BLOW: &str = r#"{"description": "a test", "length": 0.5,
        "points": ["blade_base", "blade_tip", "target", "hand"], "layers": [
        {"name": "trail", "kind": "ribbon", "from": "blade_base", "to": "blade_tip",
         "start": 0.2, "length": 0.2, "trail": 0.2}]}"#;

    fn swings() -> Vec<Swing> {
        let looping = BLOW.replace(r#""length": 0.5,"#, r#""length": 0.5, "loop": true,"#);
        let plain = r#"{"description": "a test", "length": 2,
            "layers": [{"name": "lamp", "kind": "light"}]}"#;
        vec![
            Swing::of(&effect(BLOW)),
            Swing::of(&effect(&looping)),
            Swing::of(&effect(plain)),
        ]
    }

    #[test]
    fn the_blade_is_a_metre_long_in_front_at_chest_height() {
        for swing in swings() {
            for step in 0..=400 {
                let time = f64::from(step) * 0.01;
                let (base, tip) = swing.blade(time);
                assert!(base.position.is_finite() && tip.position.is_finite());
                let length = base.position.distance(tip.position);
                assert!((length - BLADE_LENGTH).abs() < 1e-4, "{length} at {time}");
                for end in [base.position, tip.position] {
                    assert!((0.8..1.8).contains(&end.y), "{end} at {time}");
                    assert!(end.z > -0.5, "{end} is behind the figure at {time}");
                }
            }
            // The same time, the same place: a seek finds the trail again.
            assert_eq!(swing.blade(0.21), swing.blade(0.21));
            // Broken and negative times do no harm.
            assert!(swing.blade(f64::NAN).1.position.is_finite());
            assert!(swing.blade(-0.3).1.position.is_finite());
        }
    }

    #[test]
    fn it_sweeps_wide_while_the_trail_is_shown() {
        let swing = Swing::of(&effect(BLOW));
        // It waits at the left, sweeps from 0.2 s to 0.4 s and stays at the right.
        let tip = |time: f64| swing.blade(time).1.position;
        assert!(tip(0.0).x > 1.0 && tip(0.0) == tip(0.2));
        assert!(tip(0.4).x < -1.0 && tip(0.4) == tip(0.9));
        // In the middle of the sweep it points straight ahead.
        let (base, middle) = swing.blade(0.3);
        assert!(middle.position.x.abs() < 1e-3);
        assert!(middle.position.z > base.position.z + 0.99);
        // Without a trail it sweeps at once.
        let plain = swings()[2];
        assert!(plain.blade(0.0).1.position.x > 1.0);
        assert!(plain.blade(USUAL_SWEEP).1.position.x < -1.0);
    }

    #[test]
    fn in_an_effect_that_loops_it_repeats_and_never_jumps() {
        let swing = swings()[1];
        for time in [0.0, 0.13, 0.4, 0.77] {
            let (base, tip) = swing.blade(time);
            let (base_later, tip_later) = swing.blade(time + 3.0 * 0.5);
            assert!(base.position.distance(base_later.position) < 1e-4);
            assert!(tip.position.distance(tip_later.position) < 1e-4);
        }
        for swing in swings() {
            let mut before = swing.blade(0.0).1.position;
            for step in 1..=3000 {
                let now = swing.blade(f64::from(step) * 0.001).1.position;
                assert!(before.distance(now) < 0.06, "a jump at step {step}");
                before = now;
            }
        }
    }

    #[test]
    fn every_named_point_is_given() {
        let effect = effect(BLOW);
        assert!(has_blade(&effect));
        let points = points(&effect, 0.3);
        assert_eq!(points.get("target"), Some(Point::at(target())));
        assert_eq!(points.get("hand"), Some(Point::at(Vec3::ZERO)));
        assert_eq!(
            points.get("blade_tip"),
            Some(Swing::of(&effect).blade(0.3).1)
        );
        assert_eq!(points.names().count(), 4);
    }
}
