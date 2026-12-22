//! Names and health bars above heads, and damage numbers. Plates that would
//! cover each other are moved apart; numbers keep clear of the plates.

use std::collections::HashMap;

use engine::egui::{self, Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Stroke};
use engine::{Context, Ray, Vec3};
use gamedata::Obstacle;
use protocol::EntityId;

use super::actors::{portal_covers_player, Models};
use super::raycast;
use crate::game::effects::{FloatingText, HitKind, NUMBER_SECONDS};
use crate::game::entities::{Entity, Kind};
use crate::game::World;
use crate::ui::theme;

/// Plates of monsters and loot farther away than this are not drawn.
const MONSTER_RANGE: f32 = 32.0;
const BAR: egui::Vec2 = egui::vec2(64.0, 7.0);
/// Space between two plates.
const GAP: f32 = 3.0;
/// A plate that would have to move up farther than this is left out: it would
/// no longer be clear whose it is.
const MAX_LIFT: f32 = 100.0;
/// Opacity of the target's plate while the target is behind an obstacle.
const HIDDEN_TARGET: f32 = 0.3;
/// Metres that a plate at its own place counts as nearer, so that two plates
/// do not keep swapping.
const KEEP_PLACE: f32 = 1.0;
/// How far a number rises, in pixels.
const RISE: f32 = 46.0;

/// Remembers where plates and numbers were, so that they move smoothly.
#[derive(Default)]
pub struct Nameplates {
    plates: HashMap<EntityId, Shown>,
    /// Where each damage number was moved to be readable.
    numbers: HashMap<u64, egui::Vec2>,
}

#[derive(Clone, Copy)]
struct Shown {
    lift: f32,
    opacity: f32,
}

struct Plate<'a> {
    id: EntityId,
    entity: &'a Entity,
    selected: bool,
    /// Bottom centre, before moving it out of the way.
    at: Pos2,
    rect: Rect,
    opacity: f32,
    /// For the order in which plates get their places.
    distance: f32,
}

impl Nameplates {
    pub fn draw(&mut self, ctx: &Context, models: &Models, world: &World, own_position: Vec3) {
        let now = ctx.elapsed();
        let painter = ctx.egui().layer_painter(egui::LayerId::background());
        let mut plates = self.wanted(ctx, &painter, models, world, own_position, now);
        plates.sort_by(|a, b| {
            b.selected
                .cmp(&a.selected)
                .then(a.distance.total_cmp(&b.distance))
        });
        let wanted: Vec<Rect> = plates.iter().map(|p| p.rect).collect();
        let blend = 1.0 - (-25.0 * ctx.frame_dt()).exp();

        let mut drawn = Vec::new();
        let mut shown = HashMap::new();
        for (plate, lift) in plates.iter().zip(lifts(&wanted)) {
            let before = self.plates.get(&plate.id);
            let opacity = if lift.is_some() { plate.opacity } else { 0.0 };
            let state = match (before, lift) {
                (Some(before), lift) => Shown {
                    lift: before.lift + (lift.unwrap_or(before.lift) - before.lift) * blend,
                    opacity: before.opacity + (opacity - before.opacity) * blend,
                },
                (None, lift) => Shown {
                    lift: lift.unwrap_or(0.0),
                    opacity,
                },
            };
            shown.insert(plate.id, state);
            if state.opacity > 0.02 {
                let up = egui::vec2(0.0, -state.lift);
                let mut painter = painter.clone();
                painter.set_opacity(state.opacity);
                draw_plate(&painter, plate.at + up, plate.entity, plate.selected);
                drawn.push(plate.rect.translate(up));
            }
        }
        self.plates = shown;
        self.draw_numbers(ctx, &painter, world, &drawn, now);
    }

    /// The plates in view, each where it would be without the others. There
    /// is none for the player: name and health are in the corner.
    fn wanted<'a>(
        &self,
        ctx: &Context,
        painter: &Painter,
        models: &Models,
        world: &'a World,
        own_position: Vec3,
        now: f64,
    ) -> Vec<Plate<'a>> {
        let eye = ctx.camera().position;
        let plate = |(id, entity): (&EntityId, &'a Entity)| {
            let selected = world.target() == Some(*id);
            let feet = world.drawn(entity, now).0;
            let near = feet.distance(own_position) < MONSTER_RANGE;
            let known_from_afar = entity.is_player() || entity.is_portal() || entity.is_shop();
            if !(near || selected || known_from_afar) {
                return None;
            }
            if entity.is_portal() && portal_covers_player(ctx, models, world, feet) {
                return None;
            }
            let height = if entity.dead {
                0.5
            } else {
                models.height(&entity.kind)
            };
            let at = project(ctx, feet + Vec3::Y * (height + 0.25))?;
            let hidden = is_hidden(eye, feet, height, &world.map.obstacle);
            let at_its_place = self.plates.get(id).is_some_and(|s| s.lift < 1.0);
            Some(Plate {
                id: *id,
                entity,
                selected,
                at,
                rect: plate_rect(painter, at, entity, selected),
                opacity: match (hidden, selected) {
                    (false, _) => 1.0,
                    (true, true) => HIDDEN_TARGET,
                    (true, false) => 0.0,
                },
                distance: feet.distance(eye) - if at_its_place { KEEP_PLACE } else { 0.0 },
            })
        };
        // A plate that has faded out behind an obstacle takes no space.
        let faded =
            |p: &Plate| p.opacity == 0.0 && self.plates.get(&p.id).is_none_or(|s| s.opacity < 0.05);
        let plates = world.entities.iter().filter_map(plate);
        plates.filter(|p| !faded(p)).collect()
    }

    fn draw_numbers(
        &mut self,
        ctx: &Context,
        painter: &Painter,
        world: &World,
        plates: &[Rect],
        now: f64,
    ) {
        let eye = ctx.camera().position;
        let mut taken = plates.to_vec();
        // Not on the player's own body either.
        let head = project(ctx, world.own_drawn + Vec3::Y * 1.9);
        if let (Some(feet), Some(head)) = (project(ctx, world.own_drawn), head) {
            let middle = Rect::from_two_pos(feet, head);
            taken.push(middle.expand2(egui::vec2(middle.height() * 0.25, 0.0)));
        }
        let mut offsets = HashMap::new();
        for number in &world.effects.numbers {
            if is_hidden(eye, number.at, 1.0, &world.map.obstacle) {
                continue;
            }
            let Some(start) = project(ctx, number.at + Vec3::Y * 1.2) else {
                continue;
            };
            let age = ((now - number.start) / NUMBER_SECONDS) as f32;
            let (color, size) = number_style(number);
            let text = number.text.clone();
            let font = FontId::proportional(size);
            let extent = painter.layout_no_wrap(text.clone(), font, color).size();
            let at = start - egui::vec2(0.0, RISE * age);
            // Everything it still passes on its way up.
            let end = start - egui::vec2(0.0, RISE);
            let way = Rect::from_min_max(
                egui::pos2(at.x - extent.x * 0.5 - GAP, end.y - extent.y),
                egui::pos2(at.x + extent.x * 0.5 + GAP, at.y),
            );
            let moved = free_place(way, &taken, self.numbers.get(&number.id).copied());
            offsets.insert(number.id, moved);
            taken.push(way.translate(moved));
            let fade = ((1.0 - age) * 2.0).clamp(0.0, 1.0);
            label(painter, at + moved, &text, color.gamma_multiply(fade), size);
        }
        self.numbers = offsets;
    }
}

fn number_style(number: &FloatingText) -> (Color32, f32) {
    match number.kind {
        HitKind::Dealt => (Color32::from_rgb(255, 240, 130), 24.0),
        HitKind::DealtSkill => (Color32::from_rgb(255, 170, 40), 34.0),
        HitKind::Taken => (Color32::from_rgb(255, 80, 70), 26.0),
        HitKind::Healed => (Color32::from_rgb(130, 255, 130), 26.0),
        HitKind::Reward => (Color32::from_rgb(214, 170, 255), 19.0),
        HitKind::Other => (Color32::from_gray(200), 17.0),
    }
}

/// How far each plate must move up to be clear of those before it in the
/// list, or `None` if that is too far.
fn lifts(wanted: &[Rect]) -> Vec<Option<f32>> {
    let mut placed: Vec<Rect> = Vec::new();
    let mut place = |rect: &Rect| {
        let mut lift = 0.0;
        // Each round moves it above one more plate.
        while lift <= MAX_LIFT {
            let here = rect.translate(egui::vec2(0.0, -lift));
            let Some(other) = placed.iter().find(|p| overlap(p, &here)) else {
                placed.push(here);
                return Some(lift);
            };
            lift = rect.max.y - other.min.y + GAP;
        }
        None
    };
    wanted.iter().map(&mut place).collect()
}

/// How far to move something to be clear of `taken`: where it was before if
/// that is still free, else the nearest free place, sideways or above.
fn free_place(rect: Rect, taken: &[Rect], before: Option<egui::Vec2>) -> egui::Vec2 {
    let free = |by: &egui::Vec2| {
        let here = rect.translate(*by);
        !taken.iter().any(|t| overlap(t, &here))
    };
    if let Some(before) = before.filter(free) {
        return before;
    }
    let rows = (0..=8).map(|n| n as f32 * -20.0);
    let places = rows.flat_map(|y| {
        (0..=24).flat_map(move |n| [n as f32 * 8.0, n as f32 * -8.0].map(|x| egui::vec2(x, y)))
    });
    places
        .filter(free)
        .min_by(|a, b| a.length().total_cmp(&b.length()))
        .or(before)
        .unwrap_or_default()
}

fn overlap(a: &Rect, b: &Rect) -> bool {
    a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y && b.min.y < a.max.y
}

/// Neither the upper nor the lower half of a body can be seen from `eye`.
fn is_hidden(eye: Vec3, feet: Vec3, height: f32, obstacles: &[Obstacle]) -> bool {
    [0.9, 0.35].iter().all(|part| {
        let to = feet + Vec3::Y * height * *part - eye;
        let ray = Ray {
            origin: eye,
            direction: to.normalize_or_zero(),
        };
        raycast::first_obstacle(&ray, obstacles).is_some_and(|d| d < to.length())
    })
}

fn project(ctx: &Context, world: Vec3) -> Option<Pos2> {
    let p = ctx.world_to_screen(world).visible()?;
    Some(egui::pos2(p.x, p.y))
}

pub fn name_color(kind: &Kind) -> Color32 {
    match kind {
        Kind::Player { .. } => theme::PLAYER_NAME,
        Kind::Monster { elite: true, .. } => theme::PROBLEM,
        Kind::Monster { .. } => theme::MONSTER_NAME,
        Kind::Npc { .. } => theme::NPC_NAME,
        Kind::Portal { .. } => theme::PORTAL_NAME,
        Kind::Loot { yours: true, .. } => theme::GOLD,
        Kind::Loot { yours: false, .. } => Color32::from_gray(150),
    }
}

fn plate_text(entity: &Entity, selected: bool) -> (String, Color32, f32) {
    let size = match (&entity.kind, selected) {
        (Kind::Loot { .. }, _) => 13.0,
        (Kind::Portal { .. }, _) | (_, true) => 16.0,
        (_, false) => 14.0,
    };
    let name = match &entity.kind {
        _ if entity.dead => format!("{} (dead)", entity.name),
        Kind::Player { level, .. } => format!("{}  {level}", entity.name),
        Kind::Monster { elite: true, .. } => format!("{} (elite)", entity.name),
        _ => entity.name.clone(),
    };
    (name, name_color(&entity.kind), size)
}

fn has_bar(entity: &Entity) -> bool {
    !entity.dead && entity.max_hp > 0
}

/// What a plate covers if its bottom centre is at `at`.
fn plate_rect(painter: &Painter, at: Pos2, entity: &Entity, selected: bool) -> Rect {
    let (name, color, size) = plate_text(entity, selected);
    let text = painter
        .layout_no_wrap(name, FontId::proportional(size), color)
        .size();
    let (width, bar) = if has_bar(entity) {
        (text.x.max(BAR.x + 4.0), BAR.y + 3.0)
    } else {
        (text.x, 0.0)
    };
    Rect::from_min_max(
        egui::pos2(at.x - width * 0.5, at.y - text.y - bar),
        egui::pos2(at.x + width * 0.5, at.y + 2.0),
    )
}

fn draw_plate(painter: &Painter, at: Pos2, entity: &Entity, selected: bool) {
    let (name, color, size) = plate_text(entity, selected);
    if !has_bar(entity) {
        label(painter, at, &name, color, size);
        return;
    }
    let above = at - egui::vec2(0.0, BAR.y + 3.0);
    label(painter, above, &name, color, size);
    let bar = Rect::from_center_size(at - egui::vec2(0.0, BAR.y * 0.5), BAR);
    let fill = theme::health_color(entity);
    let part = entity.hp as f32 / entity.max_hp.max(1) as f32;
    self::bar(painter, bar, part, fill);
    if selected {
        let stroke = Stroke::new(1.0, Color32::WHITE);
        painter.rect_stroke(bar.expand(1.5), 3.0, stroke, egui::StrokeKind::Outside);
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

/// `part` is how much of it is filled, 0..1.
pub fn bar(painter: &Painter, rect: Rect, part: f32, color: Color32) {
    let round = CornerRadius::same(2);
    painter.rect_filled(rect.expand(1.0), round, Color32::from_black_alpha(190));
    let part = part.clamp(0.0, 1.0);
    let filled = Rect::from_min_size(rect.min, egui::vec2(rect.width() * part, rect.height()));
    painter.rect_filled(filled, round, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32) -> Rect {
        Rect::from_center_size(egui::pos2(x, y), egui::vec2(80.0, 26.0))
    }

    #[test]
    fn plates_move_apart_and_the_first_stays() {
        let wanted = [
            rect(0.0, 0.0),
            rect(10.0, 5.0),
            rect(-20.0, -4.0),
            rect(300.0, 0.0),
        ];
        let lifts = lifts(&wanted);
        assert_eq!((lifts[0], lifts[3]), (Some(0.0), Some(0.0)));
        let placed: Vec<Rect> = wanted
            .iter()
            .zip(&lifts)
            .map(|(r, lift)| r.translate(egui::vec2(0.0, -lift.unwrap())))
            .collect();
        for (i, a) in placed.iter().enumerate() {
            assert!(placed[..i].iter().all(|b| !overlap(a, b)), "{placed:?}");
        }
    }

    #[test]
    fn a_crowd_does_not_become_a_tower() {
        let lifts = lifts(&[rect(0.0, 0.0); 30]);
        let shown = lifts.iter().flatten().count();
        assert!((3..=5).contains(&shown), "{shown}");
    }

    #[test]
    fn numbers_keep_clear_and_keep_their_place() {
        let number = Rect::from_center_size(egui::pos2(0.0, 0.0), egui::vec2(20.0, 60.0));
        let plates = [rect(0.0, 0.0)];
        let moved = free_place(number, &plates, None);
        assert!((43.0..60.0).contains(&moved.length()), "{moved:?}");
        let before = egui::vec2(-80.0, 0.0);
        assert_eq!(free_place(number, &plates, Some(before)), before);
        assert_eq!(free_place(number, &[], None), egui::Vec2::ZERO);
        // A whole row of names: above it, not on it.
        let row: Vec<Rect> = (-5..=5).map(|n| rect(n as f32 * 80.0, 0.0)).collect();
        let moved = free_place(number, &row, None);
        assert!(!row.iter().any(|r| overlap(r, &number.translate(moved))));
    }

    #[test]
    fn behind_an_obstacle_is_hidden_but_looking_over_it_is_not() {
        let wall = [Obstacle::Box {
            center: [0.0, 5.0],
            half_extents: [3.0, 1.0],
            height: 2.0,
        }];
        let eye = Vec3::new(0.0, 1.5, 0.0);
        let behind = Vec3::new(0.0, 0.0, 10.0);
        assert!(is_hidden(eye, behind, 1.8, &wall));
        assert!(!is_hidden(eye, Vec3::new(0.0, 0.0, 3.0), 1.8, &wall));
        assert!(!is_hidden(eye.with_y(20.0), behind, 1.8, &wall));
        assert!(!is_hidden(eye, Vec3::new(8.0, 0.0, 10.0), 1.8, &wall));
    }
}
