//! The key bindings and what there is to do: the panel `help`.

use engine::egui;
use interface::Values;

use super::{window, Action, Dock};

/// `logout`: seconds that leaving takes.
pub fn show(ctx: &egui::Context, logout: u8, actions: &mut Vec<Action>) {
    let values = Values::new().text("logout.seconds", logout);
    let script: interface::script::Help = window::script(ctx, "help");
    let clicked = window::show(ctx, "help", &values, |_, _| {});
    if script.close.clicked(&clicked) {
        actions.push(Action::Toggle(Dock::Help));
    }
}
