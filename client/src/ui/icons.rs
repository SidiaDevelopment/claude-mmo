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
    template: &str,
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
        let at = rect.max - egui::vec2(4.0, 1.0);
        for (offset, color) in [(1.0, Color32::BLACK), (0.0, Color32::WHITE)] {
            painter.text(
                at + egui::vec2(offset, offset),
                Align2::RIGHT_BOTTOM,
                &label,
                FontId::proportional(13.0),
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
pub fn inline(ui: &mut egui::Ui, data: &GameData, template: &str, quantity: u16, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, 3.0, Color32::from_rgb(34, 33, 32));
    item(ui.painter(), rect, data, template, 1, 1.0);
    let name = crate::game::inventory::stack_name(data, template, u32::from(quantity));
    ui.label(egui::RichText::new(name).size(14.0).color(theme::TEXT));
}
