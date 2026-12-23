//! What is behind the login and character screens: a slow flight around the
//! map where new characters begin.

use std::rc::Rc;

use engine::egui::{self, Align2, Color32, FontId};
use engine::{Camera, Context, ModelError, Vec3};
use gamedata::GameData;

use super::grass::GrassOptions;
use super::scenery::{Sceneries, Scenery};

/// Radians per second.
const TURN: f64 = 0.03;

pub struct Backdrop {
    /// `None` if the data has no start map (which loading the data prevents).
    scenery: Option<Rc<Scenery>>,
    center: Vec3,
}

impl Backdrop {
    pub fn new(
        ctx: &Context,
        sceneries: &mut Sceneries,
        data: &GameData,
    ) -> Result<Self, ModelError> {
        let map = data.maps.get(&data.game.world.start_map);
        Ok(Self {
            scenery: map.map(|m| sceneries.get(ctx, m)).transpose()?,
            center: map.map_or(Vec3::ZERO, |m| Vec3::new(m.spawn[0], 2.0, m.spawn[1])),
        })
    }

    pub fn show(&self, ctx: &mut Context, grass: GrassOptions) {
        let angle = (0.6 + ctx.elapsed() * TURN).rem_euclid(std::f64::consts::TAU) as f32;
        let offset = Vec3::new(angle.sin() * 26.0, 9.0, angle.cos() * 26.0);
        ctx.set_camera(Camera::look_at(self.center + offset, self.center));
        if let Some(scenery) = &self.scenery {
            let time = ctx.elapsed();
            scenery.draw(ctx, self.center, grass, time);
        }
        let size = ctx.viewport();
        let egui = ctx.egui();
        let painter = egui.layer_painter(egui::LayerId::background());
        let at = egui::pos2(size.x * 0.5, size.y * 0.13);
        for (offset, color) in [(3.0, Color32::from_black_alpha(150)), (0.0, Color32::WHITE)] {
            painter.text(
                at + egui::vec2(offset, offset),
                Align2::CENTER_CENTER,
                "M M O",
                FontId::proportional(58.0),
                color,
            );
        }
    }
}
