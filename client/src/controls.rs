//! Keyboard and mouse as the game sees them: the real ones plus what a script
//! injects. Scripted keys, clicks and drags take exactly the path of real
//! ones from here on.

use std::collections::HashSet;

use character::controls::{Held, ORBIT_SPEED};
use engine::{egui, Context, KeyCode, MouseButton, Vec2};

/// Input added by a script. Presses, clicks and drags last one frame.
#[derive(Debug, Default)]
pub struct Injected {
    pub held: HashSet<KeyCode>,
    pub pressed: HashSet<KeyCode>,
    /// Left click at a window position in UI points.
    pub click: Option<Vec2>,
    /// Mouse movement with the right button down, in mouse counts.
    pub drag: Vec2,
    pub scroll: f32,
}

/// The input of one frame that is meant for the world, not for the UI.
#[derive(Debug, Default)]
pub struct Controls {
    held: HashSet<KeyCode>,
    pressed: HashSet<KeyCode>,
    /// Left click into the world, in UI points.
    pub click: Option<Vec2>,
    /// Camera turn in radians: right, down.
    pub orbit: Vec2,
    pub scroll: f32,
}

const KEYS: [KeyCode; 36] = [
    KeyCode::KeyW,
    KeyCode::KeyA,
    KeyCode::KeyS,
    KeyCode::KeyD,
    KeyCode::ArrowUp,
    KeyCode::ArrowLeft,
    KeyCode::ArrowDown,
    KeyCode::ArrowRight,
    KeyCode::Tab,
    KeyCode::Escape,
    KeyCode::KeyF,
    KeyCode::KeyE,
    KeyCode::KeyI,
    KeyCode::KeyH,
    KeyCode::KeyR,
    KeyCode::Digit1,
    KeyCode::Digit2,
    KeyCode::Digit3,
    KeyCode::Digit4,
    KeyCode::Digit5,
    KeyCode::Digit6,
    KeyCode::Digit7,
    KeyCode::Digit8,
    KeyCode::Digit9,
    KeyCode::Space,
    KeyCode::KeyL,
    KeyCode::KeyO,
    KeyCode::KeyM,
    KeyCode::KeyN,
    KeyCode::F3,
    KeyCode::F4,
    KeyCode::F6,
    KeyCode::Enter,
    KeyCode::KeyG,
    KeyCode::ControlLeft,
    KeyCode::ControlRight,
];

/// The character is leaving the world: Esc stops that.
pub const WHILE_LEAVING: &[KeyCode] = &[KeyCode::Escape];
/// The menu is open.
pub const IN_MENU: &[KeyCode] = &[KeyCode::Escape, KeyCode::KeyM, KeyCode::F3, KeyCode::F4];

/// Where the left button went down in this frame. Not simply the mouse
/// position: a fast mouse is somewhere else by the time the frame is built,
/// or has already left the window.
fn press_position(ctx: &Context) -> Option<Vec2> {
    let pressed_at = ctx.egui().input(|input| {
        input.events.iter().find_map(|event| match event {
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                ..
            } => Some(Vec2::new(pos.x, pos.y)),
            _ => None,
        })
    });
    pressed_at.or(ctx.input().mouse_position())
}

impl Controls {
    /// Reads the input of this frame and takes the injected one. Also hides
    /// and holds the cursor while the camera is being turned. `typing`: a text
    /// field had the keyboard until now. `only`: something in front of
    /// the world has the input, and just these keys work.
    pub fn read(
        ctx: &mut Context,
        injected: &mut Injected,
        typing: bool,
        only: Option<&[KeyCode]>,
    ) -> Self {
        let mut controls = Self {
            held: injected.held.clone(),
            pressed: std::mem::take(&mut injected.pressed),
            click: injected.click.take(),
            orbit: std::mem::take(&mut injected.drag) * ORBIT_SPEED,
            scroll: std::mem::take(&mut injected.scroll),
        };
        if !typing && !ctx.ui_wants_keyboard() {
            for key in KEYS {
                if ctx.input().key_held(key) {
                    controls.held.insert(key);
                }
                if ctx.input().key_pressed(key) {
                    controls.pressed.insert(key);
                }
            }
        }
        // A button that was already down keeps the mouse with the world.
        let world_has_mouse = only.is_none() && !ctx.ui_wants_pointer();
        let turning = world_has_mouse && ctx.input().mouse_held(MouseButton::Right);
        ctx.set_cursor_captured(turning);
        if turning {
            controls.orbit += ctx.input().mouse_delta() * ORBIT_SPEED;
        }
        if world_has_mouse {
            controls.scroll += ctx.input().scroll();
            if ctx.input().mouse_pressed(MouseButton::Left) {
                controls.click = press_position(ctx).or(controls.click);
            }
        }
        match only {
            Some(keys) => controls.only(keys),
            None => controls,
        }
    }

    /// What is left if only these keys may be pressed: no movement, no camera,
    /// no other key or click.
    fn only(self, keys: &[KeyCode]) -> Self {
        let mut pressed = self.pressed;
        pressed.retain(|key| keys.contains(key));
        Self {
            pressed,
            ..Self::default()
        }
    }

    pub fn pressed(&self, key: KeyCode) -> bool {
        self.pressed.contains(&key)
    }

    /// Ctrl+G: the skill that is on no button and in no help.
    pub fn secret(&self) -> bool {
        let ctrl = [KeyCode::ControlLeft, KeyCode::ControlRight];
        self.pressed(KeyCode::KeyG) && ctrl.iter().any(|key| self.held.contains(key))
    }

    /// Wanted movement: (to the right, forward), length up to 1.
    pub fn movement(&self) -> Vec2 {
        let held = |a, b| self.held.contains(&a) || self.held.contains(&b);
        let held = Held {
            forward: held(KeyCode::KeyW, KeyCode::ArrowUp),
            back: held(KeyCode::KeyS, KeyCode::ArrowDown),
            left: held(KeyCode::KeyA, KeyCode::ArrowLeft),
            right: held(KeyCode::KeyD, KeyCode::ArrowRight),
        };
        held.movement()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holding(keys: &[KeyCode]) -> Controls {
        Controls {
            held: keys.iter().copied().collect(),
            ..Default::default()
        }
    }

    #[test]
    fn whoever_leaves_can_only_press_escape() {
        let everything = |pressed: &[KeyCode]| Controls {
            pressed: pressed.iter().copied().collect(),
            click: Some(Vec2::ONE),
            orbit: Vec2::ONE,
            scroll: 1.0,
            ..holding(&KEYS)
        };
        let left = everything(&KEYS).only(WHILE_LEAVING);
        assert_eq!(left.pressed, HashSet::from([KeyCode::Escape]));
        assert!(left.held.is_empty() && left.movement() == Vec2::ZERO);
        assert!(left.click.is_none() && left.orbit == Vec2::ZERO && left.scroll == 0.0);
        let left = everything(&[KeyCode::KeyF]).only(WHILE_LEAVING);
        assert!(left.pressed.is_empty(), "nothing is made up");
    }

    #[test]
    fn the_secret_needs_both_keys() {
        let with = |held: &[KeyCode]| Controls {
            pressed: HashSet::from([KeyCode::KeyG]),
            ..holding(held)
        };
        assert!(with(&[KeyCode::ControlLeft]).secret());
        assert!(with(&[KeyCode::ControlRight, KeyCode::KeyW]).secret());
        assert!(!with(&[]).secret());
        assert!(!holding(&[KeyCode::ControlLeft, KeyCode::KeyG]).secret());
    }

    #[test]
    fn diagonal_is_not_faster_and_opposites_cancel() {
        let v = holding(&[KeyCode::KeyW, KeyCode::KeyD]).movement();
        assert!((v.length() - 1.0).abs() < 1e-6 && v.x > 0.0 && v.y > 0.0);
        assert_eq!(
            holding(&[KeyCode::KeyA, KeyCode::KeyD]).movement(),
            Vec2::ZERO
        );
        assert_eq!(
            holding(&[KeyCode::KeyS, KeyCode::ArrowDown]).movement(),
            Vec2::new(0.0, -1.0)
        );
    }
}
