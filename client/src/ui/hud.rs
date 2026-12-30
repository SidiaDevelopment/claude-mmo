//! What is always on the screen in the world: the player's own state, the
//! party, the target, the action bar, messages, big announcements and the
//! death notice.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use engine::egui::{
    self, pos2, vec2, Align2, Color32, FontId, Galley, Painter, Pos2, Rect, Response, RichText,
    Sense, Stroke, StrokeKind, Ui,
};
use gamedata::SkillEffect;
use interface::{Placed, Screen, ScreenFile};

use super::chat;
use super::icons::Glyph;
use super::menu::Page;
use super::social::whereabouts;
use super::{icons, leaving, minimap, theme, tracker, window, Action, Dock};
use crate::client::whisper_to;
use crate::game::entities::{Entity, Kind};
use crate::game::inventory::Potion;
use crate::game::log::Tone;
use crate::game::marks::Business;
use crate::game::progress::{xp_fraction, xp_text};
use crate::game::skills::Readiness;
use crate::game::talk::Conversation;
use crate::game::{World, BANNER_SECONDS};
use crate::social::Social;
use protocol::{EntityId, SocialRequest};

const MESSAGE_SECONDS: f64 = 9.0;
const MAX_MESSAGES: usize = 6;
/// A button of the action bar.
const SLOT: f32 = 64.0;
const SLOT_GAP: f32 = 6.0;
const BAR_MARGIN: i8 = 10;
const EXPERIENCE_HEIGHT: f32 = 10.0;
/// What the action bar takes of the window's height, with the gap below it.
pub const ACTION_BAR_HEIGHT: f32 =
    SLOT + SLOT_GAP + EXPERIENCE_HEIGHT + 2.0 * BAR_MARGIN as f32 + theme::EDGE_GAP;

pub struct Status {
    pub dock: Option<Dock>,
    /// Round trip to the server.
    pub ping: Option<Duration>,
    /// Pictures per second, if they are to be shown.
    pub fps: Option<f64>,
    /// The tracker of the quests is shown where nothing else is.
    pub quests: bool,
}

pub fn show(
    ctx: &egui::Context,
    world: &World,
    social: &Social,
    status: &Status,
    now: f64,
    actions: &mut Vec<Action>,
) {
    window::sweep(ctx);
    let screen = screen(ctx);
    let live = Live {
        world,
        social,
        status,
    };
    let drawn = interface::live(ctx, &screen, &live);
    let script = <interface::script::Hud as interface::script::Bound>::of(&screen);
    let script = script.unwrap_or_default();
    if script.help.clicked(&drawn.clicked) {
        actions.push(Action::Toggle(Dock::Help));
    }
    if script.menu.clicked(&drawn.clicked) {
        actions.push(Action::Menu(Some(Page::Main)));
    }
    for action in &drawn.actions {
        tracing::warn!(action, "the screen asks for an unknown action");
    }
    if let Some(place) = drawn.part("party") {
        party(ctx, world, social, place);
    }
    // The windows need its place.
    let free = world.shop.is_none() && world.trade.open.is_none() && world.trade.ended.is_none();
    if let Some(place) = drawn.part("target").filter(|_| free) {
        target_frame(ctx, world, social, place, actions);
    }
    messages(ctx, world, now);
    if let Some(place) = drawn.part("action_bar") {
        action_bar(ctx, world, status, place, now, actions);
    }
    if let Some(place) = drawn.part("banner") {
        // The band of the banner is a little below its words.
        let shown = banner(ctx, world, now, place.rect.center() - vec2(0.0, 20.0));
        if !world.dead {
            // In its place, or below it while it is there.
            let top = place.rect.top() + (place.rect.height() + 8.0) * shown;
            tracker::news(ctx, world, now, place.rect.center().x, top, 900.0);
        }
    }
    // The windows at the right edge need the place of both.
    let place = drawn.part("minimap").filter(|_| status.dock.is_none());
    if let Some(place) = place {
        minimap::show(ctx, world, social, place, now);
    }
    let place = drawn.part("tracker").filter(|_| status.quests);
    if let Some(place) = place.filter(|_| status.dock.is_none()) {
        tracker::show(ctx, world, place);
    }
    // The countdown takes its place in the middle, and blocks its button.
    death_notice(ctx, world.dead && world.leaving.is_none(), actions);
    if let Some(state) = world.leaving {
        let stays = world.data.game.logout.seconds;
        leaving::show(ctx, state, stays, now, actions);
    }
}

/// The screen as the editor last saved it; the one that comes with the
/// program where there is no file. The file is read again when it changes.
fn screen(ctx: &egui::Context) -> Arc<Screen> {
    let id = egui::Id::unique("screen of the world");
    let file = ctx.data_mut(|data| {
        data.get_temp_mut_or_insert_with(id, || {
            let path = interface::file::locate(interface::hud::FILE);
            let file = ScreenFile::open(path, interface::hud::built_in());
            if let Some(problem) = &file.problem {
                tracing::warn!(%problem, "the screen of the world cannot be used");
            }
            Arc::new(Mutex::new(file))
        })
        .clone()
    });
    let mut file = file.lock().unwrap_or_else(PoisonError::into_inner);
    file.refresh();
    file.shared()
}

/// The values of [`interface::hud::VALUES`], from the game.
struct Live<'a> {
    world: &'a World,
    social: &'a Social,
    status: &'a Status,
}

impl interface::Source for Live<'_> {
    fn text(&self, key: &str) -> Option<String> {
        let stats = &self.world.stats;
        Some(match key {
            "player.name" => self.world.name.clone(),
            "player.level" => stats.level.to_string(),
            "player.gold" => {
                let gold = theme::gold(stats.gold);
                gold.trim_end_matches(" gold").to_owned()
            }
            "player.health" => stats.hp.to_string(),
            "player.health.max" => stats.max_hp.to_string(),
            "player.mana" => stats.mana.to_string(),
            "player.mana.max" => stats.max_mana.to_string(),
            "player.attack" => stats.attack.to_string(),
            "player.defense" => stats.defense.to_string(),
            "place.name" => self.world.map.name.clone(),
            "connection" => {
                let mut numbers = Vec::new();
                if let Some(ping) = self.status.ping {
                    numbers.push(format!("{} ms", ping.as_millis()));
                }
                if let Some(fps) = self.status.fps {
                    numbers.push(format!("{fps:.0} fps  {:.1} ms", 1000.0 / fps));
                }
                numbers.join("   ")
            }
            _ => return None,
        })
    }

    fn part(&self, key: &str) -> Option<f32> {
        let stats = &self.world.stats;
        Some(match key {
            "player.health.part" => stats.hp as f32 / stats.max_hp.max(1) as f32,
            "player.mana.part" => stats.mana as f32 / stats.max_mana.max(1) as f32,
            "player.experience.part" => xp_fraction(stats),
            _ => return None,
        })
    }

    fn flag(&self, key: &str) -> Option<bool> {
        Some(match key {
            "player.dead" => self.world.dead,
            "player.in_party" => self.social.state.party.is_some(),
            "help.open" => self.status.dock == Some(Dock::Help),
            _ => return None,
        })
    }
}

fn party(ctx: &egui::Context, world: &World, social: &Social, place: &Placed) {
    let Some(party) = &social.state.party else {
        return;
    };
    place.area("party").show(ctx, |ui| {
        theme::panel()
            .inner_margin(egui::Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(place.rect.width() - 28.0);
                ui.spacing_mut().item_spacing.y = 4.0;
                theme::caption(ui, "Party");
                let me = social.me();
                let others = party.members.iter();
                for member in others.filter(|m| !m.name.eq_ignore_ascii_case(me)) {
                    party_member(ui, world, member, member.name == party.leader);
                }
            });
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
        let label = ui.label(RichText::new(name).size(17.0).color(color));
        if leads {
            label.on_hover_text("Leads the party");
        }
        theme::right(ui, |ui| {
            // Health is only known of those who are in view.
            match world.player_named(&member.name) {
                Some((_, seen)) if member.online => {
                    let part = seen.hp as f32 / seen.max_hp.max(1) as f32;
                    theme::bar_row(ui, vec2(140.0, 11.0), part, "", theme::HEALTH);
                }
                _ => {
                    let place = RichText::new(whereabouts(world, member)).size(theme::TINY);
                    ui.label(place.color(theme::MUTED));
                }
            }
        });
    });
}

fn target_frame(
    ctx: &egui::Context,
    world: &World,
    social: &Social,
    place: &Placed,
    actions: &mut Vec<Action>,
) {
    let (Some(id), Some(target)) = (world.target(), world.target_entity()) else {
        return;
    };
    // One for each width: an area hangs where its size in the last frame puts it.
    let area = match target.is_player() {
        true => "target player",
        false => "target",
    };
    place.area(area).show(ctx, |ui| {
        theme::panel().show(ui, |ui| {
            ui.set_width(if target.is_player() { 500.0 } else { 380.0 });
            ui.horizontal(|ui| {
                if target.level() > 0 {
                    let (badge, _) = ui.allocate_exact_size(vec2(50.0, 50.0), Sense::hover());
                    let level = target.level().to_string();
                    theme::medallion(ui.painter(), badge.center(), 23.0, &level, None);
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 5.0;
                    target_title(ui, world, target);
                    if target.max_hp > 0 {
                        let color = theme::health_color(target);
                        let width = ui.available_width();
                        theme::health_row(ui, width, target.hp, target.max_hp, color);
                    }
                });
            });
            if target.is_player() {
                player_buttons(ui, id, target, social, actions);
            } else if target.is_shop() {
                let near = world.distance_to(target) <= world.data.game.economy.shop_range;
                ui.horizontal(|ui| {
                    let button = egui::Button::new("Buy and sell");
                    if ui.add_enabled(near, button).clicked() {
                        actions.push(Action::OpenShop(id));
                    }
                    if !near {
                        theme::note(ui, "Walk closer to trade.");
                    }
                });
            }
        });
    });
}

/// Name, rank and distance of the target.
fn target_title(ui: &mut Ui, world: &World, target: &Entity) {
    ui.horizontal(|ui| {
        let color = crate::view::nameplates::name_color(&target.kind);
        let font = theme::display(ui.ctx(), 20.0);
        ui.label(RichText::new(&target.name).font(font).color(color));
        if let Kind::Monster { elite: true, .. } = target.kind {
            ui.label(RichText::new("Elite").size(theme::SMALL).color(theme::GOLD));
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
            ui.label(note.size(theme::SMALL));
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
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.spacing_mut().button_padding = vec2(11.0, 5.0);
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

/// Fades in and out in the upper half of the window. Returns how much of it is
/// there, 0 to 1.
fn banner(ctx: &egui::Context, world: &World, now: f64, at: Pos2) -> f32 {
    let Some(banner) = world.banner.as_ref().filter(|_| !world.dead) else {
        return 0.0;
    };
    let age = now - banner.start;
    let fade = (age * 4.0)
        .min((BANNER_SECONDS - age) * 1.5)
        .clamp(0.0, 1.0) as f32;
    let painter = ctx.layer_painter(egui::LayerId::background());
    // Labels of the world may be behind it: a band that fades out sideways.
    let band = Rect::from_center_size(at + vec2(0.0, 20.0), vec2(900.0, 136.0));
    theme::band(&painter, band, fade);
    let title = theme::display(ctx, 56.0);
    let color = theme::GOLD.gamma_multiply(fade);
    theme::shadowed(
        &painter,
        at,
        Align2::CENTER_CENTER,
        &banner.title,
        title,
        color,
    );
    theme::ornament(&painter, at + vec2(0.0, 40.0), 520.0, fade);
    let color = Color32::WHITE.gamma_multiply(fade);
    let font = FontId::proportional(22.0);
    let below = at + vec2(0.0, 64.0);
    theme::shadowed(
        &painter,
        below,
        Align2::CENTER_CENTER,
        &banner.text,
        font,
        color,
    );
    fade
}

fn messages(ctx: &egui::Context, world: &World, now: f64) {
    let painter = ctx.layer_painter(egui::LayerId::background());
    let lines = world.log.recent(now, MESSAGE_SECONDS, MAX_MESSAGES);
    let lines: Vec<_> = lines
        .map(|line| {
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
            let words = painter.layout(text, FontId::proportional(16.5), color, 440.0);
            (words, color, left)
        })
        .collect();
    if lines.is_empty() {
        return;
    }
    let size = |words: &Galley| words.size() + vec2(24.0, 9.0);
    let gap = 3.0;
    let height: f32 = lines.iter().map(|(words, ..)| size(words).y + gap).sum();
    // Put there by the height they have now. By that of the last frame, as an area does
    // by itself, all of them would jump whenever one comes or goes.
    let bottom = ctx.content_rect().bottom() + chat::bottom(ctx) - chat::HEIGHT;
    let left_edge = ctx.content_rect().left() + theme::EDGE_GAP;
    let corner = pos2(left_edge, bottom - (height - gap));
    let area = egui::Area::new(egui::Id::unique("messages")).interactable(false);
    area.fixed_pos(corner).constrain(false).show(ctx, |ui| {
        ui.spacing_mut().item_spacing.y = gap;
        for (words, color, left) in lines {
            let (rect, _) = ui.allocate_exact_size(size(&words), Sense::hover());
            let painter = ui.painter();
            theme::plate(painter, rect, left);
            let strip = rect.with_max_x(rect.left() + 3.0);
            painter.rect_filled(strip, 0.0, color.gamma_multiply(left));
            let at = rect.min + vec2(14.0, 4.0);
            painter.galley_with_override_text_color(at, words, color.gamma_multiply(left));
        }
    });
}

fn action_bar(
    ctx: &egui::Context,
    world: &World,
    status: &Status,
    place: &Placed,
    now: f64,
    actions: &mut Vec<Action>,
) {
    let bar = place.area("actions").show(ctx, |ui| {
        ui.vertical_centered(|ui| {
            theme::panel()
                .inner_margin(egui::Margin::same(BAR_MARGIN))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(SLOT_GAP, SLOT_GAP);
                    let row = ui.horizontal(|ui| {
                        let look = Look {
                            glyph: Some(Glyph::Attack),
                            active: world.attacking(),
                            dim: world.dead || world.map.safe,
                            ..Look::default()
                        };
                        let attack = bar_button(ui, "F", look);
                        if attack.clicked() {
                            actions.push(Action::ToggleAttack);
                        }
                        attack.on_hover_text("Attack\nHit the target again and again, on / off");
                        skill_buttons(ui, world, now, actions);
                        potion_buttons(ui, world, now, actions);
                        for (key, glyph, hint, dock) in [
                            ("I", Glyph::Bag, "Inventory", Dock::Inventory),
                            ("O", Glyph::People, "Friends, party, guild", Dock::Social),
                            ("L", Glyph::Book, "Quests", Dock::Quests),
                            ("N", Glyph::Map, "Map", Dock::Map),
                        ] {
                            let look = Look {
                                glyph: Some(glyph),
                                open: status.dock == Some(dock),
                                ..Look::default()
                            };
                            let button = bar_button(ui, key, look);
                            if button.clicked() {
                                actions.push(Action::Toggle(dock));
                            }
                            button.on_hover_text(hint);
                        }
                    });
                    experience(ui, world, row.response.rect.width());
                });
        });
    });
    // Not in the area of the bar: that hangs by its lower edge where its size in the last
    // frame puts it, so the bar would jump whenever a hint comes or goes.
    if let Some(hint) = interaction(world) {
        let words = key_words(ctx, &hint);
        let size = key_hint_size(&words);
        let gap = ctx.global_style().spacing.item_spacing.y;
        let corner = bar.response.rect.center_top() - vec2(size.x * 0.5, size.y + gap);
        let area = egui::Area::new(egui::Id::unique("interaction"));
        area.fixed_pos(corner).default_size(size).show(ctx, |ui| {
            if key_hint(ui, "E", words).clicked() {
                actions.push(Action::Interact);
            }
        });
    }
}

/// The way to the next level, in ten parts.
fn experience(ui: &mut Ui, world: &World, width: f32) {
    let stats = &world.stats;
    let size = vec2(width, EXPERIENCE_HEIGHT);
    let part = xp_fraction(stats);
    let bar = theme::bar_row(ui, size, part, "", theme::EXPERIENCE);
    let rect = bar.rect;
    for i in 1..10 {
        let x = rect.left() + rect.width() * i as f32 / 10.0;
        let notch = Stroke::new(1.0, Color32::from_black_alpha(150));
        ui.painter().vline(x.round() + 0.5, rect.y_range(), notch);
    }
    let text = format!(
        "Experience: {}\nKilling monsters fills it; then you gain a level.",
        xp_text(stats)
    );
    bar.on_hover_text(text);
}

fn key_words(ctx: &egui::Context, text: &str) -> Arc<Galley> {
    let font = FontId::proportional(theme::BODY);
    let painter = ctx.layer_painter(egui::LayerId::background());
    painter.layout_no_wrap(text.to_owned(), font, theme::GOLD)
}

fn key_hint_size(words: &Galley) -> egui::Vec2 {
    vec2(words.size().x + 78.0, 44.0)
}

/// A key and what it would do now, to click as well.
fn key_hint(ui: &mut Ui, key: &str, words: Arc<Galley>) -> Response {
    let size = key_hint_size(&words);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter();
    painter.extend(theme::panel_shapes(rect));
    if response.hovered() {
        painter.rect_filled(rect.shrink(2.0), 2.0, Color32::from_white_alpha(14));
    }
    let cap = Rect::from_center_size(rect.left_center() + vec2(30.0, 0.0), vec2(28.0, 28.0));
    theme::keycap(painter, cap, key);
    let at = pos2(cap.right() + 12.0, rect.center().y - words.size().y * 0.5);
    painter.galley(at, words, theme::GOLD);
    response
}

/// What the E key would do now.
fn interaction(world: &World) -> Option<String> {
    let talks = world.talk.as_ref().is_some_and(Conversation::is_open);
    if world.dead || world.trade.open.is_some() || talks {
        return None;
    }
    if let Some((_, loot)) = world.loot_in_reach() {
        return Some(format!("Pick up {}", loot.name));
    }
    match world.business().filter(|_| world.shop.is_none())? {
        Business::Talk(_, somebody) => Some(format!("Talk to {}", somebody.name)),
        Business::Use(object) => Some(format!("Use {}", object.name)),
    }
}

fn skill_buttons(ui: &mut Ui, world: &World, now: f64, actions: &mut Vec<Action>) {
    for (i, skill) in world.skills.0.iter().enumerate() {
        let Some(key) = skill.def.hotkey else {
            continue;
        };
        let no_mana = skill.readiness(world.stats.mana, now) == Readiness::NoMana;
        let glyph = match skill.def.effect {
            // From farther away than a blade reaches.
            SkillEffect::Damage if skill.def.range > 5.0 => Glyph::Bolt,
            SkillEffect::Blast => Glyph::Bolt,
            SkillEffect::Damage => Glyph::Strike,
            SkillEffect::AreaDamage => Glyph::Whirl,
            SkillEffect::Heal => Glyph::Heal,
        };
        let look = Look {
            glyph: Some(glyph),
            dim: world.dead || (skill.harms() && world.map.safe),
            cooldown: skill.remaining_fraction(now),
            seconds: skill.remaining(now),
            mana: Some((skill.def.mana_cost, world.stats.mana < skill.def.mana_cost)),
            missing: no_mana,
            ..Look::default()
        };
        let button = bar_button(ui, &key.to_string(), look);
        if button.clicked() {
            actions.push(Action::UseSkill(i));
        }
        let text = format!(
            "{}  ({} mana)\n{}",
            skill.def.name,
            skill.def.mana_cost,
            skill.description()
        );
        button.on_hover_text(text);
    }
}

fn potion_buttons(ui: &mut Ui, world: &World, now: f64, actions: &mut Vec<Action>) {
    for (key, potion, name) in [("5", Potion::Health, "health"), ("6", Potion::Mana, "mana")] {
        let found = world.inventory.potion(&world.data, potion);
        let count = found.map_or(0, |(_, count)| count);
        let (seconds, cooldown) = world.potion_wait(now);
        let look = Look {
            dim: world.dead || count == 0,
            cooldown: if count > 0 { cooldown } else { 0.0 },
            seconds: if count > 0 { seconds } else { 0.0 },
            count: Some(count),
            ..Look::default()
        };
        let template = found.map(|(item, _)| item.template);
        let template = template
            .or_else(|| crate::game::inventory::Inventory::usual_potion(&world.data, potion));
        let button = bar_button_with(ui, key, look, |painter, rect, opacity| {
            if let Some(template) = template {
                icons::item(painter, rect, &world.data, template, 1, opacity);
            }
        });
        if button.clicked() {
            actions.push(Action::UsePotion(potion));
        }
        let text = format!("Drink a potion to restore {name}. The merchant sells them.");
        button.on_hover_text(text);
    }
}

#[derive(Default)]
struct Look {
    glyph: Option<Glyph>,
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
    /// How many there are of it.
    count: Option<u32>,
}

fn bar_button(ui: &mut Ui, key: &str, look: Look) -> Response {
    let glyph = look.glyph;
    bar_button_with(ui, key, look, |painter, rect, opacity| {
        if let Some(glyph) = glyph {
            icons::glyph(painter, rect, glyph, opacity);
        }
    })
}

/// A button of the action bar: its picture, key and cost in the corners, and
/// the cooldown as a dark clock hand sweeping away. `picture` gets the place
/// and the opacity to draw with.
fn bar_button_with(
    ui: &mut Ui,
    key: &str,
    look: Look,
    picture: impl FnOnce(&Painter, Rect, f32),
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(SLOT, SLOT), Sense::click());
    let painter = ui.painter().with_clip_rect(rect);
    theme::slot(&painter, rect, response.hovered(), false);
    let faded = look.dim || look.missing;
    let opacity = if faded { 0.38 } else { 1.0 };
    let inside = rect.shrink(2.5);
    if let Some(glyph) = look.glyph {
        let tint = icons::glyph_tint(glyph).gamma_multiply(opacity);
        painter.add(theme::gradient(inside, Color32::TRANSPARENT, tint));
    }
    if look.active {
        let glow = Color32::from_rgba_unmultiplied(220, 60, 30, 90);
        painter.rect_filled(inside, 2.0, glow);
    }
    if look.missing {
        let cold = Color32::from_rgba_unmultiplied(40, 60, 140, 70);
        painter.rect_filled(inside, 2.0, cold);
    }
    picture(&painter, rect.shrink(9.0), opacity);
    if response.is_pointer_button_down_on() {
        painter.rect_filled(inside, 2.0, Color32::from_black_alpha(70));
    }
    if look.cooldown > 0.0 {
        sweep(&painter.with_clip_rect(inside), rect, look.cooldown);
    }
    let edge = match () {
        () if look.active => Stroke::new(2.5, Color32::from_rgb(255, 150, 90)),
        () if look.open => Stroke::new(2.0, theme::GOLD),
        () if response.hovered() => Stroke::new(1.5, theme::TRIM_LIGHT),
        () => Stroke::new(1.0, theme::TRIM),
    };
    painter.rect_stroke(rect.shrink(0.5), 4.0, edge, StrokeKind::Inside);

    let small = FontId::proportional(14.5);
    let at = rect.min + vec2(6.0, 3.0);
    theme::shadowed(
        &painter,
        at,
        Align2::LEFT_TOP,
        key,
        small.clone(),
        theme::GOLD,
    );
    if let Some((cost, missing)) = look.mana {
        let color = if missing {
            Color32::from_rgb(255, 120, 110)
        } else {
            Color32::from_rgb(140, 190, 255)
        };
        let at = pos2(rect.right() - 6.0, rect.top() + 3.0);
        let cost = cost.to_string();
        theme::shadowed(&painter, at, Align2::RIGHT_TOP, &cost, small.clone(), color);
    }
    if let Some(count) = look.count {
        let color = if count > 0 {
            Color32::WHITE
        } else {
            theme::MUTED
        };
        let at = rect.max - vec2(6.0, 3.0);
        let count = count.to_string();
        let font = FontId::proportional(16.0);
        theme::shadowed(&painter, at, Align2::RIGHT_BOTTOM, &count, font, color);
    }
    if look.seconds > 0.0 {
        let font = theme::display(ui.ctx(), 24.0);
        let text = format!("{:.1}", look.seconds);
        let at = rect.center();
        theme::shadowed(
            &painter,
            at,
            Align2::CENTER_CENTER,
            &text,
            font,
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

/// The panel `death`: there while the character is dead.
fn death_notice(ctx: &egui::Context, dead: bool, actions: &mut Vec<Action>) {
    if !dead {
        return;
    }
    let shade = Rect::from_min_max(Pos2::ZERO, ctx.content_rect().max);
    ctx.layer_painter(egui::LayerId::background()).rect_filled(
        shade,
        0.0,
        Color32::from_rgba_unmultiplied(60, 0, 0, 90),
    );
    let script: interface::script::Death = window::script(ctx, "death");
    let clicked = window::show(ctx, "death", &interface::Values::new(), |_, _| {});
    if script.respawn.clicked(&clicked) {
        actions.push(Action::Respawn);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing;

    /// Where the bar and the hint are in each of some frames.
    fn frames(ctx: &egui::Context, world: &World, count: usize) -> Vec<(Rect, Option<Rect>)> {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0));
        let layout = interface::hud::built_in().layout(screen);
        let place = Placed {
            reference: "action_bar".to_owned(),
            part: "action_bar".to_owned(),
            rect: layout.rect("action_bar").unwrap(),
            anchor: interface::Anchor::Bottom,
        };
        let frame = |_| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let status = Status {
                    dock: None,
                    ping: None,
                    fps: None,
                    quests: false,
                };
                action_bar(ui.ctx(), world, &status, &place, 1.0, &mut Vec::new());
            });
            output.textures_delta.clear();
            let area = |id: &str| ctx.memory(|m| m.area_rect(egui::Id::unique(id)));
            (area("actions").unwrap(), area("interaction"))
        };
        (0..count).map(frame).collect()
    }

    #[test]
    fn the_bar_stays_where_it_is_when_a_hint_comes_and_goes() {
        let ctx = egui::Context::default();
        let mut world = testing::world();
        let bar = frames(&ctx, &world, 3)[2].0;
        world.on_event(testing::loot(9, 1.0, true), 1.0);
        assert!(interaction(&world).is_some());
        for (now, hint) in frames(&ctx, &world, 3) {
            assert_eq!(now, bar);
            let hint = hint.unwrap();
            assert!(hint.bottom() < bar.top() && bar.top() - hint.bottom() < 20.0);
        }
        let without = testing::world();
        assert!(frames(&ctx, &without, 3).iter().all(|(now, _)| *now == bar));
    }
}
