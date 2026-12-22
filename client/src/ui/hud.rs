//! What is always on the screen in the world: own health, target, action
//! bar, messages, and the death notice.

use std::time::Duration;

use engine::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind,
    Ui,
};

use super::{theme, Action};
use crate::game::log::Tone;
use crate::game::World;

const MESSAGE_SECONDS: f64 = 9.0;
const MAX_MESSAGES: usize = 7;
const BUTTON: egui::Vec2 = egui::vec2(92.0, 52.0);

pub struct Status {
    pub inventory_open: bool,
    /// Round trip to the server.
    pub ping: Option<Duration>,
}

pub fn show(
    ctx: &egui::Context,
    world: &World,
    status: &Status,
    now: f64,
    actions: &mut Vec<Action>,
) {
    own_frame(ctx, world);
    target_frame(ctx, world);
    menu(ctx, status, actions);
    messages(ctx, world, now);
    action_bar(ctx, world, status, now, actions);
    if world.dead {
        death_notice(ctx, actions);
    }
}

fn area(id: &str, anchor: Align2, offset: [f32; 2]) -> egui::Area {
    egui::Area::new(egui::Id::unique(id)).anchor(anchor, offset)
}

fn own_frame(ctx: &egui::Context, world: &World) {
    area("own", Align2::LEFT_TOP, [12.0, 12.0]).show(ctx, |ui| {
        theme::panel().show(ui, |ui| {
            ui.set_width(210.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(&world.name).strong().color(theme::OWN_NAME));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let attack = format!("Attack {}", world.stats.attack);
                    ui.label(RichText::new(attack).color(theme::GOLD));
                });
            });
            theme::health_row(ui, 210.0, world.stats.hp, world.stats.max_hp, theme::HEALTH);
        });
    });
}

fn target_frame(ctx: &egui::Context, world: &World) {
    let Some(target) = world.target_entity() else {
        return;
    };
    area("target", Align2::CENTER_TOP, [0.0, 12.0]).show(ctx, |ui| {
        theme::panel().show(ui, |ui| {
            ui.set_width(230.0);
            ui.horizontal(|ui| {
                let color = if target.is_monster() {
                    theme::MONSTER_NAME
                } else {
                    theme::PLAYER_NAME
                };
                ui.label(RichText::new(&target.name).strong().color(color));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let distance = world.distance_to(target);
                    let too_far = distance > world.data.game.player.attack_range;
                    let note = if target.dead {
                        RichText::new("Dead").color(theme::MUTED)
                    } else if world.attacking() && too_far {
                        RichText::new("Too far to hit").color(theme::PROBLEM)
                    } else {
                        RichText::new(format!("{distance:.0} m")).color(theme::MUTED)
                    };
                    ui.label(note.size(13.0));
                });
            });
            theme::health_row(
                ui,
                230.0,
                target.hp,
                target.max_hp,
                theme::health_color(target),
            );
        });
    });
}

fn menu(ctx: &egui::Context, status: &Status, actions: &mut Vec<Action>) {
    area("menu", Align2::RIGHT_TOP, [-12.0, 12.0]).show(ctx, |ui| {
        ui.horizontal(|ui| {
            if let Some(ping) = status.ping {
                let text = format!("{} ms", ping.as_millis());
                ui.label(RichText::new(text).small().color(Color32::WHITE));
            }
            if ui.button("Help (H)").clicked() {
                actions.push(Action::ToggleHelp);
            }
            if ui.button("Leave world").clicked() {
                actions.push(Action::LeaveWorld);
            }
        });
    });
}

fn messages(ctx: &egui::Context, world: &World, now: f64) {
    area("messages", Align2::LEFT_BOTTOM, [14.0, -14.0])
        .interactable(false)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for line in world.log.recent(now, MESSAGE_SECONDS, MAX_MESSAGES) {
                let left = ((MESSAGE_SECONDS - (now - line.time)) as f32).clamp(0.0, 1.0);
                let color = match line.tone {
                    Tone::Info => theme::TEXT,
                    Tone::Gain => theme::GAIN,
                    Tone::Problem => theme::PROBLEM,
                };
                let mut text = line.text.clone();
                if line.count > 1 {
                    text += &format!(" (x{})", line.count);
                }
                egui::Frame::new()
                    .fill(Color32::from_black_alpha(150))
                    .corner_radius(CornerRadius::same(3))
                    .inner_margin(egui::Margin::symmetric(7, 3))
                    .multiply_with_opacity(left)
                    .show(ui, |ui| {
                        ui.set_max_width(320.0);
                        let color = color.gamma_multiply(left);
                        ui.label(RichText::new(text).size(14.0).color(color));
                    });
            }
        });
}

fn action_bar(
    ctx: &egui::Context,
    world: &World,
    status: &Status,
    now: f64,
    actions: &mut Vec<Action>,
) {
    area("actions", Align2::CENTER_BOTTOM, [0.0, -12.0]).show(ctx, |ui| {
        ui.vertical_centered(|ui| {
            if let Some((_, loot)) = world.loot_in_reach().filter(|_| !world.dead) {
                let text = format!("E  Pick up {}", loot.name);
                let button = egui::Button::new(RichText::new(text).color(theme::GOLD));
                if ui.add(button).clicked() {
                    actions.push(Action::PickUp);
                }
            }
            theme::panel()
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let mut slot = |key: &str, label: &str, look: Look, action: Action| {
                            if bar_button(ui, key, label, look) {
                                actions.push(action);
                            }
                        };
                        let look = Look {
                            active: world.attacking(),
                            dim: world.dead,
                            ..Look::default()
                        };
                        slot("F", "Attack", look, Action::ToggleAttack);
                        for (i, skill) in world.skills.0.iter().enumerate() {
                            let look = Look {
                                dim: world.dead,
                                cooldown: skill.remaining_fraction(now),
                                seconds: skill.remaining(now),
                                ..Look::default()
                            };
                            let key = (i + 1).to_string();
                            slot(&key, &skill.def.name, look, Action::UseSkill(i));
                        }
                        let look = Look {
                            active: status.inventory_open,
                            ..Look::default()
                        };
                        slot("I", "Inventory", look, Action::ToggleInventory);
                    });
                });
        });
    });
}

#[derive(Default)]
struct Look {
    active: bool,
    dim: bool,
    /// Part of the cooldown that is left.
    cooldown: f32,
    seconds: f64,
}

/// A button of the action bar: key in the corner, name below, cooldown as a
/// dark clock hand sweeping away.
fn bar_button(ui: &mut Ui, key: &str, label: &str, look: Look) -> bool {
    let (rect, response) = ui.allocate_exact_size(BUTTON, Sense::click());
    let painter = ui.painter().with_clip_rect(rect.expand(2.0));
    let fill = match () {
        () if look.active => Color32::from_rgb(134, 44, 32),
        () if response.is_pointer_button_down_on() => Color32::from_rgb(96, 82, 58),
        () if response.hovered() => Color32::from_rgb(78, 70, 56),
        () => Color32::from_rgb(54, 50, 44),
    };
    let edge = if look.active {
        Color32::from_rgb(255, 150, 90)
    } else {
        Color32::from_rgb(110, 98, 74)
    };
    painter.rect_filled(rect, 4.0, fill);
    if look.cooldown > 0.0 {
        sweep(&ui.painter().with_clip_rect(rect), rect, look.cooldown);
    }
    painter.rect_stroke(rect, 4.0, Stroke::new(1.5, edge), StrokeKind::Inside);
    let faded = look.dim || look.cooldown > 0.0;
    let color = if faded { theme::MUTED } else { theme::TEXT };
    painter.text(
        rect.min + egui::vec2(7.0, 4.0),
        Align2::LEFT_TOP,
        key,
        FontId::proportional(14.0),
        theme::GOLD,
    );
    painter.text(
        rect.center_bottom() - egui::vec2(0.0, 6.0),
        Align2::CENTER_BOTTOM,
        label,
        FontId::proportional(13.0),
        color,
    );
    if look.seconds > 0.0 {
        painter.text(
            rect.center_top() + egui::vec2(0.0, 4.0),
            Align2::CENTER_TOP,
            format!("{:.1}", look.seconds),
            FontId::proportional(20.0),
            Color32::WHITE,
        );
    }
    response.clicked()
}

/// Darkens the part of a clock face that is left, clockwise from the top.
fn sweep(painter: &egui::Painter, rect: Rect, left: f32) {
    use std::f32::consts::TAU;
    let radius = rect.size().length();
    let center = rect.center();
    let at = |turn: f32| {
        let (sin, cos) = (turn * TAU).sin_cos();
        center + egui::vec2(sin, -cos) * radius
    };
    let from = 1.0 - left;
    // Triangles, because the whole sector is not convex.
    const PARTS: u32 = 24;
    let mut mesh = egui::Mesh::default();
    let color = Color32::from_black_alpha(150);
    mesh.colored_vertex(center, color);
    for i in 0..=PARTS {
        let turn = from + left * i as f32 / PARTS as f32;
        mesh.colored_vertex(at(turn), color);
        if i > 0 {
            mesh.add_triangle(0, i, i + 1);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

fn death_notice(ctx: &egui::Context, actions: &mut Vec<Action>) {
    let shade = Rect::from_min_max(Pos2::ZERO, ctx.content_rect().max);
    ctx.layer_painter(egui::LayerId::background()).rect_filled(
        shade,
        0.0,
        Color32::from_rgba_unmultiplied(60, 0, 0, 90),
    );
    area("dead", Align2::CENTER_CENTER, [0.0, -60.0]).show(ctx, |ui| {
        theme::panel()
            .inner_margin(egui::Margin::same(20))
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.set_width(240.0);
                    ui.label(RichText::new("You died").size(30.0).color(theme::PROBLEM));
                    ui.label("You keep everything you own.");
                    ui.add_space(4.0);
                    if theme::main_button(ui, "Respawn (R)", true).clicked() {
                        actions.push(Action::Respawn);
                    }
                });
            });
    });
}
