use crate::Input;

/// Who owns the mouse and the keyboard during a frame: the UI or the game.
///
/// egui's own `egui_wants_pointer_input` is not used because it turns false
/// while a button is down over an inactive part of a window, which would let
/// that click through into the world.
#[derive(Debug, Default)]
pub(crate) struct UiFocus {
    pub pointer: bool,
    pub keyboard: bool,
}

impl UiFocus {
    /// Call after `begin_pass`, when egui knows the new pointer position and
    /// still has the window layout of the previous frame.
    pub fn update(&mut self, egui: &egui::Context, input: &Input, cursor_captured: bool) {
        // Without a root `Ui` egui reports the whole window as UI. Creating it
        // makes egui remember which part panels leave free for the world.
        egui.root_ui(|_| {});
        // A press decides the owner until all buttons are up again. The frame
        // of the release still belongs to that owner.
        if !input.mouse_drag_continues() {
            self.pointer = egui.is_pointer_over_egui() && !cursor_captured;
        }
        // Only text fields: Tab can focus a button too, and that must not
        // disable the game's controls.
        self.keyboard = egui.text_edit_focused();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};

    const ON_WINDOW: egui::Pos2 = egui::pos2(60.0, 60.0);
    const ON_TEXT_FIELD: egui::Pos2 = egui::pos2(30.0, 25.0);
    const ON_WORLD: egui::Pos2 = egui::pos2(500.0, 400.0);

    #[derive(Default)]
    struct Harness {
        egui: egui::Context,
        input: Input,
        focus: UiFocus,
        text: String,
    }

    impl Harness {
        /// Runs one frame like the engine does and returns (pointer, keyboard).
        fn frame(&mut self, pointer: egui::Pos2, button: Option<bool>) -> (bool, bool) {
            let mut events = vec![egui::Event::PointerMoved(pointer)];
            if let Some(pressed) = button {
                events.push(egui::Event::PointerButton {
                    pos: pointer,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                });
                self.input.on_window_event(&WindowEvent::MouseInput {
                    device_id: DeviceId::dummy(),
                    state: if pressed {
                        ElementState::Pressed
                    } else {
                        ElementState::Released
                    },
                    button: MouseButton::Left,
                });
            }
            self.egui.begin_pass(egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            });
            self.focus.update(&self.egui, &self.input, false);
            let egui = self.egui.clone();
            egui::Area::new(egui::Id::unique("area"))
                .fixed_pos([10.0, 10.0])
                .show(&egui, |ui| {
                    ui.set_min_size(egui::vec2(200.0, 100.0));
                    ui.text_edit_singleline(&mut self.text);
                });
            egui.layer_painter(egui::LayerId::background()).text(
                ON_WORLD,
                egui::Align2::CENTER_CENTER,
                "nameplate",
                egui::FontId::default(),
                egui::Color32::WHITE,
            );
            self.egui.end_pass().textures_delta.clear();
            self.input.clear_transient();
            (self.focus.pointer, self.focus.keyboard)
        }
    }

    #[test]
    fn hovering_ui_and_world() {
        let mut h = Harness::default();
        h.frame(ON_WORLD, None);
        h.frame(ON_WORLD, None);
        assert_eq!(
            h.frame(ON_WORLD, None),
            (false, false),
            "nameplates are not UI"
        );
        assert_eq!(h.frame(ON_WINDOW, None), (true, false));
    }

    #[test]
    fn panels_are_ui_and_the_space_they_leave_is_world() {
        let egui = egui::Context::default();
        let mut focus = UiFocus::default();
        let mut owner = |pointer| {
            for _ in 0..2 {
                egui.begin_pass(egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    events: vec![egui::Event::PointerMoved(pointer)],
                    ..Default::default()
                });
                focus.update(&egui, &Input::default(), false);
                egui.root_ui(|ui| {
                    egui::Panel::bottom("bar").show(ui, |ui| ui.set_min_height(50.0));
                });
                egui.end_pass().textures_delta.clear();
            }
            focus.pointer
        };
        assert!(!owner(ON_WORLD));
        assert!(owner(egui::pos2(400.0, 590.0)));
        assert!(!owner(ON_WORLD));
    }

    #[test]
    fn a_click_belongs_to_where_it_started_including_its_release() {
        let mut h = Harness::default();
        h.frame(ON_WINDOW, None);
        h.frame(ON_WINDOW, None);
        assert!(h.frame(ON_WINDOW, Some(true)).0);
        assert!(h.frame(ON_WORLD, None).0, "drag from the UI into the world");
        assert!(h.frame(ON_WORLD, Some(false)).0);
        assert!(!h.frame(ON_WORLD, None).0);

        assert!(!h.frame(ON_WORLD, Some(true)).0);
        assert!(!h.frame(ON_WINDOW, None).0, "camera drag crossing a window");
        assert!(!h.frame(ON_WINDOW, Some(false)).0);
        assert!(h.frame(ON_WINDOW, None).0);
    }

    #[test]
    fn text_field_takes_the_keyboard_until_the_world_is_clicked() {
        let mut h = Harness::default();
        h.frame(ON_TEXT_FIELD, None);
        h.frame(ON_TEXT_FIELD, None);
        h.frame(ON_TEXT_FIELD, Some(true));
        h.frame(ON_TEXT_FIELD, Some(false));
        assert!(h.frame(ON_TEXT_FIELD, None).1);
        h.frame(ON_WORLD, Some(true));
        h.frame(ON_WORLD, Some(false));
        assert!(!h.frame(ON_WORLD, None).1);
    }
}
