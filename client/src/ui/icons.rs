//! Simple pictures of items, drawn from what they are.

use engine::egui::{self, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke};
use gamedata::{GameData, ItemDef, ItemKind};

use super::theme;
use crate::game::inventory::stack_label;

struct Pen<'a> {
    painter: &'a Painter,
    rect: Rect,
    opacity: f32,
}

impl Pen<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.rect.min + egui::vec2(x * self.rect.width(), y * self.rect.height())
    }

    fn tone(&self, rgb: u32) -> Color32 {
        let [_, r, g, b] = rgb.to_be_bytes();
        Color32::from_rgb(r, g, b).gamma_multiply(self.opacity)
    }

    fn line(&self, from: (f32, f32), to: (f32, f32), width: f32, rgb: u32) {
        // Widths are for a slot of 46 points.
        let width = width * self.rect.width() / 46.0;
        let ends = [self.at(from.0, from.1), self.at(to.0, to.1)];
        self.painter
            .line_segment(ends, Stroke::new(width, self.tone(rgb)));
    }

    /// A filled outline that may have dents; `middle` must see every corner.
    fn shape(&self, middle: (f32, f32), corners: &[(f32, f32)], rgb: u32) {
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(self.at(middle.0, middle.1), self.tone(rgb));
        for (x, y) in corners {
            mesh.colored_vertex(self.at(*x, *y), self.tone(rgb));
        }
        let n = corners.len() as u32;
        for i in 0..n {
            mesh.add_triangle(0, i + 1, (i + 1) % n + 1);
        }
        self.painter.add(Shape::mesh(mesh));
    }

    fn dot(&self, x: f32, y: f32, radius: f32, rgb: u32) {
        let radius = radius * self.rect.width();
        self.painter
            .circle_filled(self.at(x, y), radius, self.tone(rgb));
    }
}

/// The item with the number of units in the corner.
pub fn item(
    painter: &Painter,
    rect: Rect,
    data: &GameData,
    template: protocol::ItemId,
    quantity: u16,
    opacity: f32,
) {
    let pen = Pen {
        painter,
        rect,
        opacity,
    };
    match data.items.get(template) {
        Some(def) => draw(&pen, def),
        None => pen.dot(0.5, 0.5, 0.2, 0x807a70),
    }
    if let Some(label) = stack_label(quantity) {
        let at = rect.max - egui::vec2(5.0, 2.0);
        for (offset, color) in [(1.0, Color32::BLACK), (0.0, Color32::WHITE)] {
            painter.text(
                at + egui::vec2(offset, offset),
                Align2::RIGHT_BOTTOM,
                &label,
                // Sizes are for a slot of 62 points.
                FontId::proportional((rect.width() * 0.27).clamp(12.0, 17.0)),
                color.gamma_multiply(opacity),
            );
        }
    }
}

fn draw(pen: &Pen, def: &ItemDef) {
    match def.kind {
        ItemKind::Weapon => {
            let blade = match def.attack {
                0..=5 => 0xb5835a,
                6..=10 => 0xcdd4de,
                11..=15 => 0xffd28a,
                _ => 0xc9f2ff,
            };
            pen.line((0.36, 0.64), (0.82, 0.18), 5.0, blade);
            pen.line((0.25, 0.53), (0.47, 0.75), 3.5, 0xc8a046);
            pen.line((0.36, 0.64), (0.2, 0.8), 4.0, 0x6e4a2e);
        }
        ItemKind::Head => {
            let (cap, trim) = metal_or_leather(def.defense, 2);
            let dome = [
                (0.2, 0.62),
                (0.23, 0.42),
                (0.35, 0.26),
                (0.5, 0.21),
                (0.65, 0.26),
                (0.77, 0.42),
                (0.8, 0.62),
            ];
            pen.shape((0.5, 0.5), &dome, cap);
            pen.line((0.15, 0.65), (0.85, 0.65), 5.0, trim);
            pen.line((0.5, 0.65), (0.5, 0.8), 4.0, trim);
        }
        ItemKind::Chest => {
            let (cloth, trim) = metal_or_leather(def.defense, 4);
            let vest = [
                (0.3, 0.2),
                (0.42, 0.3),
                (0.58, 0.3),
                (0.7, 0.2),
                (0.86, 0.36),
                (0.74, 0.47),
                (0.72, 0.82),
                (0.28, 0.82),
                (0.26, 0.47),
                (0.14, 0.36),
            ];
            pen.shape((0.5, 0.5), &vest, cloth);
            pen.line((0.5, 0.32), (0.5, 0.8), 2.0, trim);
            pen.line((0.29, 0.66), (0.71, 0.66), 3.0, trim);
        }
        ItemKind::Ring => {
            let (band, stone) = if def.value >= 200 {
                (0xf0c850, 0xe02848)
            } else {
                (0xc87840, 0x58b878)
            };
            let width = 4.5 * pen.rect.width() / 46.0;
            pen.painter.circle_stroke(
                pen.at(0.5, 0.58),
                0.2 * pen.rect.width(),
                Stroke::new(width, pen.tone(band)),
            );
            pen.dot(0.5, 0.33, 0.1, stone);
        }
        ItemKind::Consumable => {
            let liquid = if def.heal > 0 { 0xd83a3a } else { 0x3f7ae0 };
            pen.line((0.5, 0.18), (0.5, 0.42), 9.0, 0xb8c4c8);
            pen.line((0.5, 0.14), (0.5, 0.22), 11.0, 0x8a6238);
            pen.dot(0.5, 0.6, 0.25, 0xb8c4c8);
            pen.dot(0.5, 0.61, 0.21, liquid);
            pen.dot(0.43, 0.53, 0.05, 0xf4f4f4);
        }
        ItemKind::Material => match def.key.as_str() {
            "boar_tusk" => {
                let tusk = [
                    (0.25, 0.78),
                    (0.2, 0.62),
                    (0.42, 0.56),
                    (0.6, 0.4),
                    (0.76, 0.16),
                    (0.78, 0.42),
                    (0.62, 0.64),
                    (0.42, 0.78),
                ];
                pen.shape((0.5, 0.6), &tusk, 0xe8dfc4);
                pen.line((0.22, 0.62), (0.28, 0.79), 4.0, 0x9a8a68);
            }
            "stolen_coin_purse" => {
                pen.dot(0.5, 0.6, 0.25, 0x8a5a34);
                let neck = [(0.32, 0.2), (0.68, 0.2), (0.58, 0.42), (0.42, 0.42)];
                pen.shape((0.5, 0.32), &neck, 0x9c6a3e);
                pen.line((0.38, 0.4), (0.62, 0.4), 3.0, 0xe0c060);
                pen.dot(0.5, 0.62, 0.09, 0xf0c850);
            }
            _ => {
                let hide = [
                    (0.2, 0.2),
                    (0.4, 0.3),
                    (0.6, 0.3),
                    (0.8, 0.2),
                    (0.72, 0.5),
                    (0.8, 0.8),
                    (0.5, 0.7),
                    (0.2, 0.8),
                    (0.28, 0.5),
                ];
                pen.shape((0.5, 0.5), &hide, 0x7a766f);
                let inner = [(0.36, 0.38), (0.64, 0.38), (0.62, 0.62), (0.38, 0.62)];
                pen.shape((0.5, 0.5), &inner, 0xa19b90);
            }
        },
    }
}

/// Main colour and trim: iron from this much defense on.
fn metal_or_leather(defense: u32, iron: u32) -> (u32, u32) {
    if defense >= iron {
        (0xaab4c0, 0x5f6b78)
    } else {
        (0x9a6a40, 0x5e3f26)
    }
}

/// A row with picture, name and number, as in shops and offers.
pub fn inline(
    ui: &mut egui::Ui,
    data: &GameData,
    template: protocol::ItemId,
    quantity: u16,
    size: f32,
) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    theme::slot(ui.painter(), rect, false, false);
    item(ui.painter(), rect.shrink(2.0), data, template, 1, 1.0);
    let name = crate::game::inventory::stack_name(data, template, u32::from(quantity));
    ui.label(egui::RichText::new(name).size(17.0).color(theme::TEXT));
}

/// What a button of the action bar does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Attack,
    /// A blow from close by.
    Strike,
    /// Something thrown from afar.
    Bolt,
    /// A blow all around.
    Whirl,
    Heal,
    Bag,
    People,
    /// An open book.
    Book,
    /// A folded sheet with a way on it.
    Map,
}

/// The colour behind a glyph, at the bottom of its slot.
pub fn glyph_tint(glyph: Glyph) -> Color32 {
    let [_, r, g, b] = match glyph {
        Glyph::Attack => 0x5a2a22_u32,
        Glyph::Strike => 0x3a4658,
        Glyph::Bolt => 0x6a3414,
        Glyph::Whirl => 0x1f5350,
        Glyph::Heal => 0x24552c,
        Glyph::Bag | Glyph::People | Glyph::Book | Glyph::Map => 0x40382c,
    }
    .to_be_bytes();
    Color32::from_rgb(r, g, b)
}

/// A sword from the pommel at `from` to the point at `to`.
fn sword(pen: &Pen, from: (f32, f32), to: (f32, f32), blade: u32) {
    let along = (to.0 - from.0, to.1 - from.1);
    let on = |part: f32| (from.0 + along.0 * part, from.1 + along.1 * part);
    let across = (-along.1 * 0.16, along.0 * 0.16);
    let guard = on(0.26);
    pen.line(on(0.26), to, 5.0, blade);
    pen.line(from, on(0.26), 4.0, 0x6e4a2e);
    pen.line(
        (guard.0 - across.0, guard.1 - across.1),
        (guard.0 + across.0, guard.1 + across.1),
        3.5,
        0xc8a046,
    );
}

pub fn glyph(painter: &Painter, rect: Rect, glyph: Glyph, opacity: f32) {
    let pen = Pen {
        painter,
        rect,
        opacity,
    };
    match glyph {
        Glyph::Attack => {
            sword(&pen, (0.2, 0.82), (0.8, 0.18), 0xcdd4de);
            sword(&pen, (0.8, 0.82), (0.2, 0.18), 0xe4e9f0);
        }
        Glyph::Strike => {
            // The arc the blade has cut.
            let arc = [
                (0.14, 0.52),
                (0.24, 0.3),
                (0.44, 0.17),
                (0.66, 0.16),
                (0.5, 0.26),
                (0.34, 0.38),
            ];
            pen.shape((0.36, 0.3), &arc, 0xf2d27a);
            sword(&pen, (0.26, 0.86), (0.8, 0.22), 0xe4e9f0);
        }
        Glyph::Bolt => {
            let tail = [(0.1, 0.9), (0.42, 0.44), (0.6, 0.6)];
            pen.shape((0.4, 0.62), &tail, 0xc8481a);
            let inner = [(0.22, 0.8), (0.47, 0.5), (0.55, 0.57)];
            pen.shape((0.43, 0.6), &inner, 0xf59a2a);
            pen.dot(0.63, 0.38, 0.21, 0xe8641e);
            pen.dot(0.64, 0.37, 0.15, 0xf9a932);
            pen.dot(0.66, 0.35, 0.08, 0xfff0b0);
        }
        Glyph::Whirl => {
            for (turn, tone) in [(0.0_f32, 0xe6f4f1), (0.333, 0xa9dcd4), (0.667, 0x6fc0b6)] {
                let at = |part: f32, radius: f32| {
                    let angle = (turn + part) * std::f32::consts::TAU;
                    (0.5 + angle.cos() * radius, 0.5 + angle.sin() * radius)
                };
                let blade = [
                    at(0.0, 0.12),
                    at(0.06, 0.3),
                    at(0.16, 0.4),
                    at(0.27, 0.38),
                    at(0.17, 0.3),
                    at(0.1, 0.18),
                ];
                pen.shape(at(0.1, 0.27), &blade, tone);
            }
            pen.dot(0.5, 0.5, 0.07, 0xe6f4f1);
        }
        Glyph::Heal => {
            pen.dot(0.5, 0.5, 0.36, 0x2f7a3a);
            pen.line((0.5, 0.24), (0.5, 0.76), 9.0, 0xd8ffd0);
            pen.line((0.24, 0.5), (0.76, 0.5), 9.0, 0xd8ffd0);
            pen.dot(0.7, 0.26, 0.04, 0xffffff);
        }
        Glyph::Bag => {
            pen.dot(0.5, 0.62, 0.27, 0x8a5a34);
            pen.dot(0.44, 0.58, 0.2, 0x9c6a3e);
            let neck = [(0.3, 0.16), (0.7, 0.16), (0.6, 0.42), (0.4, 0.42)];
            pen.shape((0.5, 0.3), &neck, 0x9c6a3e);
            pen.line((0.36, 0.4), (0.64, 0.4), 3.5, 0xe0c060);
            pen.line((0.5, 0.56), (0.5, 0.72), 3.0, 0x6e4a2e);
        }
        Glyph::Map => {
            for (i, paper) in [0xe6d8b4, 0xcdbd92, 0xe6d8b4].into_iter().enumerate() {
                let (left, right) = (0.1 + 0.27 * i as f32, 0.37 + 0.27 * i as f32);
                let (from, to) = if i % 2 == 0 { (0.0, 0.08) } else { (0.08, 0.0) };
                let fold = [
                    (left, 0.2 + from),
                    (right, 0.2 + to),
                    (right, 0.74 + to),
                    (left, 0.74 + from),
                ];
                pen.shape(((left + right) * 0.5, 0.5), &fold, paper);
            }
            for (from, to) in [((0.2, 0.68), (0.4, 0.5)), ((0.4, 0.5), (0.58, 0.58))] {
                pen.line(from, to, 2.0, 0x84704e);
            }
            pen.line((0.66, 0.36), (0.78, 0.48), 3.0, 0xb03a2a);
            pen.line((0.78, 0.36), (0.66, 0.48), 3.0, 0xb03a2a);
        }
        Glyph::Book => {
            let cover = [(0.08, 0.26), (0.92, 0.26), (0.92, 0.84), (0.08, 0.84)];
            pen.shape((0.5, 0.55), &cover, 0x7a3b2a);
            for side in [-1.0_f32, 1.0] {
                let x = |far: f32| 0.5 + side * far;
                let page = [
                    (x(0.0), 0.27),
                    (x(0.36), 0.2),
                    (x(0.36), 0.74),
                    (x(0.0), 0.81),
                ];
                let paper = if side < 0.0 { 0xe6d8b4 } else { 0xd6c69e };
                pen.shape((x(0.18), 0.5), &page, paper);
                for row in [0.0, 0.13, 0.26] {
                    pen.line(
                        (x(0.08), 0.375 + row),
                        (x(0.29), 0.335 + row),
                        1.8,
                        0x84704e,
                    );
                }
            }
            pen.line((0.5, 0.27), (0.5, 0.82), 1.8, 0x5a4a34);
        }
        Glyph::People => {
            for (x, y, size, tone) in [(0.66, 0.3, 0.8, 0x8f8672), (0.4, 0.36, 1.0, 0xd8ccae)] {
                pen.dot(x, y, 0.13 * size, tone);
                let body = [
                    (x - 0.24 * size, 0.84),
                    (x - 0.2 * size, y + 0.26 * size),
                    (x, y + 0.17 * size),
                    (x + 0.2 * size, y + 0.26 * size),
                    (x + 0.24 * size, 0.84),
                ];
                pen.shape((x, 0.74), &body, tone);
            }
        }
    }
}
