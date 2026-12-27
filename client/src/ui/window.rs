//! Shows the windows that are panels: screens in files of their own under
//! `assets/ui/panels`, made in the editor. A panel is read when it is first
//! shown and forgotten once a frame goes by without it.
//!
//! The panel has the frame, the fixed words and the buttons of a window. What
//! changes with the game (lists, items, fields to type in) is a part that the
//! `body` given here draws into the place the panel has for it.

use std::sync::{Arc, Mutex, PoisonError};

use engine::egui::{self, Color32, Rect, Sense, Ui};
use interface::{Library, Placed, Screen, Show, Source};

fn library(ctx: &egui::Context) -> Arc<Mutex<Library>> {
    let id = egui::Id::unique("panels");
    ctx.data_mut(|data| {
        data.get_temp_mut_or_insert_with(id, || Arc::new(Mutex::new(Library::located())))
            .clone()
    })
}

/// Reads the styles again if the editor has saved them.
fn styles(ctx: &egui::Context) {
    if let Some(problem) = interface::style::refresh(ctx) {
        tracing::warn!(problem, "cannot use the styles");
    }
}

/// Forgets the panels that are no longer shown. Once a frame is enough.
pub fn sweep(ctx: &egui::Context) {
    styles(ctx);
    let library = library(ctx);
    let mut library = library.lock().unwrap_or_else(PoisonError::into_inner);
    library.sweep(ctx.cumulative_frame_nr());
}

/// The panel as it is now, for this frame.
fn screen(ctx: &egui::Context, name: &str) -> Option<Screen> {
    styles(ctx);
    let library = library(ctx);
    let mut library = library.lock().unwrap_or_else(PoisonError::into_inner);
    let frame = ctx.cumulative_frame_nr();
    library.sweep(frame);
    let screen = library.open(name, frame).cloned();
    if screen.is_none() {
        tracing::warn!(panel = name, "the game has no such panel");
    }
    if let Some(problem) = library.news(name) {
        tracing::warn!(panel = name, %problem, "something is wrong with the panel");
    }
    screen
}

/// The script of a panel with the elements in its slots, as the panel is
/// now. Without the script on the panel its slots are empty: nothing is
/// clicked and nothing is shown.
pub fn script<S: interface::script::Bound + Default>(ctx: &egui::Context, name: &str) -> S {
    let found = screen(ctx, name).and_then(|screen| S::of(&screen));
    if found.is_none() {
        tracing::warn!(
            panel = name,
            script = S::SCRIPT.name,
            "the panel lacks its script"
        );
    }
    found.unwrap_or_default()
}

/// Shows a panel as a window. Returns the buttons that were clicked, for the
/// script of the panel to ask.
pub fn show(
    ctx: &egui::Context,
    name: &str,
    source: &dyn Source,
    body: impl FnMut(&mut Ui, &Placed),
) -> Vec<String> {
    show_at(ctx, name, source, Show::default(), body)
}

/// As [`show`], but moved, in another layer, or as one of several.
pub fn show_at(
    ctx: &egui::Context,
    name: &str,
    source: &dyn Source,
    how: Show,
    mut body: impl FnMut(&mut Ui, &Placed),
) -> Vec<String> {
    let Some(screen) = screen(ctx, name) else {
        return Vec::new();
    };
    heard(
        name,
        interface::live_with(ctx, &screen, source, how, &mut body),
    )
}

/// What came of a [`sheet`].
pub struct Sheet {
    /// The buttons that were clicked, for the script of the panel.
    pub clicked: Vec<String>,
    /// A click beside the panel.
    pub missed: bool,
}

/// Shows a panel on a sheet over the whole window, which keeps the mouse
/// from the world and from everything else on the screen.
pub fn sheet(
    ctx: &egui::Context,
    name: &str,
    fill: Color32,
    source: &dyn Source,
    mut body: impl FnMut(&mut Ui, &Placed),
) -> Sheet {
    let mut sheet = Sheet {
        clicked: Vec::new(),
        missed: false,
    };
    let Some(screen) = screen(ctx, name) else {
        return sheet;
    };
    let window = ctx.content_rect();
    egui::Area::new(egui::Id::unique(("sheet", name)))
        .order(egui::Order::Foreground)
        .fixed_pos(window.min)
        .movable(false)
        .show(ctx, |ui| {
            ctx.memory_mut(|m| m.set_modal_layer(ui.layer_id()));
            let behind = ui.allocate_rect(window, Sense::click_and_drag());
            ui.painter().rect_filled(window, 0.0, fill);
            let drawn = interface::live_in(ui, &screen, window, source, &mut body);
            sheet.clicked = heard(name, drawn);
            sheet.missed = behind.clicked();
        });
    sheet
}

/// Where an element of a panel is in the window.
#[cfg(test)]
pub fn rect(ctx: &egui::Context, name: &str, reference: &str) -> Rect {
    let screen = screen(ctx, name).expect("the panel exists");
    let layout = screen.layout(ctx.content_rect());
    layout.rect(reference).expect("the element exists")
}

#[cfg(not(test))]
const _: fn(Rect) = |_| {};

/// The buttons that were clicked. Panels have no actions by name: a button
/// with one is not heard by anything.
fn heard(panel: &str, drawn: interface::Drawn) -> Vec<String> {
    for action in &drawn.actions {
        tracing::warn!(panel, action, "the panel asks for an unknown action");
    }
    drawn.clicked
}
