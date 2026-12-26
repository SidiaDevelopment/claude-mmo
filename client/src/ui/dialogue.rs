//! The window of a conversation: the panel `dialogue`.

use engine::egui::{
    self, vec2, Align2, Color32, FontId, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui,
};
use interface::Values;

use super::{theme, window, Action};
use crate::game::World;

const LINE: f32 = 21.0;
const ANSWER: f32 = 18.0;
/// The least height of an answer: four fit into the panel.
const ROW: f32 = 37.0;
const GAP: f32 = 4.0;
/// Room for the bar of what is longer than the window.
const BAR: f32 = 14.0;
/// So many answers have a key of their own.
pub const KEYS: usize = 9;

pub fn show(ctx: &egui::Context, world: &World, actions: &mut Vec<Action>) {
    let Some(talk) = world.talk.as_ref().filter(|talk| talk.is_open()) else {
        return;
    };
    let (name, line) = match &talk.line {
        Some((name, line)) => (name.as_deref().unwrap_or_default(), Some(line.as_str())),
        // What to talk about is asked by the game.
        None => (talk.name.as_str(), None),
    };
    let choosing = !talk.options.is_empty();
    let values = Values::new()
        .text("talk.name", name)
        .flag("talk.listening", !choosing)
        .flag("talk.choosing", choosing)
        .flag("talk.ready", !talk.waiting);
    let clicked = window::show(ctx, "dialogue", &values, |ui, part| {
        match part.part.as_str() {
            "line" => {
                let told = talk.line.as_ref().is_some_and(|(name, _)| name.is_none());
                let words =
                    RichText::new(line.unwrap_or("What do you want to talk about?")).size(LINE);
                let words = match line {
                    Some(_) if !told => words,
                    // Nobody says it.
                    _ => words.italics().color(theme::MUTED),
                };
                scroll(ui, ("line", world.answers), |ui| {
                    ui.add(egui::Label::new(words).wrap());
                });
            }
            "answers" => scroll(ui, ("answers", world.answers), |ui| {
                ui.spacing_mut().item_spacing.y = GAP;
                for (i, option) in talk.options.iter().enumerate() {
                    if answer(ui, i, option, talk.can_choose()) {
                        actions.extend(u8::try_from(i).map(Action::TalkChoose));
                    }
                }
            }),
            _ => {}
        }
    });
    let script: interface::script::Dialogue = window::script(ctx, "dialogue");
    if script.go_on.clicked(&clicked) {
        actions.push(Action::TalkOn);
    }
    if script.leave.clicked(&clicked) {
        actions.push(Action::TalkLeave);
    }
}

/// `id`: what is new begins at its top.
fn scroll(ui: &mut Ui, id: (&str, u32), add: impl FnOnce(&mut Ui)) {
    // That there is more must be seen without the mouse over it.
    ui.spacing_mut().scroll.dormant_handle_opacity = 0.7;
    let height = ui.available_height();
    ScrollArea::vertical()
        .id_salt(id)
        .max_height(height)
        .min_scrolled_height(height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_max_width(ui.available_width() - BAR);
            add(ui);
        });
}

/// A row to click, with its key at the left. True if it was clicked.
fn answer(ui: &mut Ui, index: usize, text: &str, works: bool) -> bool {
    let left = 44.0;
    let width = ui.available_width();
    let font = FontId::proportional(ANSWER);
    let words = ui
        .painter()
        .layout(text.to_owned(), font, theme::TEXT, width - left - 12.0);
    let height = (words.size().y + 14.0).max(ROW);
    let sense = if works {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), sense);
    let (lit, down) = (
        works && response.hovered(),
        response.is_pointer_button_down_on(),
    );
    let widgets = &ui.visuals().widgets;
    let look = match () {
        () if works && down => widgets.active,
        () if lit => widgets.hovered,
        () => widgets.inactive,
    };
    let mut painter = ui.painter().clone();
    if !works {
        painter.set_opacity(0.45);
    }
    painter.rect_filled(rect, 3.0, look.weak_bg_fill);
    let edge = Stroke::new(1.0, look.bg_stroke.color);
    painter.rect_stroke(rect, 3.0, edge, StrokeKind::Inside);
    if index < KEYS {
        let middle = rect.left_center() + vec2(left * 0.5, 0.0);
        let cap = Rect::from_center_size(middle, vec2(26.0, 26.0));
        theme::keycap(&painter, cap, &(index + 1).to_string());
    } else {
        let middle = rect.left_center() + vec2(left * 0.5, 0.0);
        let font = FontId::proportional(ANSWER);
        painter.text(
            middle,
            Align2::CENTER_CENTER,
            "\u{2022}",
            font,
            theme::MUTED,
        );
    }
    let at = rect.left_top() + vec2(left, (height - words.size().y) * 0.5);
    let color = if lit { Color32::WHITE } else { theme::TEXT };
    painter.galley_with_override_text_color(at, words, color);
    response.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing::{merchant, world_on};
    use engine::egui::{pos2, Event, PointerButton, Pos2, RawInput};
    use protocol::{EntityId, GameEvent, TalkSpeaker};

    /// Moves to a place and clicks there. What it asks for.
    fn click(world: &World, at: impl Fn(&egui::Context) -> Pos2) -> Vec<Action> {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut actions = Vec::new();
        let mut time = 0.0;
        let mut frame = |events: Vec<Event>| {
            time += 0.02;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(2560.0, 1440.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| show(ui.ctx(), world, &mut actions));
            output.textures_delta.clear();
            at(&ctx)
        };
        frame(Vec::new());
        let pos = frame(Vec::new());
        frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        actions
    }

    fn middle(reference: &'static str) -> impl Fn(&egui::Context) -> Pos2 {
        move |ctx| window::rect(ctx, "dialogue", reference).center()
    }

    #[test]
    fn everything_can_be_clicked() {
        let mut world = world_on("town");
        world.on_event(merchant(5, 2.0), 0.0);
        world.talk_to(EntityId(5), 0.0);
        let go_on = "window/go_on";
        assert!(click(&world, middle(go_on)).is_empty(), "nobody has spoken");
        let line = GameEvent::TalkLine {
            speaker: TalkSpeaker::Entity(EntityId(5)),
            text: "Good day!".into(),
        };
        world.on_event(line, 0.0);
        assert_eq!(click(&world, middle(go_on)), [Action::TalkOn]);
        assert_eq!(click(&world, middle("window/leave")), [Action::TalkLeave]);

        let options = (0..32).map(|i| format!("Answer {i}")).collect();
        world.on_event(GameEvent::TalkOptions { options }, 0.0);
        let row = |n: f32| {
            move |ctx: &egui::Context| {
                let list = window::rect(ctx, "dialogue", "window/answers");
                pos2(list.center().x, list.top() + (ROW + GAP) * n + ROW * 0.5)
            }
        };
        assert_eq!(click(&world, row(2.0)), [Action::TalkChoose(2)]);
        assert!(world.choose(2));
        assert!(click(&world, row(1.0)).is_empty(), "once");
    }
}
