//! Smoke with a body: a cloud that the camera looks into and through, lit by
//! the sun from one side and glowing from within where it is hot. What it is
//! made of is said here; walking through it for every pixel is the business of
//! `render::plume_pass`.
//!
//! As with the surfaces of `effects`, the game says in every frame what is
//! shown. Nothing here has a clock: a cloud rises, rolls and cools because the
//! game gives other numbers.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

use crate::Color;

/// More than this are not drawn in one frame; the first ones count.
pub(crate) const MOST_PLUMES: usize = 8;

/// The outline of a cloud, before its edge is frayed. All lengths are in the
/// units of the transform that it is drawn with: metres, unless that makes it
/// larger.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlumeForm {
    /// A ball around the origin.
    Ball { radius: f32 },
    /// The cloud of a huge explosion, standing on the origin: a foot of dust
    /// on the ground, a stem, and on top of it a cap that rolls.
    Mushroom {
        /// How high the middle of the cap is.
        cap_height: f32,
        /// From the axis to the outer edge of the cap.
        cap_radius: f32,
        /// Half of how thick the cap is.
        cap_thickness: f32,
        /// Radius of the stem; 0 leaves it out.
        stem: f32,
        /// Radius of the ring of dust on the ground; 0 leaves it out.
        foot: f32,
        /// Half of how thick that ring is; 0 takes a sixth of its radius.
        foot_thickness: f32,
        /// How high a ring of pale smoke hangs around the stem, as the blast
        /// leaves one behind in damp air...
        collar_height: f32,
        /// ...and its radius; 0 leaves it out.
        collar_radius: f32,
    },
}

impl Default for PlumeForm {
    fn default() -> Self {
        Self::Ball { radius: 1.0 }
    }
}

/// A cloud of smoke for one frame; see [`Context::draw_plume`](crate::Context::draw_plume).
///
/// ```
/// use engine::{Color, Plume, PlumeForm};
/// let puff = Plume {
///     form: PlumeForm::Ball { radius: 3.0 },
///     color: Color::linear(0.3, 0.3, 0.32),
///     ..Plume::default()
/// };
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Plume {
    pub form: PlumeForm,
    /// What the smoke looks like in white light, from 0 to 1.
    pub color: Color,
    /// How thick it is: how much of the light is taken away along one unit of
    /// length, roughly. 0.3 is thin haze over a few metres, 2 is solid.
    pub density: f32,
    /// A factor on the density, from 0 to 1: to fade the whole in and out.
    pub alpha: f32,
    /// How far the lumps eat into the outline, in units of length. 0 is a
    /// smooth body.
    pub rough: f32,
    /// How large the largest lumps are, in units of length.
    pub lumps: f32,
    /// The light of what burns inside, linear and brighter than 1. It is seen
    /// where the smoke around it is thin.
    pub fire: Color,
    /// How much of the inside burns, from 0 (cold smoke) to 1 (fire up to just
    /// below the surface).
    pub heat: f32,
    /// How far the cap has rolled around itself, in turns: it rises in the
    /// middle and comes down on the outside. Add to it to let it roll. A ball
    /// turns around its own middle instead.
    pub roll: f32,
    /// How far the smoke of stem and foot has risen, in units of length. Add
    /// to it to let it rise.
    pub rise: f32,
    /// How much of it has fizzled out, from 0 to 1: holes open between the
    /// lumps and grow until only wisps are left, and at 1 nothing. Unlike
    /// `alpha`, what is still there stays as thick as it was.
    pub fizzle: f32,
}

impl Default for Plume {
    /// A grey ball of smoke.
    fn default() -> Self {
        Self {
            form: PlumeForm::default(),
            color: Color::linear(0.35, 0.35, 0.36),
            density: 1.0,
            alpha: 1.0,
            rough: 0.35,
            lumps: 1.0,
            fire: Color::linear(8.0, 2.5, 0.5),
            heat: 0.0,
            roll: 0.0,
            rise: 0.0,
            fizzle: 0.0,
        }
    }
}

/// A [`Plume`] for the graphics device; as `Plume` in `plumes.wgsl`.
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct PlumeData {
    /// From the world into the space of the form.
    pub to_local: [[f32; 4]; 4],
    pub to_world: [[f32; 4]; 4],
    /// The lowest corner of the box that it is in; 0 for a ball, 1 for a mushroom.
    pub low: [f32; 4],
    /// The highest corner; 1 / size of the lumps.
    pub high: [f32; 4],
    /// Height, radius and thickness of the cap (a ball: its radius first); stem.
    pub cap: [f32; 4],
    /// Foot, rough, roll as an angle, rise.
    pub moves: [f32; 4],
    /// The density is in the alpha.
    pub color: [f32; 4],
    /// The heat is in the alpha.
    pub fire: [f32; 4],
    /// Height and radius of the ring around the stem, how much has fizzled
    /// out, half the thickness of the foot.
    pub collar: [f32; 4],
}

/// What the game wants drawn in this frame.
#[derive(Default)]
pub(crate) struct PlumeList {
    items: Vec<(Mat4, Plume)>,
    /// Lanterns, fires and spells light them too. Stays over `clear`.
    pub lamps: bool,
}

impl PlumeList {
    pub fn clear(&mut self) {
        self.items.clear();
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn add(&mut self, transform: Mat4, plume: &Plume) {
        let seen = plume.alpha > 0.0 && plume.density > 0.0 && plume.fizzle < 1.0;
        let usable = transform.is_finite() && transform.determinant().abs() > 1e-9;
        if seen && usable && bounds(plume).is_some() && self.items.len() < MOST_PLUMES {
            self.items.push((transform, plume.clone()));
        }
    }

    /// Everything for the graphics device, in the order it was asked for.
    pub fn build(&self, out: &mut Vec<PlumeData>) {
        out.clear();
        for (transform, plume) in &self.items {
            let Some((low, high)) = bounds(plume) else {
                continue;
            };
            let (kind, cap, foot, collar) = match plume.form {
                PlumeForm::Ball { radius } => (0.0, [radius, 0.0, 0.0, 0.0], 0.0, [0.0; 3]),
                PlumeForm::Mushroom {
                    cap_height,
                    cap_radius,
                    cap_thickness,
                    stem,
                    foot,
                    foot_thickness,
                    collar_height,
                    collar_radius,
                } => (
                    1.0,
                    [cap_height, cap_radius, cap_thickness, stem.max(0.0)],
                    foot.max(0.0),
                    [
                        collar_height,
                        collar_radius.max(0.0),
                        foot_round(foot, foot_thickness),
                    ],
                ),
            };
            let [r, g, b, _] = plume.color.to_array();
            let [fr, fg, fb, _] = plume.fire.to_array();
            out.push(PlumeData {
                to_local: transform.inverse().to_cols_array_2d(),
                to_world: transform.to_cols_array_2d(),
                low: [low.x, low.y, low.z, kind],
                high: [high.x, high.y, high.z, 1.0 / plume.lumps.max(1e-3)],
                cap,
                moves: [
                    foot,
                    plume.rough.max(0.0),
                    plume.roll * std::f32::consts::TAU,
                    plume.rise,
                ],
                color: [
                    r.clamp(0.0, 1.0),
                    g.clamp(0.0, 1.0),
                    b.clamp(0.0, 1.0),
                    plume.density * plume.alpha.clamp(0.0, 1.0),
                ],
                fire: [
                    fr.max(0.0),
                    fg.max(0.0),
                    fb.max(0.0),
                    plume.heat.clamp(0.0, 1.0),
                ],
                collar: [
                    collar[0],
                    collar[1],
                    plume.fizzle.clamp(0.0, 1.0),
                    collar[2],
                ],
            });
        }
    }
}

/// Half of how thick the ring of dust on the ground is.
fn foot_round(foot: f32, thickness: f32) -> f32 {
    if thickness > 0.0 {
        thickness.min(foot.max(0.0) * 0.5)
    } else {
        foot.max(0.0) / 6.0
    }
}

/// The box around a form, or `None` if there is nothing of it.
fn bounds(plume: &Plume) -> Option<(Vec3, Vec3)> {
    let all = |numbers: &[f32]| numbers.iter().all(|n| n.is_finite());
    if !all(&[
        plume.rough,
        plume.lumps,
        plume.density,
        plume.roll,
        plume.rise,
        plume.fizzle,
    ]) {
        return None;
    }
    match plume.form {
        PlumeForm::Ball { radius } => (radius.is_finite() && radius > 0.0)
            .then(|| (Vec3::splat(-radius), Vec3::splat(radius))),
        PlumeForm::Mushroom {
            cap_height,
            cap_radius,
            cap_thickness,
            stem,
            foot,
            foot_thickness,
            collar_height,
            collar_radius,
        } => {
            let parts = [
                cap_height,
                cap_radius,
                cap_thickness,
                stem,
                foot,
                foot_thickness,
            ];
            if !all(&parts) || !all(&[collar_height, collar_radius]) {
                return None;
            }
            // The cap bulges upwards in the middle; see `plumes.wgsl`.
            // The ring is a little thicker than it is wide; see `plumes.wgsl`.
            let wide = cap_radius
                .max(stem * 2.0)
                .max(foot)
                .max(collar_radius * 1.25);
            let high = (cap_height + cap_thickness * 1.5)
                .max(foot_round(foot, foot_thickness) * 1.6)
                .max(collar_height + collar_radius * 0.25);
            (wide > 0.0 && high > 0.0)
                .then(|| (Vec3::new(-wide, 0.0, -wide), Vec3::new(wide, high, wide)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mushroom() -> Plume {
        Plume {
            form: PlumeForm::Mushroom {
                cap_height: 30.0,
                cap_radius: 14.0,
                cap_thickness: 5.0,
                stem: 4.0,
                foot: 20.0,
                foot_thickness: 0.0,
                collar_height: 12.0,
                collar_radius: 10.0,
            },
            ..Plume::default()
        }
    }

    #[test]
    fn the_box_holds_the_whole_form() {
        let (low, high) = bounds(&mushroom()).unwrap();
        assert_eq!(low, Vec3::new(-20.0, 0.0, -20.0));
        assert_eq!(high, Vec3::new(20.0, 37.5, 20.0));
        let (low, high) = bounds(&Plume::default()).unwrap();
        assert_eq!((low, high), (Vec3::splat(-1.0), Vec3::splat(1.0)));
    }

    #[test]
    fn what_is_not_seen_is_not_drawn() {
        let mut list = PlumeList::default();
        list.add(
            Mat4::IDENTITY,
            &Plume {
                alpha: 0.0,
                ..mushroom()
            },
        );
        list.add(Mat4::ZERO, &mushroom());
        list.add(
            Mat4::IDENTITY,
            &Plume {
                form: PlumeForm::Ball { radius: 0.0 },
                ..Plume::default()
            },
        );
        list.add(
            Mat4::IDENTITY,
            &Plume {
                rise: f32::NAN,
                ..mushroom()
            },
        );
        assert!(list.is_empty());
        for _ in 0..MOST_PLUMES + 3 {
            list.add(Mat4::IDENTITY, &mushroom());
        }
        let mut data = Vec::new();
        list.build(&mut data);
        assert_eq!(data.len(), MOST_PLUMES);
    }

    #[test]
    fn the_numbers_arrive_where_the_shader_reads_them() {
        let mut list = PlumeList::default();
        let place = Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0));
        list.add(
            place,
            &Plume {
                density: 2.0,
                alpha: 0.5,
                heat: 0.25,
                roll: 0.5,
                rise: 7.0,
                lumps: 4.0,
                fizzle: 0.5,
                ..mushroom()
            },
        );
        let mut data = Vec::new();
        list.build(&mut data);
        let plume = data[0];
        assert_eq!(plume.to_local[3], [-1.0, -2.0, -3.0, 1.0]);
        assert_eq!(plume.low[3], 1.0);
        assert_eq!(plume.high[3], 0.25);
        assert_eq!(plume.cap, [30.0, 14.0, 5.0, 4.0]);
        assert_eq!(plume.moves[0], 20.0);
        assert!((plume.moves[2] - std::f32::consts::PI).abs() < 1e-6);
        assert_eq!(plume.moves[3], 7.0);
        assert_eq!(plume.color[3], 1.0);
        assert_eq!(plume.fire[3], 0.25);
        assert_eq!(plume.collar, [12.0, 10.0, 0.5, 20.0 / 6.0]);
        assert_eq!(size_of::<PlumeData>(), 240);
    }
}
