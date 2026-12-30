//! The chat window: lines of all channels, a row of buttons that choose where
//! the next line goes, and the text field.

use std::collections::HashMap;

use engine::egui::{self, Align2, Color32, Key, RichText, ScrollArea, TextEdit, Ui};
use protocol::{ChatChannel, ChatScope, MAX_CHAT_LEN};

use super::{theme, Action};
use crate::client::whisper_to;
use crate::social::chat::{Kind, Line, COMMANDS};
use crate::social::{scope_label, Social};

pub const WIDTH: f32 = 480.0;
const LINES_HEIGHT: f32 = 176.0;
/// From the bottom of the window to the top of the chat.
pub const HEIGHT: f32 = 298.0;

#[derive(Default)]
pub struct ChatWindow {
    input: String,
    /// The text field gets the keyboard in the next frame.
    focus: bool,
    heights: Heights,
}

/// Of the lines, by their number and time: those out of sight are only left space for.
type Heights = HashMap<(u64, u64), f32>;

impl ChatWindow {
    pub fn focus(&mut self) {
        self.focus = true;
    }

    pub fn show(&mut self, ctx: &egui::Context, social: &Social, actions: &mut Vec<Action>) {
        egui::Area::new(egui::Id::unique("chat"))
            .anchor(Align2::LEFT_BOTTOM, [theme::EDGE_GAP, bottom(ctx)])
            .show(ctx, |ui| {
                theme::panel()
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(WIDTH);
                        ui.spacing_mut().item_spacing.y = 6.0;
                        lines(ui, social, &mut self.heights, actions);
                        channels(ui, social, actions);
                        self.field(ui, social, actions);
                    });
            });
    }

    fn field(&mut self, ui: &mut Ui, social: &Social, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            let to = match social.channel.get() {
                ChatChannel::Global => "To everyone".to_owned(),
                ChatChannel::Map => "To this map".to_owned(),
                ChatChannel::Party => "To your party".to_owned(),
                ChatChannel::Guild => "To your guild".to_owned(),
                ChatChannel::Whisper { to } => format!("To {to}"),
            };
            let field = TextEdit::singleline(&mut self.input)
                .id_salt("chat")
                .hint_text(format!("{to}: press Enter to write"))
                .char_limit(MAX_CHAT_LEN)
                .desired_width(WIDTH - 96.0);
            let response = ui.add(field).on_hover_text(COMMANDS);
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let send = ui.button("Send").clicked();
            if (enter || send) && !self.input.trim().is_empty() {
                actions.push(Action::Say(std::mem::take(&mut self.input)));
            }
            // After the field, or it would see the same Enter key.
            if std::mem::take(&mut self.focus) {
                response.request_focus();
            }
        });
    }
}

/// Where the window's lower edge is: above the action bar if that needs the
/// whole width.
pub fn bottom(ctx: &egui::Context) -> f32 {
    if ctx.content_rect().width() < 1780.0 {
        -(super::hud::ACTION_BAR_HEIGHT + 8.0)
    } else {
        -theme::EDGE_GAP
    }
}

fn channels(ui: &mut Ui, social: &Social, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.spacing_mut().button_padding = egui::vec2(11.0, 3.0);
        ui.spacing_mut().interact_size.y = 26.0;
        let current = social.channel.get();
        let choices = [
            ("Global", ChatChannel::Global, true, ""),
            ("Map", ChatChannel::Map, true, ""),
            (
                "Party",
                ChatChannel::Party,
                social.state.party.is_some(),
                "You are not in a party.",
            ),
            (
                "Guild",
                ChatChannel::Guild,
                social.state.guild.is_some(),
                "You are not in a guild.",
            ),
        ];
        for (name, channel, possible, why_not) in choices {
            let color = channel_color(&channel);
            let text = RichText::new(name).size(theme::SMALL).color(color);
            let button = egui::Button::selectable(current == channel, text);
            let response = ui.add_enabled(possible, button);
            if response.clicked() {
                actions.push(Action::SetChannel(channel));
            }
            response.on_disabled_hover_text(why_not);
        }
        let whispering = matches!(current, ChatChannel::Whisper { .. });
        let last = match &current {
            ChatChannel::Whisper { to } => Some(to.as_str()),
            _ => social.chat.last_whisper(),
        };
        let text = RichText::new("Whisper").size(theme::SMALL).color(WHISPER);
        let button = egui::Button::selectable(whispering, text);
        let response = ui.add_enabled(last.is_some(), button);
        if let (true, Some(to)) = (response.clicked(), last) {
            actions.push(whisper_to(to));
        }
        let hint = "To whisper, click a name in the chat or write /w NAME and your message.";
        response.on_disabled_hover_text(hint);
    });
}

fn lines(ui: &mut Ui, social: &Social, heights: &mut Heights, actions: &mut Vec<Action>) {
    ScrollArea::vertical()
        .max_height(LINES_HEIGHT)
        .min_scrolled_height(LINES_HEIGHT)
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            if social.chat.lines().next().is_none() {
                theme::note(ui, "Nobody has said anything yet.");
            }
            let first = social.chat.total - social.chat.lines().count() as u64;
            heights.retain(|(number, _), _| *number >= first);
            for (number, line) in (first..).zip(social.chat.lines()) {
                let id = (number, line.time.to_bits());
                let top = ui.cursor().top();
                let seen = ui.clip_rect().y_range().expand(20.0);
                match heights.get(&id) {
                    Some(height) if top + height < seen.min || top > seen.max => {
                        ui.allocate_space(egui::vec2(1.0, *height));
                    }
                    _ => {
                        let shown = ui.push_id(id, |ui| show_line(ui, social, line, actions));
                        heights.insert(id, shown.response.rect.height());
                    }
                }
            }
        });
}

fn show_line(ui: &mut Ui, social: &Social, line: &Line, actions: &mut Vec<Action>) {
    let (color, prefix) = match &line.kind {
        Kind::Notice => (NOTICE, String::new()),
        Kind::Message(scope) => (scope_color(scope), format!("[{}] ", scope_label(scope))),
    };
    let from = match &line.kind {
        // Its label says to whom.
        Kind::Message(ChatScope::WhisperTo { .. }) | Kind::Notice => None,
        Kind::Message(_) => line.from.as_deref(),
    };
    let text = match from {
        Some(from) => format!("{prefix}{from}: {}", line.text),
        None => format!("{prefix}{}", line.text),
    };
    let label = egui::Label::new(RichText::new(text).size(16.5).color(color)).wrap();
    let other = line
        .from
        .as_deref()
        .filter(|name| !name.eq_ignore_ascii_case(social.me()));
    let Some(other) = other else {
        ui.add(label);
        return;
    };
    let response = ui.add(label.sense(egui::Sense::click()));
    if response.clicked() {
        actions.push(whisper_to(other));
    }
    response.on_hover_text(format!("Click to whisper to {other}"));
}

const NOTICE: Color32 = Color32::from_rgb(190, 184, 168);
const WHISPER: Color32 = Color32::from_rgb(240, 150, 230);

fn channel_color(channel: &ChatChannel) -> Color32 {
    match channel {
        ChatChannel::Global => Color32::from_rgb(255, 214, 140),
        ChatChannel::Map => Color32::from_rgb(236, 236, 236),
        ChatChannel::Party => Color32::from_rgb(130, 200, 255),
        ChatChannel::Guild => Color32::from_rgb(140, 232, 140),
        ChatChannel::Whisper { .. } => WHISPER,
    }
}

fn scope_color(scope: &ChatScope) -> Color32 {
    match scope {
        ChatScope::Global => channel_color(&ChatChannel::Global),
        ChatScope::Map => channel_color(&ChatChannel::Map),
        ChatScope::Party => channel_color(&ChatChannel::Party),
        ChatScope::Guild => channel_color(&ChatChannel::Guild),
        ChatScope::Whisper | ChatScope::WhisperTo { .. } => WHISPER,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The texts that are laid out in a frame, without those that are not in view.
    fn frame(ctx: &egui::Context, chat: &mut ChatWindow, social: &Social) -> Vec<String> {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1080.0));
        let input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| chat.show(ui.ctx(), social, &mut Vec::new()));
        output.textures_delta.clear();
        let texts = output.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        });
        texts.filter(|text| text.contains("line")).collect()
    }

    #[test]
    fn the_newest_lines_are_shown_and_none_is_laid_out_that_is_not() {
        let ctx = egui::Context::default();
        let (mut chat, mut social) = (ChatWindow::default(), Social::default());
        for i in 0..150 {
            // Some of them need more than one row.
            let text = format!("line {i} {}", "and more ".repeat(i % 7 * 3));
            social.chat.message(ChatScope::Map, "Mira", &text, i as f64);
        }
        for _ in 0..4 {
            frame(&ctx, &mut chat, &social);
        }
        let all: f32 = chat.heights.values().sum();
        for i in 150..260 {
            let text = format!("line {i}");
            social.chat.message(ChatScope::Map, "Mira", &text, i as f64);
            frame(&ctx, &mut chat, &social);
            let shown = frame(&ctx, &mut chat, &social);
            assert!(shown.last().unwrap().ends_with(&text), "{shown:?}");
            assert!((4..20).contains(&shown.len()), "{shown:?}");
        }
        assert!(all > 150.0 * 15.0);
        assert_eq!(chat.heights.len(), 200, "old ones are forgotten");
    }
}
