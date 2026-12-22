//! The key bindings and what there is to do: the panel `help`.

use engine::egui;
use interface::Values;

use super::{window, Action, Dock};

/// `logout`: seconds that leaving takes.
pub fn show(ctx: &egui::Context, logout: u8, actions: &mut Vec<Action>) {
    let values = Values::new().text("logout.seconds", logout);
    for action in window::show(ctx, "help", &values, |_, _| {}) {
        match action.as_str() {
            "close" => actions.push(Action::Toggle(Dock::Help)),
            other => window::unknown("help", other),
        }
    }
}
