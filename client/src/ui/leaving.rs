//! The countdown before the character leaves the world. It lies on a
//! transparent sheet over the whole window that keeps the mouse from the
//! world and from everything else on the screen.

use engine::egui::{self, vec2, Id, Rect, RichText, Sense, UiBuilder};

use super::{theme, Action};
use crate::game::Leaving;

/// From the middle of the window to the top of the notice: below the notice of
/// death, which may be there at the same time.
const OFFSET: egui::Vec2 = vec2(-40.0, 100.0);
const WIDTH: f32 = 300.0;

pub fn show(ctx: &egui::Context, leaving: Leaving, now: f64, actions: &mut Vec<Action>) {
    let window = ctx.content_rect();
    // Sheet and notice share one layer. As two, a click on the sheet would
    // bring it in front of the notice and make Cancel unreachable.
    egui::Area::new(Id::unique("leaving"))
        .order(egui::Order::Foreground)
        .fixed_pos(window.min)
        .movable(false)
        .show(ctx, |ui| {
            ctx.memory_mut(|m| m.set_modal_layer(ui.layer_id()));
            ui.allocate_rect(window, Sense::click_and_drag());
            let top = window.center() + OFFSET;
            let place = Rect::from_min_max(
                top - vec2(WIDTH, 0.0),
                egui::pos2(top.x + WIDTH, window.max.y),
            );
            ui.scope_builder(UiBuilder::new().max_rect(place), |ui| {
                ui.vertical_centered(|ui| {
                    theme::panel().show(ui, |ui| notice(ui, leaving, now, actions));
                });
            });
        });
}

fn notice(ui: &mut egui::Ui, leaving: Leaving, now: f64, actions: &mut Vec<Action>) {
    ui.set_width(WIDTH);
    ui.vertical_centered(|ui| {
        let title = match leaving {
            Leaving::Asked => "Leaving...".to_owned(),
            Leaving::Until(end) => format!("Leaving in {:.0} s", (end - now).ceil().max(0.0)),
        };
        ui.label(RichText::new(title).size(22.0).color(theme::GOLD));
        theme::note(ui, "Until then you can still be attacked.");
        if theme::main_button(ui, "Cancel (Esc)", true).clicked() {
            actions.push(Action::StayInWorld);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, Event, Pos2};

    const WINDOW: egui::Vec2 = vec2(900.0, 640.0);
    /// On the button of the window below.
    const BELOW: Pos2 = pos2(100.0, 100.0);

    /// A window with a button and a list, and the countdown above it.
    #[derive(Default)]
    struct Screen {
        ctx: egui::Context,
        time: f64,
        leaving: bool,
        clicks: usize,
        hovered: bool,
        scrolled: f32,
    }

    impl Screen {
        fn frame(&mut self, events: Vec<Event>) -> Vec<Action> {
            self.time += 0.016;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, WINDOW)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let mut actions = Vec::new();
            let ctx = self.ctx.clone();
            let mut output = ctx.run_ui(input, |ui| {
                let ctx = ui.ctx().clone();
                egui::Area::new(Id::unique("below"))
                    .fixed_pos(pos2(50.0, 50.0))
                    .show(&ctx, |ui| {
                        let button = ui.add_sized([200.0, 100.0], egui::Button::new("Below"));
                        self.clicks += usize::from(button.clicked());
                        self.hovered = button.hovered();
                        let list = egui::ScrollArea::vertical().max_height(100.0);
                        let list = list.show(ui, |ui| ui.allocate_space(vec2(200.0, 900.0)));
                        self.scrolled = list.state.unclamped_offset().y;
                    });
                if self.leaving {
                    show(&ctx, Leaving::Until(10.0), 0.0, &mut actions);
                }
            });
            output.textures_delta.clear();
            actions
        }

        fn click(&mut self, at: Pos2) -> Vec<Action> {
            let mut actions = self.frame(vec![Event::PointerMoved(at)]);
            for pressed in [true, false] {
                actions.extend(self.frame(vec![Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::default(),
                }]));
            }
            actions
        }

        fn wheel(&mut self) {
            self.frame(vec![Event::PointerMoved(pos2(100.0, 200.0))]);
            self.frame(vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -50.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::default(),
            }]);
            for _ in 0..20 {
                self.frame(vec![]);
            }
        }
    }

    #[test]
    fn only_cancel_can_be_clicked() {
        let mut screen = Screen::default();
        for _ in 0..3 {
            screen.frame(vec![]);
        }
        screen.click(BELOW);
        assert!(screen.clicks == 1 && screen.hovered, "without a countdown");

        screen.leaving = true;
        for _ in 0..3 {
            screen.frame(vec![]);
        }
        assert!(!screen.hovered, "no highlight");
        // Twice: the first click must not change what lies in front.
        for _ in 0..2 {
            assert_eq!(screen.click(BELOW), []);
        }
        screen.wheel();
        assert!(screen.clicks == 1 && !screen.hovered && screen.scrolled == 0.0);
        assert!(
            screen.ctx.egui_wants_pointer_input(),
            "the world gets nothing"
        );
        // Below the title and the note.
        let cancel = (WINDOW * 0.5).to_pos2() + OFFSET + vec2(0.0, 75.0);
        assert_eq!(screen.click(cancel), [Action::StayInWorld]);

        screen.leaving = false;
        for _ in 0..3 {
            screen.frame(vec![]);
        }
        screen.click(BELOW);
        screen.wheel();
        assert!(screen.clicks == 2 && screen.scrolled > 0.0, "free again");
    }
}
