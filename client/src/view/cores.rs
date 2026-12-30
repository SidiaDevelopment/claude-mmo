//! The debug view of the cores (F6): the borders between the areas on the ground, which core runs
//! the own character, and which one owns everybody else.
//!
//! The borders follow from the map ([`AreaGrid`]); the rest is told by the server while the view
//! is on (`ServerMsg::CoreInfo` and `ServerMsg::Owners`).

use std::collections::HashMap;

use engine::egui::{self, Align2, Color32, FontId, Painter, Pos2, Stroke};
use engine::{Context, Vec3};
use gamedata::areas::{AreaGrid, KEEP, KEEP_FIGHTING};
use protocol::EntityId;

use crate::game::World;

/// One per area, so different that neighbours cannot be mistaken for each other.
const COLORS: [Color32; 9] = [
    Color32::from_rgb(255, 92, 92),
    Color32::from_rgb(92, 220, 110),
    Color32::from_rgb(96, 156, 255),
    Color32::from_rgb(255, 208, 64),
    Color32::from_rgb(216, 112, 255),
    Color32::from_rgb(64, 226, 226),
    Color32::from_rgb(255, 150, 60),
    Color32::from_rgb(238, 238, 238),
    Color32::from_rgb(255, 130, 196),
];
/// Nobody has said who owns it.
const UNKNOWN: Color32 = Color32::from_gray(120);

/// Metres around the player within which borders are drawn.
const REACH: f32 = 160.0;
/// Length of one piece of a line; it follows the ground.
const PIECE: f32 = 4.0;
/// Every border is two lines, each in the colour of its side and this far from the border.
const ASIDE: f32 = 0.3;
/// Along a border there is a number on both sides every so many metres.
const NUMBERS: f32 = 32.0;
/// Above the ground, so that grass does not hide the lines from a low camera.
const ABOVE: f32 = 0.25;
/// Height of the dots above the feet.
const DOT: f32 = 2.7;
/// Seconds for which the panel shines after a handover.
const FLASH: f64 = 1.5;

fn color(area: u8) -> Color32 {
    COLORS[usize::from(area) % COLORS.len()]
}

#[derive(Default)]
pub struct CoreView {
    on: bool,
    /// The core of the own character: its area and name.
    core: Option<(u8, String)>,
    /// When the character came to this core from another one.
    changed: Option<f64>,
    handovers: u32,
    owners: HashMap<EntityId, u8>,
}

impl CoreView {
    /// Returns whether the view is on now.
    pub fn toggle(&mut self) -> bool {
        *self = Self {
            on: !self.on,
            ..Self::default()
        };
        self.on
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Another map, with other entities.
    pub fn entered_world(&mut self) {
        self.owners.clear();
        self.core = None;
        self.changed = None;
    }

    pub fn on_core(&mut self, area: u8, core: String, now: f64) {
        let before = self.core.replace((area, core));
        if before.is_some() && before != self.core {
            self.changed = Some(now);
            self.handovers += 1;
        }
    }

    pub fn on_owners(&mut self, owners: Vec<(EntityId, u8)>) {
        self.owners.extend(owners);
    }

    pub fn draw(&mut self, ctx: &Context, world: &World, now: f64) {
        if !self.on {
            return;
        }
        self.owners
            .retain(|id, _| *id == world.you || world.entities.contains_key(id));
        let painter = ctx.egui().layer_painter(egui::LayerId::background());
        let grid = AreaGrid::of(&world.map);
        if let Some(grid) = &grid {
            let ground = |x, z| Vec3::new(x, world.collision.height_at(x, z) + ABOVE, z);
            for piece in border_pieces(grid, world.own_drawn) {
                let [from, to] = piece.line.map(|[x, z]| project(ctx, ground(x, z)));
                let color = color(piece.area);
                if let (Some(from), Some(to)) = (from, to) {
                    painter.line_segment([from, to], Stroke::new(3.0, color));
                }
                if let Some([x, z]) = piece.number {
                    if let Some(at) = project(ctx, ground(x, z)) {
                        text(&painter, at, &format!("a{}", piece.area), 26.0, color);
                    }
                }
            }
        }
        for (id, entity) in &world.entities {
            let at = world.drawn(entity, now).0 + Vec3::Y * DOT;
            self.draw_owner(ctx, &painter, *id, at);
        }
        self.draw_owner(ctx, &painter, world.you, world.own_drawn + Vec3::Y * DOT);
        self.draw_panel(ctx, grid.as_ref(), world.own_drawn, now);
    }

    fn is_copy(&self, owner: u8) -> bool {
        self.core.as_ref().is_some_and(|(area, _)| *area != owner)
    }

    fn draw_owner(&self, ctx: &Context, painter: &Painter, id: EntityId, at: Vec3) {
        let Some(at) = project(ctx, at) else {
            return;
        };
        let Some(owner) = self.owners.get(&id).copied() else {
            painter.circle_stroke(at, 5.0, Stroke::new(1.5, UNKNOWN));
            return;
        };
        painter.circle(at, 6.0, color(owner), Stroke::new(1.5, Color32::BLACK));
        if self.is_copy(owner) {
            painter.circle_stroke(at, 11.0, Stroke::new(2.0, color(owner)));
            let beside = at + egui::vec2(34.0, 0.0);
            text(painter, beside, "copy", 14.0, color(owner));
        }
    }

    fn draw_panel(&self, ctx: &Context, grid: Option<&AreaGrid>, own: Vec3, now: f64) {
        let shine = self.changed.map_or(0.0, |since| {
            (1.0 - (now - since) / FLASH).clamp(0.0, 1.0) as f32
        });
        if shine > 0.0 {
            ctx.egui().request_repaint();
        }
        let color = self.core.as_ref().map_or(UNKNOWN, |(area, _)| color(*area));
        let copies = self.owners.values().filter(|o| self.is_copy(**o)).count();
        let black = Color32::from_rgb(16, 18, 22);
        let frame = egui::Frame::new()
            .fill(black.lerp_to_gamma(color, shine * 0.8))
            .stroke(Stroke::new(2.0 + 4.0 * shine, color))
            .corner_radius(6.0)
            .inner_margin(12.0);
        egui::Area::new(egui::Id::unique("cores"))
            .anchor(Align2::CENTER_TOP, [0.0, 96.0])
            .interactable(false)
            .show(&ctx.egui(), |ui| {
                frame.show(ui, |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    let title = match &self.core {
                        Some((area, _)) if grid.is_some() => format!("you are on core a{area}"),
                        Some((_, name)) => format!("you are on {name}"),
                        None => "no core has answered yet".into(),
                    };
                    let title = egui::RichText::new(title).size(22.0).strong();
                    ui.colored_label(if shine > 0.5 { black } else { color }, title);
                    let place = match grid {
                        Some(grid) => format!(
                            "standing in area {}, {:.0} m from the border",
                            grid.index_at(own.x, own.z),
                            grid.depth_inside(own.x, own.z),
                        ),
                        None => "this map is not cut into areas".into(),
                    };
                    let core = self.core.as_ref().map(|(area, _)| *area);
                    let kept = grid
                        .zip(core)
                        .and_then(|(grid, core)| overlap(grid, core, own));
                    if let Some(kept) = kept {
                        ui.colored_label(color, egui::RichText::new(kept).size(17.0));
                    }
                    let line = format!(
                        "{place}\n{} known, {copies} copies, {} handovers",
                        self.owners.len(),
                        self.handovers
                    );
                    ui.colored_label(Color32::WHITE, egui::RichText::new(line).size(15.0));
                });
            });
    }
}

/// What is to be said about somebody near a border, who is on this core.
fn overlap(grid: &AreaGrid, core: u8, own: Vec3) -> Option<String> {
    let (area, depth) = (grid.index_at(own.x, own.z), grid.depth_inside(own.x, own.z));
    if area == core {
        return (depth <= KEEP).then(|| "in the overlap zone, on the own side".into());
    }
    let deep = grid.distance_to(core, own.x, own.z);
    let why = if deep <= KEEP {
        "in the overlap zone"
    } else if deep <= KEEP_FIGHTING {
        "in a fight, or just handed over"
    } else {
        "about to be handed over"
    };
    Some(format!(
        "kept by a{core}, {deep:.0} m inside a{area}: {why}"
    ))
}

/// A piece of the line on one side of a border.
#[derive(Debug, PartialEq)]
struct Piece {
    /// The area on this side.
    area: u8,
    line: [[f32; 2]; 2],
    /// Where the number of the area is written, if it is here.
    number: Option<[f32; 2]>,
}

/// The borders between areas near a place. The edge of the map is none.
fn border_pieces(grid: &AreaGrid, around: Vec3) -> Vec<Piece> {
    let around = [around.x, around.z];
    let mut pieces = Vec::new();
    // `across`: the axis that the border cuts, 0 for x.
    for (across, count) in [(0, grid.columns), (1, grid.rows)] {
        let along = 1 - across;
        let size = (grid.max[across] - grid.min[across]) / f32::from(count);
        for border in (1..count).map(|n| grid.min[across] + size * f32::from(n)) {
            if (border - around[across]).abs() > REACH {
                continue;
            }
            // Whole steps from the edge of the map: the lines stand still when one walks.
            let step = |at: f32| ((at - grid.min[along]) / PIECE).floor();
            let first = step(around[along] - REACH).max(0.0) as u32;
            let last = step((around[along] + REACH).min(grid.max[along] - 0.01));
            for n in first..=last.max(0.0) as u32 {
                let from = grid.min[along] + n as f32 * PIECE;
                let to = (from + PIECE).min(grid.max[along]);
                let has_number = (n as f32 * PIECE) % NUMBERS == NUMBERS / 2.0;
                for side in [-1.0, 1.0] {
                    let place = |aside: f32, at: f32| {
                        let mut place = [0.0; 2];
                        (place[across], place[along]) = (border + side * aside, at);
                        place
                    };
                    let [x, z] = place(ASIDE, (from + to) * 0.5);
                    pieces.push(Piece {
                        area: grid.index_at(x, z),
                        line: [place(ASIDE, from), place(ASIDE, to)],
                        number: has_number.then(|| place(3.0, from)),
                    });
                }
            }
        }
    }
    pieces
}

fn project(ctx: &Context, world: Vec3) -> Option<Pos2> {
    let p = ctx.world_to_screen(world).visible()?;
    Some(egui::pos2(p.x, p.y))
}

fn text(painter: &Painter, at: Pos2, text: &str, size: f32, color: Color32) {
    let font = FontId::proportional(size);
    let shadow = at + egui::vec2(1.5, 1.5);
    painter.text(
        shadow,
        Align2::CENTER_CENTER,
        text,
        font.clone(),
        Color32::BLACK,
    );
    painter.text(at, Align2::CENTER_CENTER, text, font, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> AreaGrid {
        AreaGrid {
            columns: 3,
            rows: 3,
            min: [0.0, 0.0],
            max: [1536.0, 1536.0],
        }
    }

    #[test]
    fn each_side_of_a_border_has_the_colour_of_its_area() {
        let near_corner = border_pieces(&grid(), Vec3::new(500.0, 0.0, 1000.0));
        let mut areas: Vec<u8> = near_corner.iter().map(|p| p.area).collect();
        areas.sort_unstable();
        areas.dedup();
        assert_eq!(areas, [3, 4, 6, 7]);
        for piece in &near_corner {
            for [x, z] in piece.line {
                assert!(
                    (x - 512.0).abs() < 0.5 || (z - 1024.0).abs() < 0.5,
                    "{piece:?}"
                );
            }
            if let Some([x, z]) = piece.number {
                assert_eq!(grid().index_at(x, z), piece.area);
            }
        }
        assert!(near_corner.iter().any(|p| p.number.is_some()));
    }

    #[test]
    fn far_from_all_borders_there_is_nothing_to_draw() {
        assert!(border_pieces(&grid(), Vec3::new(256.0, 0.0, 256.0)).is_empty());
        // At the corner of the map, and outside of it.
        assert!(border_pieces(&grid(), Vec3::new(0.0, 0.0, 1536.0)).is_empty());
        assert!(border_pieces(&grid(), Vec3::new(-900.0, 0.0, 9000.0)).is_empty());
    }

    #[test]
    fn it_says_who_keeps_the_player() {
        let at = |x| overlap(&grid(), 0, Vec3::new(x, 0.0, 200.0));
        assert_eq!(at(400.0), None);
        assert!(at(500.0).unwrap().contains("own side"));
        assert!(at(524.0)
            .unwrap()
            .starts_with("kept by a0, 12 m inside a1: in the overlap zone"));
        assert!(at(552.0).unwrap().contains("in a fight"));
    }

    #[test]
    fn a_change_of_the_core_is_noticed_once() {
        let mut view = CoreView::default();
        assert!(view.toggle());
        view.on_core(6, "core-a6".into(), 1.0);
        assert_eq!(view.changed, None, "the first answer is no handover");
        view.on_core(6, "core-a6".into(), 2.0);
        assert_eq!(view.changed, None);
        view.on_core(7, "core-a7".into(), 3.0);
        assert_eq!((view.changed, view.handovers), (Some(3.0), 1));
        view.on_owners(vec![(EntityId(1), 7), (EntityId(2), 6)]);
        assert!(!view.is_copy(7) && view.is_copy(6));
        assert!(!view.toggle() && view.toggle());
        assert!(view.owners.is_empty() && view.core.is_none());
    }
}
