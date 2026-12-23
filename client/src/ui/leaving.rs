//! The countdown before the character leaves the world, in front of a sheet
//! that keeps the mouse from everything else.

use engine::egui;
use interface::Values;

use super::{theme, window, Action};
use crate::game::{Destination, Leaving};

/// The panel `leaving`. `stays`: seconds that a character without a client
/// stays in the world.
pub fn show(ctx: &egui::Context, leaving: Leaving, stays: u8, now: f64, actions: &mut Vec<Action>) {
    // Which button is which, and where the title is, the panel says.
    let script: interface::script::Leaving = window::script(ctx, "leaving");
    let values = Values::new()
        .put(&script.title, title(leaving, now))
        .flag("leaving.quitting", leaving.to == Destination::Desktop)
        .text("stays.seconds", stays);
    let sheet = window::sheet(ctx, "leaving", theme::SHADE, &values, |_, _| {});
    if script.cancel.clicked(&sheet.clicked) {
        actions.push(Action::StayInWorld);
    }
    if script.quit_now.clicked(&sheet.clicked) {
        actions.push(Action::QuitNow);
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2, Event, Id, Pos2, Rect};

    /// On the button of the window below.
    const BELOW: Pos2 = pos2(100.0, 100.0);

    /// A window with a button and a list, and the countdown above it.
    struct Screen {
        window: egui::Vec2,
        ctx: egui::Context,
        time: f64,
        leaving: Option<Destination>,
        clicks: usize,
        hovered: bool,
        scrolled: f32,
    }

    impl Screen {
        fn new(leaving: Option<Destination>) -> Self {
            let mut screen = Self {
                window: vec2(900.0, 640.0),
                ctx: egui::Context::default(),
                time: 0.0,
                leaving,
                clicks: 0,
                hovered: false,
                scrolled: 0.0,
            };
            screen.settle();
            screen
        }

        /// New windows need some frames to find their place.
        fn settle(&mut self) {
            for _ in 0..3 {
                self.frame(vec![]);
            }
        }

        /// Where the notice is.
        fn notice(&self) -> Rect {
            window::rect(&self.ctx, "leaving", "notice")
        }

        fn frame(&mut self, events: Vec<Event>) -> Vec<Action> {
            self.time += 0.016;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.window)),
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
        let mut screen = Screen::new(None);
        screen.click(BELOW);
        assert!(screen.clicks == 1 && screen.hovered, "without a countdown");

        screen.leaving = Some(Destination::Characters);
        screen.settle();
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
        // The last thing in the notice.
        let cancel = window::rect(&screen.ctx, "leaving", "notice/cancel").center();
        assert_eq!(screen.click(cancel), [Action::StayInWorld]);

        screen.leaving = None;
        screen.settle();
        screen.click(BELOW);
        screen.wheel();
        assert!(screen.clicks == 2 && screen.scrolled > 0.0, "free again");
    }

    /// What the buttons of the notice do, from top to bottom.
    fn buttons(to: Destination) -> Vec<Action> {
        let mut screen = Screen::new(Some(to));
        let mut at = screen.notice().center_top();
        let mut found = Vec::new();
        // The part for quitting hangs below the notice.
        while at.y < screen.notice().bottom() + 130.0 {
            found.extend(screen.click(at));
            at.y += 8.0;
        }
        found.dedup();
        found
    }

    #[test]
    fn the_notice_is_in_the_middle_of_every_window() {
        for to in [Destination::Characters, Destination::Desktop] {
            let mut screen = Screen::new(Some(to));
            for window in [
                vec2(1280.0, 720.0),
                vec2(1920.0, 1080.0),
                vec2(641.0, 403.0),
            ] {
                screen.window = window;
                screen.settle();
                let off = screen.notice().center() - (window * 0.5).to_pos2();
                assert!(off.abs().max_elem() <= 0.5, "{window}: {off}");
            }
        }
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
