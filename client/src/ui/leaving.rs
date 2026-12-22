//! The countdown before the character leaves the world, in front of a sheet
//! that keeps the mouse from everything else.

use engine::egui::{self, vec2, Rect, RichText, UiBuilder};

use super::{theme, Action};
use crate::game::{Destination, Leaving};

/// From the middle of the window to the top of the notice: below the notice of
/// death, which may be there at the same time.
const OFFSET: egui::Vec2 = vec2(-40.0, 100.0);
const WIDTH: f32 = 300.0;

/// `stays`: seconds that a character without a client stays in the world.
pub fn show(ctx: &egui::Context, leaving: Leaving, stays: u8, now: f64, actions: &mut Vec<Action>) {
    theme::sheet(ctx, "leaving", theme::SHADE, |ui, window| {
        let top = window.center() + OFFSET;
        let place = Rect::from_min_max(
            top - vec2(WIDTH, 0.0),
            egui::pos2(top.x + WIDTH, window.max.y),
        );
        ui.scope_builder(UiBuilder::new().max_rect(place), |ui| {
            ui.vertical_centered(|ui| {
                theme::panel().show(ui, |ui| notice(ui, leaving, stays, now, actions));
            });
        });
    });
}

fn title(leaving: Leaving, now: f64) -> String {
    let what = match leaving.to {
        Destination::Login => "Logging out",
        Destination::Characters => "To character selection",
        Destination::Desktop => "Quitting",
    };
    match leaving.until {
        None => format!("{what}..."),
        Some(end) => format!("{what} in {:.0} s", (end - now).ceil().max(0.0)),
    }
}

fn notice(ui: &mut egui::Ui, leaving: Leaving, stays: u8, now: f64, actions: &mut Vec<Action>) {
    ui.set_width(WIDTH);
    ui.vertical_centered(|ui| {
        let title = RichText::new(title(leaving, now)).size(22.0);
        ui.label(title.color(theme::GOLD));
        theme::note(ui, "Until then you can still be attacked.");
        if theme::main_button(ui, "Cancel (Esc)", true).clicked() {
            actions.push(Action::StayInWorld);
        }
        if leaving.to == Destination::Desktop {
            let button = egui::Button::new("Quit now").min_size(vec2(120.0, 32.0));
            if ui.add(button).clicked() {
                actions.push(Action::QuitNow);
            }
            let warning = format!(
                "Quit now closes the game at once, but your character stays in the world \
                 for {stays} seconds."
            );
            theme::note(ui, &warning);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, Event, Id, Pos2};

    const WINDOW: egui::Vec2 = vec2(900.0, 640.0);
    /// On the button of the window below.
    const BELOW: Pos2 = pos2(100.0, 100.0);

    /// A window with a button and a list, and the countdown above it.
    #[derive(Default)]
    struct Screen {
        ctx: egui::Context,
        time: f64,
        leaving: Option<Destination>,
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
                if let Some(to) = self.leaving {
                    let until = Some(10.0);
                    show(&ctx, Leaving { to, until }, 5, 0.0, &mut actions);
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

        screen.leaving = Some(Destination::Characters);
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

        screen.leaving = None;
        for _ in 0..3 {
            screen.frame(vec![]);
        }
        screen.click(BELOW);
        screen.wheel();
        assert!(screen.clicks == 2 && screen.scrolled > 0.0, "free again");
    }

    /// What the buttons of the notice do, from top to bottom.
    fn buttons(to: Destination) -> Vec<Action> {
        let mut screen = Screen {
            leaving: Some(to),
            ..Screen::default()
        };
        for _ in 0..3 {
            screen.frame(vec![]);
        }
        let top = (WINDOW * 0.5).to_pos2() + OFFSET;
        let mut found = Vec::new();
        for y in (0..220).step_by(8) {
            found.extend(screen.click(top + vec2(0.0, y as f32)));
        }
        found.dedup();
        found
    }

    #[test]
    fn only_quitting_can_be_done_at_once() {
        for to in [Destination::Login, Destination::Characters] {
            assert_eq!(buttons(to), [Action::StayInWorld]);
        }
        assert_eq!(
            buttons(Destination::Desktop),
            [Action::StayInWorld, Action::QuitNow]
        );
    }

    #[test]
    fn the_title_says_where_to() {
        let at = |to, until| title(Leaving { to, until }, 5.5);
        assert_eq!(at(Destination::Login, Some(10.0)), "Logging out in 5 s");
        assert_eq!(
            at(Destination::Characters, Some(6.0)),
            "To character selection in 1 s"
        );
        assert_eq!(at(Destination::Desktop, Some(5.0)), "Quitting in 0 s");
        assert_eq!(at(Destination::Desktop, None), "Quitting...");
    }
}
