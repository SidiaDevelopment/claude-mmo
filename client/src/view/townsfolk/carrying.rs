//! What somebody has in both arms: when it is there, where it is, and how they stand
//! with it.

use engine::{Animator, Mat4, PlayMode, Vec3};

use super::looks::{Hold, CARRY};

/// Seconds in which a load appears or goes: as long as the arms go up or down.
const APPEARING: f32 = 0.35;
/// The clip `carry` walks. Standing is half of each of two moments of it that are half
/// a cycle apart, so that both legs do the same: here both feet are flat on the ground.
const FEET_LEVEL: f32 = 0.35;
/// The last step before standing goes a little faster than the clip.
const LAST_STEP: f32 = 1.4;
/// Seconds from there to standing.
const COMING_TO_REST: f32 = 0.3;

/// A load as it comes and goes.
#[derive(Debug, Default)]
pub struct Load {
    /// Its file, below the assets.
    pub model: Option<String>,
    /// How much of its size there is, from 0 to 1.
    pub part: f32,
}

impl Load {
    /// There at once.
    pub fn of(model: Option<String>) -> Self {
        let part = f32::from(u8::from(model.is_some()));
        Self { model, part }
    }

    /// One thing goes before another one comes.
    pub fn change(&mut self, wanted: Option<&str>, dt: f32) {
        let step = dt / APPEARING;
        if self.model.as_deref() == wanted {
            self.part = (self.part + step).min(1.0);
            return;
        }
        self.part -= step;
        if self.model.is_none() || self.part <= 0.0 {
            self.model = wanted.map(str::to_owned);
            self.part = 0.0;
        }
    }
}

/// Where a load is, relative to the model of who carries it: between the hands and
/// level across them, but upright from front to back. It would wobble if it turned
/// with the fists.
pub fn between_hands(animator: &Animator, hold: Hold, part: f32) -> Option<Mat4> {
    let place = |joint| Some(animator.joint(joint)?.w_axis.truncate());
    let (left, right) = (place("hand_l")?, place("hand_r")?);
    let across = (left - right).try_normalize()?;
    let forward = across.cross(Vec3::Y).try_normalize()?;
    let up = forward.cross(across);
    let middle = (left + right) / 2.0 + up * hold.up + forward * hold.forward;
    let axes = Mat4::from_cols(
        across.extend(0.0),
        up.extend(0.0),
        forward.extend(0.0),
        middle.extend(1.0),
    );
    Some(axes * Mat4::from_scale(Vec3::splat(hold.size * part)))
}

/// How somebody who walked with a load comes to stand with it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Standing {
    /// Ends the step.
    Step,
    /// So many seconds of [`COMING_TO_REST`] are over.
    Resting(f32),
}

impl Standing {
    pub fn is_over(self) -> bool {
        self == Self::Resting(COMING_TO_REST)
    }

    /// Instead of `Animator::update`, while the clip `carry` plays.
    pub fn update(&mut self, animator: &mut Animator, dt: f32) {
        let cycle = animator.rig().clip_duration(CARRY).unwrap_or(0.0);
        match self {
            Self::Step => {
                let end = (FEET_LEVEL + 0.5) * cycle;
                let left = (end - animator.time()).rem_euclid(cycle.max(1e-3));
                animator.set_speed(LAST_STEP);
                if left > dt * LAST_STEP {
                    animator.update(dt);
                    return;
                }
                animator.update(left / LAST_STEP);
                animator.set_speed(0.0);
                // It stops halfway into this one, see below.
                animator.play(CARRY, PlayMode::Once, 2.0 * COMING_TO_REST);
                animator.set_speed(FEET_LEVEL * cycle / COMING_TO_REST);
                *self = Self::Resting(0.0);
            }
            Self::Resting(age) => {
                let step = dt.min(COMING_TO_REST - *age);
                if step > 0.0 {
                    animator.update(step);
                    *age = (*age + dt).min(COMING_TO_REST);
                }
            }
        }
    }

    /// At once, for somebody who stood there before they were seen.
    pub fn at_rest(animator: &mut Animator) -> Self {
        let mut standing = Self::Step;
        // More than a cycle and the rest: it ends also if the clip is empty.
        for _ in 0..100 {
            if standing.is_over() {
                break;
            }
            standing.update(animator, 0.05);
        }
        standing
    }
}
