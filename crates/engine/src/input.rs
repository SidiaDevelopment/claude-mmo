use std::collections::HashSet;

use glam::Vec2;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

/// Keyboard and mouse state.
///
/// * *held* is the state right now.
/// * *pressed* / *released* are edges: true exactly once per key press. The
///   engine keeps separate edges for the frame and for the fixed update, so
///   [`Context::input`](crate::Context::input) is correct in both callbacks: a
///   press is seen by exactly one `frame` call **and** by exactly one
///   `fixed_update` call, however the two rates relate.
///
/// Keys are physical positions named after the US layout: `KeyCode::KeyW` is
/// the key above S on every keyboard. For typed text use an egui text field.
///
/// Input is recorded even when the UI is using it. Check
/// [`Context::ui_wants_pointer`](crate::Context::ui_wants_pointer) and
/// [`Context::ui_wants_keyboard`](crate::Context::ui_wants_keyboard).
#[derive(Debug, Clone)]
pub struct Input {
    keys: Edges<KeyCode>,
    buttons: Edges<MouseButton>,
    /// Physical pixels, `None` while the pointer is outside the window.
    cursor: Option<Vec2>,
    motion: Vec2,
    scroll: f32,
    focused: bool,
    pixels_per_point: f32,
}

impl Default for Input {
    fn default() -> Self {
        Self {
            keys: Edges::default(),
            buttons: Edges::default(),
            cursor: None,
            motion: Vec2::ZERO,
            scroll: 0.0,
            focused: false,
            pixels_per_point: 1.0,
        }
    }
}

impl Input {
    pub fn key_held(&self, key: KeyCode) -> bool {
        self.keys.held.contains(&key)
    }

    /// The key went down (keyboard auto-repeat does not count).
    pub fn key_pressed(&self, key: KeyCode) -> bool {
        self.keys.pressed.contains(&key)
    }

    pub fn key_released(&self, key: KeyCode) -> bool {
        self.keys.released.contains(&key)
    }

    pub fn mouse_held(&self, button: MouseButton) -> bool {
        self.buttons.held.contains(&button)
    }

    pub fn mouse_pressed(&self, button: MouseButton) -> bool {
        self.buttons.pressed.contains(&button)
    }

    pub fn mouse_released(&self, button: MouseButton) -> bool {
        self.buttons.released.contains(&button)
    }

    /// Pointer position in UI points from the top left of the window, or
    /// `None` while it is outside.
    pub fn mouse_position(&self) -> Option<Vec2> {
        self.cursor.map(|p| p / self.pixels_per_point)
    }

    /// Raw mouse movement since the last call of this callback, x right and y
    /// down, in mouse counts (roughly pixels). Keeps working at the window
    /// edge and while the cursor is captured. Zero while unfocused.
    pub fn mouse_delta(&self) -> Vec2 {
        self.motion
    }

    /// Wheel movement in lines since the last call of this callback. Positive
    /// is away from the user (usually "zoom in").
    pub fn scroll(&self) -> f32 {
        self.scroll
    }

    /// Whether the window has keyboard focus.
    pub fn focused(&self) -> bool {
        self.focused
    }

    /// A mouse button that went down in an earlier frame is still held or was
    /// just let go.
    pub(crate) fn mouse_drag_continues(&self) -> bool {
        let Edges {
            held,
            pressed,
            released,
        } = &self.buttons;
        held.union(released).any(|b| !pressed.contains(b))
    }

    pub(crate) fn set_pixels_per_point(&mut self, pixels_per_point: f32) {
        self.pixels_per_point = pixels_per_point;
    }

    /// Forgets edges and accumulated movement once a callback has seen them.
    pub(crate) fn clear_transient(&mut self) {
        self.keys.clear_edges();
        self.buttons.clear_edges();
        self.motion = Vec2::ZERO;
        self.scroll = 0.0;
    }

    pub(crate) fn on_raw_motion(&mut self, delta: (f64, f64)) {
        if self.focused {
            self.motion += Vec2::new(delta.0 as f32, delta.1 as f32);
        }
    }

    pub(crate) fn on_window_event(&mut self, event: &WindowEvent) {
        match event {
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    // Synthetic presses are keys that were already down when
                    // the window got focus (Alt+Tab): not aimed at the game.
                    if !(*is_synthetic && event.state.is_pressed()) {
                        self.keys.set(key, event.state);
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => self.buttons.set(*button, *state),
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some(Vec2::new(position.x as f32, position.y as f32));
            }
            WindowEvent::CursorLeft { .. } => self.cursor = None,
            WindowEvent::MouseWheel { delta, .. } => {
                self.scroll += match delta {
                    MouseScrollDelta::LineDelta(_, y) => *y,
                    // Touchpads report pixels; 40 per line feels like a wheel.
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
            }
            WindowEvent::Focused(focused) => {
                self.focused = *focused;
                if !focused {
                    // The release events will go to another window.
                    self.keys.release_all();
                    self.buttons.release_all();
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug, Clone)]
struct Edges<T> {
    held: HashSet<T>,
    pressed: HashSet<T>,
    released: HashSet<T>,
}

impl<T> Default for Edges<T> {
    fn default() -> Self {
        Self {
            held: HashSet::new(),
            pressed: HashSet::new(),
            released: HashSet::new(),
        }
    }
}

impl<T: Eq + std::hash::Hash + Copy> Edges<T> {
    fn set(&mut self, value: T, state: ElementState) {
        match state {
            ElementState::Pressed => {
                if self.held.insert(value) {
                    self.pressed.insert(value);
                }
            }
            ElementState::Released => {
                if self.held.remove(&value) {
                    self.released.insert(value);
                }
            }
        }
    }

    fn release_all(&mut self) {
        self.released.extend(self.held.drain());
    }

    fn clear_edges(&mut self) {
        self.pressed.clear();
        self.released.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::event::DeviceId;

    fn button(state: ElementState) -> WindowEvent {
        WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state,
            button: MouseButton::Left,
        }
    }

    #[test]
    fn edges_last_until_cleared_and_repeat_does_not_retrigger() {
        let mut input = Input::default();
        input.on_window_event(&button(ElementState::Pressed));
        assert!(input.mouse_pressed(MouseButton::Left) && input.mouse_held(MouseButton::Left));
        input.clear_transient();
        input.on_window_event(&button(ElementState::Pressed));
        assert!(!input.mouse_pressed(MouseButton::Left) && input.mouse_held(MouseButton::Left));
    }

    #[test]
    fn a_click_shorter_than_a_frame_is_not_lost() {
        let mut input = Input::default();
        input.on_window_event(&button(ElementState::Pressed));
        input.on_window_event(&button(ElementState::Released));
        assert!(input.mouse_pressed(MouseButton::Left));
        assert!(input.mouse_released(MouseButton::Left));
        assert!(!input.mouse_held(MouseButton::Left));
    }

    #[test]
    fn drag_continues_from_the_frame_after_the_press_through_the_release() {
        let mut input = Input::default();
        input.on_window_event(&button(ElementState::Pressed));
        assert!(!input.mouse_drag_continues());
        input.clear_transient();
        assert!(input.mouse_drag_continues());
        input.on_window_event(&button(ElementState::Released));
        assert!(input.mouse_drag_continues());
        input.clear_transient();
        assert!(!input.mouse_drag_continues());
    }

    #[test]
    fn losing_focus_releases_everything() {
        let mut input = Input::default();
        input.on_window_event(&WindowEvent::Focused(true));
        input.on_window_event(&button(ElementState::Pressed));
        input.on_raw_motion((3.0, 4.0));
        assert_eq!(input.mouse_delta(), Vec2::new(3.0, 4.0));
        input.clear_transient();
        input.on_window_event(&WindowEvent::Focused(false));
        assert!(!input.mouse_held(MouseButton::Left));
        assert!(input.mouse_released(MouseButton::Left));
        input.on_raw_motion((3.0, 4.0));
        assert_eq!(input.mouse_delta(), Vec2::ZERO);
    }

    #[test]
    fn mouse_position_is_in_points() {
        let mut input = Input::default();
        input.set_pixels_per_point(2.0);
        input.on_window_event(&WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: (200.0, 100.0).into(),
        });
        assert_eq!(input.mouse_position(), Some(Vec2::new(100.0, 50.0)));
    }
}
