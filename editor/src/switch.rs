//! The workspaces of the editor and the buttons that switch between them.

use engine::egui::{Context, Id, Ui};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shown {
    #[default]
    Interface,
    Effects,
    Stories,
}

impl Shown {
    /// As the buttons stand, from the right to the left.
    const FROM_THE_RIGHT: [Self; 3] = [Self::Stories, Self::Effects, Self::Interface];

    fn label(self) -> &'static str {
        match self {
            Self::Interface => "Interface",
            Self::Effects => "Effects",
            Self::Stories => "Stories",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Interface => "The screens of the interface",
            Self::Effects => "The effects of spells and blows, to look at",
            Self::Stories => "What persons say, and quests",
        }
    }
}

/// The buttons, for the bar at the top of every workspace: call it in a layout
/// that goes from the right to the left. [`take`] tells what was clicked.
pub fn buttons(ui: &mut Ui, now: Shown) {
    for shown in Shown::FROM_THE_RIGHT {
        let button = ui
            .selectable_label(shown == now, shown.label())
            .on_hover_text(shown.hint());
        if button.clicked() && shown != now {
            ui.ctx().data_mut(|d| d.insert_temp(id(), shown));
        }
    }
}

/// The workspace that was asked for since the last call.
pub fn take(ctx: &Context) -> Option<Shown> {
    ctx.data_mut(|d| d.remove_temp(id()))
}

fn id() -> Id {
    Id::unique("switch workspace")
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::egui::{self, pos2, vec2, Align, Event, Layout, Modifiers, PointerButton, Rect};

    /// What a click at this place asks for while `now` is shown.
    fn click(now: Shown, x: f32) -> Option<Shown> {
        let ctx = Context::default();
        let at = pos2(x, 10.0);
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for event in [Event::PointerMoved(at), button(true), button(false)] {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 20.0))),
                events: vec![event],
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| buttons(ui, now));
            });
            output.textures_delta.clear();
        }
        take(&ctx)
    }

    #[test]
    fn every_workspace_leads_to_the_two_others() {
        for now in Shown::FROM_THE_RIGHT {
            let mut found = Vec::new();
            for x in (0..400).step_by(8) {
                found.extend(click(now, x as f32));
            }
            found.dedup();
            let mut others = Shown::FROM_THE_RIGHT.to_vec();
            others.retain(|shown| *shown != now);
            others.reverse();
            assert_eq!(found, others, "from {now:?}");
        }
    }
}
