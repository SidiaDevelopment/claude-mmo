//! Names and health bars above heads, and damage numbers. Plates that would
//! cover each other are moved apart; numbers keep clear of the plates.

use std::collections::HashMap;

use engine::egui::{self, Align2, Color32, FontId, Painter, Pos2, Rect, Stroke};
use engine::{Context, Ray, Vec2, Vec3};
use gamedata::Obstacle;
use protocol::{EntityId, Mark};
use scenery::dressing::distance_to;
use scenery::scene_options::ViewDistance;

use super::actors::{portal_covers_player, Actors, Models};
use super::raycast;
use super::townsfolk;
use crate::game::effects::{FloatingText, HitKind, NUMBER_SECONDS};
use crate::game::entities::{Entity, Kind};
use crate::game::World;
use crate::ui::theme;

/// Parts of the distance up to which monsters and loot have plates: from the
/// first on plates get smaller, from the second on they fade, and those of
/// unhurt monsters have no bar.
const SMALLER_FROM: f32 = 0.4;
const FADING_FROM: f32 = 0.7;
/// Townsfolk are many and nobody has business with them: their names end this much
/// nearer than others, and only from up to so many metres one reads what they are.
const TOWNSFOLK_NEARER: f32 = 1.7;
const ROLE_WITHIN: f32 = 12.0;
/// Paler than the name of a merchant.
const TOWNSFOLK_NAME: Color32 = Color32::from_rgb(214, 226, 200);
const ROLE: Color32 = Color32::from_rgb(178, 188, 168);
/// Size of the smallest plate.
const SMALLEST: f32 = 0.65;
const BAR: egui::Vec2 = egui::vec2(104.0, 10.0);
/// Space between two plates.
const GAP: f32 = 5.0;
/// A plate that would have to move up farther than this is left out: it would
/// no longer be clear whose it is.
const MAX_LIFT: f32 = 150.0;
/// Names of townsfolk move no farther than about one line: in a crowd only the nearest
/// have one, close above their heads.
const TOWNSFOLK_LIFT: f32 = 26.0;
/// An obstacle whose middle is this close to an open thing is that thing.
const SAME: f32 = 0.2;
/// Whoever is this far inside the box of an obstacle, in metres, is not hidden by it: it
/// is there for a terrace with tables, on which nobody can walk.
const WITHIN: f32 = 0.05;
/// Opacity of the target's plate while the target is behind an obstacle.
const HIDDEN_TARGET: f32 = 0.3;
/// Metres that a plate at its own place counts as nearer, so that two plates
/// do not keep swapping.
const KEEP_PLACE: f32 = 1.0;
/// Seconds between two looks at whether somebody is hidden: every look compares two rays
/// with all obstacles of the map.
const LOOK_EVERY: f64 = 0.1;
/// How large a mark above a name is, and the space between the two.
const MARK: f32 = 25.0;
const MARK_GAP: f32 = 7.0;
/// Names of useful objects end this near, in metres, and are so high above them.
const OBJECT_WITHIN: f32 = 30.0;
const OBJECT_HEIGHT: f32 = 1.1;
/// How far a number rises, in pixels.
const RISE: f32 = 70.0;

/// Remembers where plates and numbers were, so that they move smoothly.
#[derive(Default)]
pub struct Nameplates {
    plates: HashMap<EntityId, Shown>,
    sights: HashMap<EntityId, Sight>,
    /// Where each damage number was moved to be readable.
    numbers: HashMap<u64, egui::Vec2>,
}

/// Whether somebody was hidden when that was last looked at.
#[derive(Clone, Copy)]
struct Sight {
    hidden: bool,
    /// When to look again.
    again: f64,
}

impl Sight {
    /// `look`: whether they are hidden now.
    fn next(before: Option<Self>, id: EntityId, now: f64, look: impl FnOnce() -> bool) -> Self {
        match before {
            // Not if the clock was set back.
            Some(before) if (now..=now + LOOK_EVERY).contains(&before.again) => before,
            // Whoever came at the same time is not looked at together ever after.
            None => Self {
                hidden: look(),
                again: now + LOOK_EVERY * (id.0 % 7 + 1) as f64 / 7.0,
            },
            Some(_) => Self {
                hidden: look(),
                again: now + LOOK_EVERY,
            },
        }
    }
}

#[derive(Clone, Copy)]
struct Shown {
    lift: f32,
    opacity: f32,
}

struct Plate<'a> {
    id: EntityId,
    entity: &'a Entity,
    /// A second line.
    role: Option<&'a str>,
    /// What they have for the player, drawn above the name.
    mark: Mark,
    style: Style,
    /// Bottom centre, before moving it out of the way.
    at: Pos2,
    rect: Rect,
    opacity: f32,
    /// For the order in which plates get their places.
    distance: f32,
}

/// How much of a plate is shown.
#[derive(Clone, Copy)]
struct Style {
    selected: bool,
    /// 1 is the full size.
    size: f32,
    /// If there is a health to show.
    bar: bool,
}

impl Style {
    /// With the opacity. `fades`: whether the plate ends at that distance.
    fn at(distance: f32, view: ViewDistance, selected: bool, fades: bool) -> (Self, f32) {
        let part = distance / view.plates();
        let full = Self {
            selected,
            size: 1.0,
            bar: true,
        };
        if selected || view == ViewDistance::Near {
            let gone = fades && !selected && part >= 1.0;
            return (full, f32::from(u8::from(!gone)));
        }
        let along = |from: f32| ((part - from) / (1.0 - from)).clamp(0.0, 1.0);
        let style = Self {
            size: 1.0 - (1.0 - SMALLEST) * along(SMALLER_FROM),
            bar: !fades || part < FADING_FROM,
            ..full
        };
        let opacity = if fades { 1.0 - along(FADING_FROM) } else { 1.0 };
        (style, opacity)
    }
}

impl Nameplates {
    pub fn draw(
        &mut self,
        ctx: &Context,
        (models, actors): (&Models, &Actors),
        (world, open): (&World, &[Vec2]),
        own_position: Vec3,
        view: ViewDistance,
    ) {
        let now = ctx.elapsed();
        let painter = ctx.egui().layer_painter(egui::LayerId::background());
        let mut plates = self.wanted(
            ctx,
            &painter,
            (models, actors),
            (world, open),
            (own_position, view),
            now,
        );
        plates.sort_by(|a, b| {
            (b.style.selected)
                .cmp(&a.style.selected)
                // Whom one has business with comes first.
                .then(is_passer_by(a).cmp(&is_passer_by(b)))
                .then(a.distance.total_cmp(&b.distance))
        });
        let lift = |p: &Plate| match is_passer_by(p) && !p.style.selected {
            true => TOWNSFOLK_LIFT,
            false => MAX_LIFT,
        };
        let wanted: Vec<_> = plates.iter().map(|p| (p.rect, lift(p))).collect();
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
                draw_plate(&painter, plate.at + up, plate);
                drawn.push(plate.rect.translate(up));
            }
        }
        self.plates = shown;
        name_objects(ctx, &painter, world, own_position);
        self.draw_numbers(ctx, &painter, (world, open), &drawn, now);
    }

    /// The plates in view, each where it would be without the others. There
    /// is none for the player: name and health are in the corner.
    fn wanted<'a>(
        &mut self,
        ctx: &Context,
        painter: &Painter,
        (models, actors): (&Models, &Actors),
        (world, open): (&'a World, &[Vec2]),
        (own_position, view): (Vec3, ViewDistance),
        now: f64,
    ) -> Vec<Plate<'a>> {
        let eye = ctx.camera().position;
        let before = std::mem::take(&mut self.sights);
        let mut sights = HashMap::with_capacity(before.len());
        let plate = |(id, entity): (&EntityId, &'a Entity)| {
            let selected = world.target() == Some(*id);
            let villager = actors.villager(*id);
            let (feet, lower) = villager.unwrap_or_else(|| (world.drawn(entity, now).0, 0.0));
            let mark = world.mark(*id);
            let known_from_afar = entity.is_player() || entity.is_portal() || entity.is_shop();
            let away = feet.distance(own_position);
            let role = townsfolk::role(world, entity);
            // Whoever has something is seen from as far as the others.
            let is_marked = mark != Mark::Nothing;
            let counted = away
                * role
                    .filter(|_| !is_marked)
                    .map_or(1.0, |_| TOWNSFOLK_NEARER);
            let role = role.filter(|_| away < ROLE_WITHIN);
            let (mut style, clear) = Style::at(counted, view, selected, !known_from_afar);
            style.bar |= entity.hp < entity.max_hp;
            if clear <= 0.0 {
                return None;
            }
            if entity.is_portal() && portal_covers_player(ctx, models, world, feet) {
                return None;
            }
            let height = if entity.dead {
                0.5
            } else {
                models.height(&entity.kind) - lower
            };
            let at = project(ctx, feet + Vec3::Y * (height + 0.25))?;
            let stands = Vec2::new(feet.x, feet.z);
            let look = || {
                is_hidden(eye, feet, height, |ray, reach| {
                    raycast::first_opaque(ray, world, reach, |obstacle| {
                        is_open(obstacle, open) || distance_to(obstacle, stands) < -WITHIN
                    })
                })
            };
            let sight = Sight::next(before.get(id).copied(), *id, now, look);
            sights.insert(*id, sight);
            let hidden = sight.hidden;
            let at_its_place = self.plates.get(id).is_some_and(|s| s.lift < 1.0);
            Some(Plate {
                id: *id,
                entity,
                role,
                mark,
                style,
                at,
                rect: plate_rect(painter, at, (entity, mark), role, style),
                opacity: match (hidden, selected) {
                    (false, _) => clear,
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
        let plates = plates.filter(|p| !faded(p)).collect();
        self.sights = sights;
        plates
    }

    fn draw_numbers(
        &mut self,
        ctx: &Context,
        painter: &Painter,
        (world, open): (&World, &[Vec2]),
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
            if is_hidden(eye, number.at, 1.0, |ray, reach| {
                raycast::first_opaque(ray, world, reach, |o| is_open(o, open))
            }) {
                continue;
            }
            let Some(start) = project(ctx, number.at + Vec3::Y * 1.2) else {
                continue;
            };
            let age = ((now - number.start) / NUMBER_SECONDS) as f32;
            let (color, size) = number_style(number);
            let text = number.text.clone();
            // Numbers are set like titles.
            let font = theme::display(painter.ctx(), size);
            let extent = painter
                .layout_no_wrap(text.clone(), font.clone(), color)
                .size();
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
            label(painter, at + moved, &text, color.gamma_multiply(fade), font);
        }
        self.numbers = offsets;
    }
}

/// What can be used now has a name while the player is near.
fn name_objects(ctx: &Context, painter: &Painter, world: &World, own_position: Vec3) {
    for object in world.useful_objects() {
        let place = world.place_of(object);
        let away = place.distance(own_position);
        let clear = ((OBJECT_WITHIN - away) * 0.3).clamp(0.0, 1.0);
        let Some(at) = project(ctx, place + Vec3::Y * OBJECT_HEIGHT).filter(|_| clear > 0.0) else {
            continue;
        };
        let mut painter = painter.clone();
        painter.set_opacity(clear);
        let font = FontId::proportional(19.0);
        let line = painter.layout_no_wrap(object.name.clone(), font.clone(), STEP);
        label(&painter, at, &object.name, STEP, font);
        let up = line.size().y + MARK_GAP + MARK * 0.5;
        draw_mark(&painter, at - egui::vec2(0.0, up), MARK, Mark::Step);
    }
}

/// Somebody of the town with nothing for the player.
fn is_passer_by(plate: &Plate) -> bool {
    matches!(plate.entity.kind, Kind::Townsperson { .. }) && plate.mark == Mark::Nothing
}

/// Whether one sees through what the obstacle is there for. `open`: where such things
/// stand.
fn is_open(obstacle: &Obstacle, open: &[Vec2]) -> bool {
    let (Obstacle::Box { center, .. } | Obstacle::Cylinder { center, .. }) = obstacle;
    let middle = Vec2::from(*center);
    open.iter().any(|at| at.distance(middle) < SAME)
}

fn number_style(number: &FloatingText) -> (Color32, f32) {
    match number.kind {
        HitKind::Dealt => (Color32::from_rgb(255, 240, 130), 34.0),
        HitKind::DealtSkill => (Color32::from_rgb(255, 170, 40), 48.0),
        HitKind::Taken => (Color32::from_rgb(255, 80, 70), 36.0),
        HitKind::Healed => (Color32::from_rgb(130, 255, 130), 36.0),
        HitKind::Reward => (Color32::from_rgb(214, 170, 255), 26.0),
        HitKind::Other => (Color32::from_gray(200), 23.0),
    }
}

/// How far each plate must move up to be clear of those before it in the
/// list, or `None` if that is farther than it may.
fn lifts(wanted: &[(Rect, f32)]) -> Vec<Option<f32>> {
    let mut placed: Vec<Rect> = Vec::new();
    let mut place = |(rect, most): &(Rect, f32)| {
        let mut lift = 0.0;
        // Each round moves it above one more plate.
        while lift <= *most {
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
/// `opaque`: the distance to the first thing on a ray, up to a distance.
fn is_hidden(
    eye: Vec3,
    feet: Vec3,
    height: f32,
    opaque: impl Fn(&Ray, f32) -> Option<f32>,
) -> bool {
    [0.9, 0.35].iter().all(|part| {
        let to = feet + Vec3::Y * height * *part - eye;
        let ray = Ray {
            origin: eye,
            direction: to.normalize_or_zero(),
        };
        opaque(&ray, to.length()).is_some_and(|d| d < to.length())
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
        Kind::Townsperson { .. } => TOWNSFOLK_NAME,
        Kind::Portal { .. } => theme::PORTAL_NAME,
        Kind::Loot { yours: true, .. } => theme::GOLD,
        Kind::Loot { yours: false, .. } => Color32::from_gray(150),
    }
}

fn plate_text(entity: &Entity, style: Style) -> (String, Color32, f32) {
    let size = match (&entity.kind, style.selected) {
        (Kind::Loot { .. } | Kind::Townsperson { .. }, _) => 17.0,
        (Kind::Portal { .. }, _) | (_, true) => 22.0,
        (_, false) => 19.0,
    };
    let name = match &entity.kind {
        _ if entity.dead => format!("{} (dead)", entity.name),
        Kind::Player { level, .. } => format!("{}  {level}", entity.name),
        Kind::Monster { elite: true, .. } => format!("{} (elite)", entity.name),
        _ => entity.name.clone(),
    };
    (name, name_color(&entity.kind), size * style.size)
}

fn has_bar(entity: &Entity, style: Style) -> bool {
    style.bar && !entity.dead && entity.max_hp > 0
}

/// What a townsperson is, below the name.
fn role_font(style: Style) -> FontId {
    FontId::proportional(14.0 * style.size)
}

/// What a plate covers if its bottom centre is at `at`.
fn plate_rect(
    painter: &Painter,
    at: Pos2,
    (entity, mark): (&Entity, Mark),
    role: Option<&str>,
    style: Style,
) -> Rect {
    let (name, color, size) = plate_text(entity, style);
    let text = painter
        .layout_no_wrap(name, FontId::proportional(size), color)
        .size();
    let above = match mark {
        Mark::Nothing => 0.0,
        _ => MARK * style.size + MARK_GAP,
    };
    let size = BAR * style.size;
    let (width, bar) = if has_bar(entity, style) {
        (text.x.max(size.x + 4.0), size.y + 5.0)
    } else {
        let role = role.map_or(egui::Vec2::ZERO, |role| {
            let line = painter.layout_no_wrap(role.to_owned(), role_font(style), ROLE);
            line.size()
        });
        (text.x.max(role.x), role.y)
    };
    Rect::from_min_max(
        egui::pos2(at.x - width * 0.5, at.y - text.y - bar - above),
        egui::pos2(at.x + width * 0.5, at.y + 2.0),
    )
}

fn draw_plate(painter: &Painter, at: Pos2, plate: &Plate) {
    let (entity, style) = (plate.entity, plate.style);
    let (name, color, size) = plate_text(entity, style);
    let font = FontId::proportional(size);
    if plate.mark != Mark::Nothing {
        let size = MARK * style.size;
        let top = at.y - plate.rect.height() + 2.0;
        draw_mark(
            painter,
            egui::pos2(at.x, top + size * 0.5),
            size,
            plate.mark,
        );
    }
    if !has_bar(entity, style) {
        let height = plate.role.map_or(0.0, |role| {
            label(painter, at, role, ROLE, role_font(style));
            let line = painter.layout_no_wrap(role.to_owned(), role_font(style), ROLE);
            line.size().y
        });
        label(painter, at - egui::vec2(0.0, height), &name, color, font);
        return;
    }
    let size = BAR * style.size;
    let above = at - egui::vec2(0.0, size.y + 5.0);
    label(painter, above, &name, color, font);
    let bar = Rect::from_center_size(at - egui::vec2(0.0, size.y * 0.5), size);
    let fill = theme::health_color(entity);
    let part = entity.hp as f32 / entity.max_hp.max(1) as f32;
    self::bar(painter, bar, part, fill);
    if style.selected {
        let stroke = Stroke::new(1.0, Color32::WHITE);
        painter.rect_stroke(bar.expand(2.5), 3.0, stroke, egui::StrokeKind::Outside);
    }
}

/// What somebody has for the player: each has a shape and a colour of its own.
pub fn draw_mark(painter: &Painter, middle: Pos2, size: f32, mark: Mark) {
    match mark {
        Mark::Nothing => {}
        Mark::Talk => bubble(painter, middle, size * 0.85),
        Mark::Step => arrow(painter, middle, size),
        Mark::New => {
            diamond(painter, middle, size, theme::GOLD);
            exclamation(painter, middle, size);
        }
        Mark::HandIn => {
            painter.circle_filled(middle, size * 0.5 + 2.0, INK);
            painter.circle_filled(middle, size * 0.5, theme::GAIN);
            let at = |x: f32, y: f32| middle + egui::vec2(x, y) * size;
            let tick = vec![at(-0.24, 0.02), at(-0.06, 0.2), at(0.25, -0.18)];
            painter.add(egui::Shape::line(tick, Stroke::new(size * 0.14, INK)));
        }
    }
}

/// Around marks and in them.
const INK: Color32 = Color32::from_rgb(24, 20, 14);
/// The next step of a quest.
pub const STEP: Color32 = Color32::from_rgb(122, 200, 255);
/// Somebody who has only something to say.
const WORDS: Color32 = Color32::from_rgb(232, 226, 210);

fn polygon(painter: &Painter, points: Vec<Pos2>, fill: Color32) {
    let edge = Stroke::new(4.0, INK);
    painter.add(egui::Shape::closed_line(points.clone(), edge));
    painter.add(egui::Shape::convex_polygon(points, fill, Stroke::NONE));
}

fn diamond(painter: &Painter, middle: Pos2, size: f32, fill: Color32) {
    let half = size * 0.56;
    let corners = [(0.0, -half), (half, 0.0), (0.0, half), (-half, 0.0)];
    let corners = corners.map(|(x, y)| middle + egui::vec2(x, y));
    polygon(painter, corners.to_vec(), fill);
}

fn exclamation(painter: &Painter, middle: Pos2, size: f32) {
    let line = Rect::from_center_size(
        middle - egui::vec2(0.0, size * 0.09),
        egui::vec2(size * 0.13, size * 0.36),
    );
    painter.rect_filled(line, size * 0.05, INK);
    painter.circle_filled(middle + egui::vec2(0.0, size * 0.24), size * 0.08, INK);
}

/// Points down at whoever, or whatever, is next.
fn arrow(painter: &Painter, middle: Pos2, size: f32) {
    let at = |(x, y): (f32, f32)| middle + egui::vec2(x, y) * size;
    let stem = [(-0.17, -0.5), (0.17, -0.5), (0.17, 0.0), (-0.17, 0.0)].map(at);
    let head = [(-0.44, -0.04), (0.44, -0.04), (0.0, 0.5)].map(at);
    polygon(painter, stem.to_vec(), STEP);
    polygon(painter, head.to_vec(), STEP);
    // The edge of the head does not cross the stem.
    let joint = [(-0.17, -0.2), (0.17, -0.2), (0.17, 0.05), (-0.17, 0.05)].map(at);
    let inside = egui::Shape::convex_polygon(joint.to_vec(), STEP, Stroke::NONE);
    painter.add(inside);
}

/// A speech bubble with three dots, `size` wide.
fn bubble(painter: &Painter, middle: Pos2, size: f32) {
    let body = Rect::from_center_size(
        middle - egui::vec2(0.0, size * 0.08),
        egui::vec2(size, size * 0.7),
    );
    let tail = |by: f32| {
        let (left, bottom) = (body.left(), body.bottom());
        vec![
            egui::pos2(left + size * 0.2 - by, bottom - 1.0),
            egui::pos2(left + size * 0.52 + by, bottom - 1.0),
            egui::pos2(left + size * 0.22, bottom + size * 0.26 + by),
        ]
    };
    let dark = INK;
    painter.rect_filled(body.expand(1.5), size * 0.28, dark);
    painter.add(egui::Shape::convex_polygon(tail(1.5), dark, Stroke::NONE));
    painter.rect_filled(body, size * 0.24, WORDS);
    painter.add(egui::Shape::convex_polygon(tail(0.0), WORDS, Stroke::NONE));
    for x in [-0.25, 0.0, 0.25] {
        let dot = body.center() + egui::vec2(size * x, 0.0);
        painter.circle_filled(dot, size * 0.075, dark);
    }
}

/// `at` is the bottom centre of the text.
fn label(painter: &Painter, at: Pos2, text: &str, color: Color32, font: FontId) {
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
    theme::bar(painter, rect, part, color);
}

#[cfg(test)]
mod tests {
    use gamedata::Obstacle;

    use super::*;

    fn rect(x: f32, y: f32) -> Rect {
        Rect::from_center_size(egui::pos2(x, y), egui::vec2(80.0, 26.0))
    }

    #[test]
    fn far_monsters_have_small_plates_and_then_none() {
        let normal = ViewDistance::Normal;
        let (near, clear) = Style::at(10.0, normal, false, true);
        assert_eq!((near.size, near.bar, clear), (1.0, true, 1.0));
        let (far, faint) = Style::at(45.0, normal, false, true);
        assert!(far.size < 0.8 && !far.bar && faint < 0.5);
        assert_eq!(Style::at(60.0, normal, false, true).1, 0.0);
        // The target and players keep theirs.
        let (target, clear) = Style::at(75.0, normal, true, true);
        assert_eq!((target.size, clear), (1.0, 1.0));
        let (player, clear) = Style::at(75.0, normal, false, false);
        assert!((player.size - SMALLEST).abs() < 1e-6 && player.bar && clear == 1.0);
    }

    #[test]
    fn plates_move_apart_and_the_first_stays() {
        let wanted = [
            rect(0.0, 0.0),
            rect(10.0, 5.0),
            rect(-20.0, -4.0),
            rect(300.0, 0.0),
        ];
        let lifts = lifts(&wanted.map(|r| (r, MAX_LIFT)));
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
        let shown = |most| {
            let lifts = lifts(&[(rect(0.0, 0.0), most); 30]);
            lifts.iter().flatten().count()
        };
        assert!((3..=5).contains(&shown(MAX_LIFT)), "{}", shown(MAX_LIFT));
        assert_eq!(
            shown(TOWNSFOLK_LIFT),
            1,
            "only the nearest of the townsfolk"
        );
    }

    #[test]
    fn one_sees_through_a_stall_but_not_through_a_house() {
        let boxed = |x: f32| Obstacle::Box {
            center: [x, 5.0],
            half_extents: [1.5, 0.8],
            height: 2.55,
            rotation: 0.0,
        };
        let stalls = [Vec2::new(4.02, 5.02)];
        assert!(is_open(&boxed(4.0), &stalls));
        assert!(!is_open(&boxed(7.0), &stalls));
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
    fn whether_somebody_is_hidden_is_not_looked_at_in_every_frame() {
        let mut looks = 0;
        let mut sight = None;
        for frame in 0..100 {
            let now = 5.0 + f64::from(frame) * 0.01;
            sight = Some(Sight::next(sight, EntityId(3), now, || {
                looks += 1;
                frame >= 50
            }));
            let hidden = sight.unwrap().hidden;
            assert!(if frame < 50 {
                !hidden
            } else {
                hidden || frame < 61
            });
        }
        assert!((9..=12).contains(&looks), "{looks}");
        let back = Sight::next(sight, EntityId(3), 1.0, || false);
        assert!(!back.hidden, "the clock was set back");
    }

    #[test]
    fn behind_an_obstacle_is_hidden_but_looking_over_it_is_not() {
        let wall = [Obstacle::Box {
            center: [0.0, 5.0],
            half_extents: [3.0, 1.0],
            height: 2.0,
            rotation: 0.0,
        }];
        let wall = |ray: &Ray, _| raycast::first_obstacle(ray, &wall);
        let eye = Vec3::new(0.0, 1.5, 0.0);
        let behind = Vec3::new(0.0, 0.0, 10.0);
        assert!(is_hidden(eye, behind, 1.8, wall));
        assert!(!is_hidden(eye, Vec3::new(0.0, 0.0, 3.0), 1.8, wall));
        assert!(!is_hidden(eye.with_y(20.0), behind, 1.8, wall));
        assert!(!is_hidden(eye, Vec3::new(8.0, 0.0, 10.0), 1.8, wall));
    }
}
