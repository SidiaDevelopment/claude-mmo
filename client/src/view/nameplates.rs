//! Names and health bars above heads, and damage numbers.

use engine::egui::{self, Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Stroke};
use engine::{Context, Vec3};

use super::actors::Models;
use crate::game::effects::{HitKind, NUMBER_SECONDS};
use crate::game::entities::{Entity, Kind};
use crate::game::World;
use crate::ui::theme;

/// Plates of monsters and loot farther away than this are not drawn.
const MONSTER_RANGE: f32 = 32.0;
const BAR: egui::Vec2 = egui::vec2(64.0, 7.0);

pub fn draw(ctx: &Context, models: &Models, world: &World, own_position: Vec3, now: f64) {
    let egui = ctx.egui();
    let painter = egui.layer_painter(egui::LayerId::background());

    let mut plates: Vec<_> = world
        .entities
        .iter()
        .map(|(id, entity)| (*id, entity, world.drawn(entity, now).0))
        .collect();
    // Far ones first, so that near ones cover them.
    let eye = ctx.camera().position;
    plates.sort_by(|a, b| b.2.distance(eye).total_cmp(&a.2.distance(eye)));

    for (id, entity, feet) in plates {
        let selected = world.target() == Some(id);
        let near = feet.distance(own_position) < MONSTER_RANGE;
        if !(near || selected || entity.is_player()) {
            continue;
        }
        let height = if entity.dead {
            0.5
        } else {
            models.height(&entity.kind)
        };
        if let Some(at) = project(ctx, feet + Vec3::Y * (height + 0.25)) {
            plate(&painter, at, entity, selected);
        }
    }

    let height = if world.dead {
        0.5
    } else {
        models.player_height()
    };
    if let Some(at) = project(ctx, own_position + Vec3::Y * (height + 0.25)) {
        label(&painter, at, &world.name, theme::OWN_NAME, 15.0);
    }

    for number in &world.effects.numbers {
        let age = ((now - number.start) / NUMBER_SECONDS) as f32;
        let above = number.at + Vec3::Y * (1.5 + 1.1 * age);
        let Some(at) = project(ctx, above) else {
            continue;
        };
        let (color, size) = match number.kind {
            HitKind::Dealt => (Color32::from_rgb(255, 240, 130), 24.0),
            HitKind::DealtSkill => (Color32::from_rgb(255, 170, 40), 34.0),
            HitKind::Taken => (Color32::from_rgb(255, 80, 70), 26.0),
            HitKind::Other => (Color32::from_gray(200), 17.0),
        };
        // Columns 0, 1, 2, 3, 4 lie at 0, +1, -1, +2, -2.
        let side = f32::from(number.column.div_ceil(2));
        let side = if number.column % 2 == 0 { -side } else { side };
        let at = at + egui::vec2(side * 34.0, 0.0);
        let fade = ((1.0 - age) * 2.0).clamp(0.0, 1.0);
        let text = number.amount.to_string();
        label(&painter, at, &text, color.gamma_multiply(fade), size);
    }
}

fn project(ctx: &Context, world: Vec3) -> Option<Pos2> {
    let p = ctx.world_to_screen(world).visible()?;
    Some(egui::pos2(p.x, p.y))
}

fn plate(painter: &Painter, at: Pos2, entity: &Entity, selected: bool) {
    let color = match &entity.kind {
        Kind::Player { .. } => theme::PLAYER_NAME,
        Kind::Monster { .. } => theme::MONSTER_NAME,
        Kind::Loot { yours: true, .. } => theme::GOLD,
        Kind::Loot { yours: false, .. } => Color32::from_gray(150),
    };
    let size = if selected { 16.0 } else { 14.0 };
    if matches!(entity.kind, Kind::Loot { .. }) {
        label(painter, at, &entity.name, color, 13.0);
        return;
    }
    let name = if entity.dead {
        format!("{} (dead)", entity.name)
    } else {
        entity.name.clone()
    };
    label(
        painter,
        at - egui::vec2(0.0, BAR.y + 3.0),
        &name,
        color,
        size,
    );
    if !entity.dead {
        let bar = Rect::from_center_size(at - egui::vec2(0.0, BAR.y * 0.5), BAR);
        health_bar(
            painter,
            bar,
            entity.hp,
            entity.max_hp,
            theme::health_color(entity),
        );
        if selected {
            let frame = bar.expand(1.5);
            let stroke = Stroke::new(1.0, Color32::WHITE);
            painter.rect_stroke(frame, 3.0, stroke, egui::StrokeKind::Outside);
        }
    }
}

/// `at` is the bottom centre of the text.
fn label(painter: &Painter, at: Pos2, text: &str, color: Color32, size: f32) {
    let font = FontId::proportional(size);
    let shadow = Color32::from_black_alpha((color.a() as f32 * 0.85) as u8);
    for offset in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
        painter.text(
            at + egui::vec2(offset.0, offset.1),
            Align2::CENTER_BOTTOM,
            text,
            font.clone(),
            shadow,
        );
    }
    painter.text(at, Align2::CENTER_BOTTOM, text, font, color);
}

pub fn health_bar(painter: &Painter, rect: Rect, hp: u32, max_hp: u32, color: Color32) {
    let round = CornerRadius::same(2);
    painter.rect_filled(rect.expand(1.0), round, Color32::from_black_alpha(190));
    let part = (hp as f32 / max_hp.max(1) as f32).clamp(0.0, 1.0);
    let filled = Rect::from_min_size(rect.min, egui::vec2(rect.width() * part, rect.height()));
    painter.rect_filled(filled, round, color);
}
