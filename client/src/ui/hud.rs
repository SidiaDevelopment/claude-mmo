//! What is always on the screen in the world: the player's own state, the
//! party, the target, the action bar, messages, big announcements and the
//! death notice.

use std::time::Duration;

use engine::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Response, RichText, Sense, Stroke,
    StrokeKind, Ui,
};

use super::chat;
use super::social::whereabouts;
use super::{icons, theme, Action, Dock};
use crate::client::whisper_to;
use crate::game::entities::{Entity, Kind};
use crate::game::inventory::Potion;
use crate::game::log::Tone;
use crate::game::progress::{xp_fraction, xp_text};
use crate::game::skills::Readiness;
use crate::game::{World, BANNER_SECONDS};
use crate::social::Social;
use protocol::{EntityId, SocialRequest};

const MESSAGE_SECONDS: f64 = 9.0;
const MAX_MESSAGES: usize = 6;
const BUTTON: egui::Vec2 = egui::vec2(68.0, 56.0);
const OWN_WIDTH: f32 = 216.0;

pub struct Status {
    pub dock: Option<Dock>,
    pub muted: bool,
    /// Round trip to the server.
    pub ping: Option<Duration>,
}

pub fn show(
    ctx: &egui::Context,
    world: &World,
    social: &Social,
    status: &Status,
    now: f64,
    actions: &mut Vec<Action>,
) {
    own_frame(ctx, world, social);
    // The windows need its place.
    if world.shop.is_none() && world.trade.open.is_none() && world.trade.ended.is_none() {
        target_frame(ctx, world, social, actions);
    }
    menu(ctx, world, status, actions);
    messages(ctx, world, now);
    action_bar(ctx, world, status, now, actions);
    banner(ctx, world, now);
    if world.dead {
        death_notice(ctx, actions);
    }
    if let Some(end) = world.leaving {
        leaving_notice(ctx, end - now, actions);
    }
}

fn area(id: &str, anchor: Align2, offset: [f32; 2]) -> egui::Area {
    egui::Area::new(egui::Id::unique(id)).anchor(anchor, offset)
}

fn own_frame(ctx: &egui::Context, world: &World, social: &Social) {
    let stats = &world.stats;
    area("own", Align2::LEFT_TOP, [12.0, 12.0]).show(ctx, |ui| {
        theme::panel().show(ui, |ui| {
            ui.set_width(OWN_WIDTH);
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.horizontal(|ui| {
                ui.label(RichText::new(&world.name).strong().color(theme::OWN_NAME));
                let level = RichText::new(format!("Level {}", stats.level)).strong();
                theme::right(ui, |ui| ui.label(level.color(theme::GOLD)));
            });
            theme::health_row(ui, OWN_WIDTH, stats.hp, stats.max_hp, theme::HEALTH)
                .on_hover_text("Health");
            let mana = format!("{} / {}", stats.mana, stats.max_mana);
            let part = stats.mana as f32 / stats.max_mana.max(1) as f32;
            let size = egui::vec2(OWN_WIDTH, 16.0);
            theme::bar_row(ui, size, part, &mana, theme::MANA)
                .on_hover_text("Mana, for skills. It comes back slowly.");
            let size = egui::vec2(OWN_WIDTH, 14.0);
            let text = xp_text(stats);
            theme::bar_row(ui, size, xp_fraction(stats), &text, theme::EXPERIENCE)
                .on_hover_text("Experience. Killing monsters fills it; then you gain a level.");
            ui.horizontal(|ui| {
                let gold = RichText::new(theme::gold(stats.gold)).size(14.0);
                ui.label(gold.color(theme::GOLD));
                let text = format!("Atk {}  Def {}", stats.attack, stats.defense);
                theme::right(ui, |ui| theme::note(ui, &text));
            });
        });
        if let Some(party) = &social.state.party {
            theme::panel()
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.set_width(OWN_WIDTH);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(RichText::new("Party").size(12.0).color(theme::MUTED));
                    let me = social.me();
                    let others = party.members.iter();
                    for member in others.filter(|m| !m.name.eq_ignore_ascii_case(me)) {
                        party_member(ui, world, member, member.name == party.leader);
                    }
                });
        }
    });
}

fn party_member(ui: &mut Ui, world: &World, member: &protocol::MemberView, leads: bool) {
    ui.horizontal(|ui| {
        let color = if member.online {
            theme::PLAYER_NAME
        } else {
            theme::MUTED
        };
        let name = if leads {
            format!("{} *", member.name)
        } else {
            member.name.clone()
        };
        let label = ui.label(RichText::new(name).size(14.0).color(color));
        if leads {
            label.on_hover_text("Leads the party");
        }
        theme::right(ui, |ui| {
            // Health is only known of those who are in view.
            match world.player_named(&member.name) {
                Some((_, seen)) if member.online => {
                    let part = seen.hp as f32 / seen.max_hp.max(1) as f32;
                    let size = egui::vec2(90.0, 9.0);
                    theme::bar_row(ui, size, part, "", theme::HEALTH);
                }
                _ => {
                    let place = RichText::new(whereabouts(world, member)).size(12.0);
                    ui.label(place.color(theme::MUTED));
                }
            }
        });
    });
}

fn target_frame(ctx: &egui::Context, world: &World, social: &Social, actions: &mut Vec<Action>) {
    let (Some(id), Some(target)) = (world.target(), world.target_entity()) else {
        return;
    };
    area("target", Align2::CENTER_TOP, [-40.0, 12.0]).show(ctx, |ui| {
        theme::panel().show(ui, |ui| {
            ui.set_width(if target.is_player() { 330.0 } else { 240.0 });
            let width = ui.available_width();
            ui.horizontal(|ui| {
                let color = crate::view::nameplates::name_color(&target.kind);
                ui.label(RichText::new(&target.name).strong().color(color));
                if target.level() > 0 {
                    theme::note(ui, &format!("Level {}", target.level()));
                }
                if let Kind::Monster { elite: true, .. } = target.kind {
                    ui.label(RichText::new("Elite").size(13.0).color(theme::GOLD));
                }
                theme::right(ui, |ui| {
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
            if target.max_hp > 0 {
                let color = theme::health_color(target);
                theme::health_row(ui, width, target.hp, target.max_hp, color);
            }
            if target.is_player() {
                player_buttons(ui, id, target, social, actions);
            } else if target.is_shop() {
                let near = world.distance_to(target) <= world.data.game.economy.shop_range;
                let button = egui::Button::new("Buy and sell");
                let response = ui.add_enabled(near, button);
                if response.clicked() {
                    actions.push(Action::OpenShop(id));
                }
                if !near {
                    theme::note(ui, "Walk closer to trade.");
                }
            }
        });
    });
}

/// What one can do with another player.
fn player_buttons(
    ui: &mut Ui,
    id: EntityId,
    target: &Entity,
    social: &Social,
    actions: &mut Vec<Action>,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.spacing_mut().button_padding = egui::vec2(8.0, 4.0);
        let name = || target.name.clone();
        if ui.button("Trade").clicked() {
            actions.push(Action::TradeInvite(id));
        }
        if ui.button("Whisper").clicked() {
            actions.push(whisper_to(&target.name));
        }
        if !social.is_in_party(&target.name) && ui.button("Party").clicked() {
            actions.push(Action::Social(SocialRequest::PartyInvite { name: name() }));
        }
        let my_guild = social.state.guild.as_ref();
        if my_guild.is_some_and(|g| social.leads(g))
            && !social.is_in_guild(&target.name)
            && ui.button("Guild").clicked()
        {
            actions.push(Action::Social(SocialRequest::GuildInvite { name: name() }));
        }
        if !social.is_friend(&target.name) && ui.button("Add friend").clicked() {
            actions.push(Action::Social(SocialRequest::FriendAdd { name: name() }));
        }
    });
}

fn menu(ctx: &egui::Context, world: &World, status: &Status, actions: &mut Vec<Action>) {
    area("menu", Align2::RIGHT_TOP, [-12.0, 12.0]).show(ctx, |ui| {
        ui.horizontal(|ui| {
            egui::Frame::new()
                .fill(Color32::from_black_alpha(150))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(egui::Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.label(RichText::new(&world.map.name).strong());
                    if let Some(ping) = status.ping {
                        theme::note(ui, &format!("{} ms", ping.as_millis()));
                    }
                });
            let sound = if status.muted { "Sound off" } else { "Sound" };
            for (label, dock) in [("Help (H)", Dock::Help), (sound, Dock::Sound)] {
                let open = status.dock == Some(dock);
                if ui.add(egui::Button::new(label).selected(open)).clicked() {
                    actions.push(Action::Toggle(dock));
                }
            }
            if ui.button("Leave world").clicked() {
                actions.push(Action::LeaveWorld);
            }
        });
    });
}

/// Fades in and out in the upper half of the window.
fn banner(ctx: &egui::Context, world: &World, now: f64) {
    let Some(banner) = world.banner.as_ref().filter(|_| !world.dead) else {
        return;
    };
    let age = now - banner.start;
    let fade = (age * 4.0)
        .min((BANNER_SECONDS - age) * 1.5)
        .clamp(0.0, 1.0) as f32;
    let painter = ctx.layer_painter(egui::LayerId::background());
    let screen = ctx.content_rect();
    let at = egui::pos2(screen.center().x - 40.0, screen.height() * 0.3);
    // Labels of the world may be behind it.
    let shade = egui::Rect::from_center_size(at + egui::vec2(0.0, 12.0), egui::vec2(480.0, 84.0));
    painter.rect_filled(
        shade,
        8.0,
        Color32::from_black_alpha(170).gamma_multiply(fade),
    );
    for (text, size, down, color) in [
        (&banner.title, 40.0, 0.0, theme::GOLD),
        (&banner.text, 17.0, 34.0, Color32::WHITE),
    ] {
        for (offset, color) in [(2.0, Color32::from_black_alpha(200)), (0.0, color)] {
            painter.text(
                at + egui::vec2(offset, down + offset),
                Align2::CENTER_CENTER,
                text,
                FontId::proportional(size),
                color.gamma_multiply(fade),
            );
        }
    }
}

fn messages(ctx: &egui::Context, world: &World, now: f64) {
    let above_chat = chat::bottom(ctx) - chat::HEIGHT;
    area("messages", Align2::LEFT_BOTTOM, [14.0, above_chat])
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
    // Beside the chat where there is room for both.
    let aside = if chat::bottom(ctx) > -20.0 {
        (chat::WIDTH * 0.5 - 100.0).max(0.0)
    } else {
        0.0
    };
    area("actions", Align2::CENTER_BOTTOM, [aside, -12.0]).show(ctx, |ui| {
        ui.vertical_centered(|ui| {
            if let Some(hint) = interaction(world) {
                let button = egui::Button::new(RichText::new(hint).color(theme::GOLD));
                if ui.add(button).clicked() {
                    actions.push(Action::Interact);
                }
            }
            theme::panel()
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        let look = Look {
                            active: world.attacking(),
                            dim: world.dead || world.map.safe,
                            ..Look::default()
                        };
                        let attack = bar_button(ui, "F", "Attack", look);
                        if attack.clicked() {
                            actions.push(Action::ToggleAttack);
                        }
                        attack.on_hover_text("Hit the target again and again, on / off");
                        skill_buttons(ui, world, now, actions);
                        potion_buttons(ui, world, now, actions);
                        for (key, label, dock) in
                            [("I", "Bag", Dock::Inventory), ("O", "Social", Dock::Social)]
                        {
                            let look = Look {
                                open: status.dock == Some(dock),
                                ..Look::default()
                            };
                            if bar_button(ui, key, label, look).clicked() {
                                actions.push(Action::Toggle(dock));
                            }
                        }
                    });
                });
        });
    });
}

/// What the E key would do now.
fn interaction(world: &World) -> Option<String> {
    if world.dead || world.trade.open.is_some() {
        return None;
    }
    if let Some((_, loot)) = world.loot_in_reach() {
        return Some(format!("E  Pick up {}", loot.name));
    }
    let (_, npc) = world.shop_in_reach().filter(|_| world.shop.is_none())?;
    Some(format!("E  Buy and sell: {}", npc.name))
}

fn skill_buttons(ui: &mut Ui, world: &World, now: f64, actions: &mut Vec<Action>) {
    for (i, skill) in world.skills.0.iter().enumerate() {
        let no_mana = skill.readiness(world.stats.mana, now) == Readiness::NoMana;
        let look = Look {
            dim: world.dead || (skill.harms() && world.map.safe),
            cooldown: skill.remaining_fraction(now),
            seconds: skill.remaining(now),
            mana: Some((skill.def.mana_cost, world.stats.mana < skill.def.mana_cost)),
            missing: no_mana,
            ..Look::default()
        };
        let key = skill.def.hotkey.to_string();
        let button = bar_button(ui, &key, &skill.def.name, look);
        if button.clicked() {
            actions.push(Action::UseSkill(i));
        }
        let text = format!("{}\n{}", skill.def.name, skill.description());
        button.on_hover_text(text);
    }
}

fn potion_buttons(ui: &mut Ui, world: &World, now: f64, actions: &mut Vec<Action>) {
    for (key, potion, template, name) in [
        ("5", Potion::Health, "health_potion", "health"),
        ("6", Potion::Mana, "mana_potion", "mana"),
    ] {
        let found = world.inventory.potion(&world.data, potion);
        let count = found.map_or(0, |(_, count)| count);
        let (seconds, cooldown) = world.potion_wait(now);
        let look = Look {
            dim: world.dead || count == 0,
            cooldown: if count > 0 { cooldown } else { 0.0 },
            seconds: if count > 0 { seconds } else { 0.0 },
            ..Look::default()
        };
        let button = bar_button(ui, key, &format!("x {count}"), look);
        if seconds <= 0.0 || count == 0 {
            let template = found.map_or(template, |(item, _)| item.template.as_str());
            let center = button.rect.center_top() + egui::vec2(4.0, 21.0);
            let picture = Rect::from_center_size(center, egui::vec2(34.0, 34.0));
            let opacity = if count > 0 { 1.0 } else { 0.35 };
            icons::item(ui.painter(), picture, &world.data, template, 1, opacity);
        }
        if button.clicked() {
            actions.push(Action::UsePotion(potion));
        }
        let text = format!("Drink a potion to restore {name}. The merchant sells them.");
        button.on_hover_text(text);
    }
}

#[derive(Default)]
struct Look {
    /// Fighting: a warning red.
    active: bool,
    /// Its window is open.
    open: bool,
    dim: bool,
    /// Part of the cooldown that is left.
    cooldown: f32,
    seconds: f64,
    /// Cost, and whether that is more than there is.
    mana: Option<(u32, bool)>,
    /// Ready but for the mana.
    missing: bool,
}

/// A button of the action bar: key and mana cost in the corners, name below,
/// cooldown as a dark clock hand sweeping away.
fn bar_button(ui: &mut Ui, key: &str, label: &str, look: Look) -> Response {
    let (rect, response) = ui.allocate_exact_size(BUTTON, Sense::click());
    let painter = ui.painter().with_clip_rect(rect.expand(2.0));
    let fill = match () {
        () if look.active => Color32::from_rgb(134, 44, 32),
        () if look.open => theme::ACCENT,
        () if look.missing => Color32::from_rgb(34, 38, 58),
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
    let faded = look.dim || look.missing || look.cooldown > 0.0;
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
        // Long names must fit too.
        FontId::proportional(if label.len() > 10 { 10.5 } else { 12.0 }),
        color,
    );
    if let Some((cost, missing)) = look.mana {
        let color = if missing {
            Color32::from_rgb(255, 120, 110)
        } else {
            Color32::from_rgb(130, 180, 255)
        };
        painter.text(
            egui::pos2(rect.max.x - 6.0, rect.min.y + 5.0),
            Align2::RIGHT_TOP,
            cost.to_string(),
            FontId::proportional(12.0),
            color,
        );
    }
    if look.seconds > 0.0 {
        painter.text(
            rect.center_top() + egui::vec2(0.0, 14.0),
            Align2::CENTER_TOP,
            format!("{:.1}", look.seconds),
            FontId::proportional(19.0),
            Color32::WHITE,
        );
    }
    response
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

/// Below the notice of death, which may be there at the same time.
fn leaving_notice(ctx: &egui::Context, seconds: f64, actions: &mut Vec<Action>) {
    area("leaving", Align2::CENTER_CENTER, [-40.0, 150.0])
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            theme::panel().show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.set_width(300.0);
                    let left = seconds.ceil().max(0.0);
                    let title = format!("Leaving in {left:.0} s");
                    ui.label(RichText::new(title).size(22.0).color(theme::GOLD));
                    theme::note(ui, "Until then you can still be attacked.");
                    if theme::main_button(ui, "Cancel (Esc)", true).clicked() {
                        actions.push(Action::StayInWorld);
                    }
                });
            });
        });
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
