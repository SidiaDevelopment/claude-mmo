//! The quest log: the panel `quests`.

use engine::egui::{self, vec2, Color32, RichText, ScrollArea, Sense, Ui};
use interface::Values;
use protocol::QuestPhase;

use super::{theme, window, Action, Dock};
use crate::game::quests::{clock, ObjectiveView, QuestView};
use crate::game::World;

const NAME: f32 = 20.0;

pub fn show(ctx: &egui::Context, world: &World, actions: &mut Vec<Action>) {
    let clicked = window::show(ctx, "quests", &Values::new(), |ui, part| {
        if part.part == "list" {
            ui.spacing_mut().scroll.dormant_handle_opacity = 0.7;
            let height = ui.available_height();
            ScrollArea::vertical()
                .max_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| list(ui, world));
        }
    });
    let script: interface::script::Quests = window::script(ctx, "quests");
    if script.close.clicked(&clicked) {
        actions.push(Action::Toggle(Dock::Quests));
    }
}

fn list(ui: &mut Ui, world: &World) {
    // Beside the bar of a long list.
    ui.set_width(ui.available_width() - 14.0);
    let views = |active| {
        let ids = world.quests_sorted(active).into_iter();
        ids.filter_map(|id| world.quest(id)).collect::<Vec<_>>()
    };
    let (active, over) = (views(true), views(false));
    if active.is_empty() {
        theme::note(
            ui,
            "You have no quest now. Whoever has a golden diamond above their head \
             has one for you.",
        );
    }
    for (i, quest) in active.iter().enumerate() {
        if i > 0 {
            ui.add_space(4.0);
            ui.separator();
        }
        show_active(ui, quest);
    }
    if over.is_empty() {
        return;
    }
    ui.add_space(4.0);
    ui.separator();
    let title = RichText::new(format!("Finished ({})", over.len()));
    let title = title.size(theme::BODY).color(theme::TRIM_LIGHT);
    egui::CollapsingHeader::new(title)
        .id_salt("finished quests")
        .show(ui, |ui| {
            for quest in &over {
                show_over(ui, quest);
            }
        });
}

fn show_active(ui: &mut Ui, quest: &QuestView) {
    let font = theme::display(ui.ctx(), NAME);
    let name = RichText::new(&quest.name).font(font).color(theme::GOLD);
    ui.add(egui::Label::new(name).wrap());
    if !quest.line.is_empty() {
        let line = RichText::new(&quest.line).size(theme::SMALL);
        ui.add(egui::Label::new(line).wrap());
    }
    if !quest.summary.is_empty() {
        theme::note(ui, &quest.summary);
    }
    if !quest.text.is_empty() {
        let text = RichText::new(&quest.text).size(17.0);
        ui.add(egui::Label::new(text).wrap());
    }
    for objective in &quest.objectives {
        show_objective(ui, objective);
    }
    if let Some(left) = quest.time_left {
        let text = RichText::new(format!("Time left: {}", clock(left)));
        ui.label(text.size(17.0).color(time_color(left)));
    }
}

/// A box that is ticked once it is done, and what it is.
fn show_objective(ui: &mut Ui, objective: &ObjectiveView) {
    let color = objective_color(objective);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
        theme::tick_box(ui.painter(), rect.shrink(1.5), objective.is_met(), color);
        let text = RichText::new(objective.label()).size(17.0).color(color);
        ui.add(egui::Label::new(text).wrap());
    });
}

pub fn objective_color(objective: &ObjectiveView) -> Color32 {
    if objective.is_met() {
        theme::GAIN
    } else {
        theme::TEXT
    }
}

/// The last moments are alarming.
pub fn time_color(left: u32) -> Color32 {
    if left <= 20 {
        theme::PROBLEM
    } else {
        theme::GOLD
    }
}

fn show_over(ui: &mut Ui, quest: &QuestView) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(&quest.name).size(17.0));
        let (word, color) = match quest.phase {
            QuestPhase::Failed => ("Failed", theme::PROBLEM),
            _ => ("Completed", theme::GAIN),
        };
        theme::right(ui, |ui| {
            ui.label(RichText::new(word).size(theme::SMALL).color(color));
        });
    });
}
