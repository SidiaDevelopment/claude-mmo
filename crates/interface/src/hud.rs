//! The screen in the world: what the game offers it by name. The client
//! gives the real values; the editor shows the samples.

use crate::draw::Source;
use crate::screen::Screen;

/// Where the screen is kept, from the folder of the game.
pub const FILE: &str = "assets/ui/hud.json";

const BUILT_IN: &str = include_str!("../../../assets/ui/hud.json");

/// The screen as it comes with the program, for when there is no file.
pub fn built_in() -> Screen {
    Screen::parse(BUILT_IN).expect("the screen that comes with the program is sound")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueKind {
    Text,
    /// 0 to 1.
    Part,
    Flag,
}

/// Something the game knows, to show on the screen.
#[derive(Clone, Copy, Debug)]
pub struct Value {
    pub key: &'static str,
    pub kind: ValueKind,
    /// What the editor shows for it.
    pub sample: &'static str,
    pub about: &'static str,
}

const fn text(key: &'static str, sample: &'static str, about: &'static str) -> Value {
    Value {
        key,
        kind: ValueKind::Text,
        sample,
        about,
    }
}

const fn part(key: &'static str, sample: &'static str, about: &'static str) -> Value {
    Value {
        key,
        kind: ValueKind::Part,
        sample,
        about,
    }
}

const fn flag(key: &'static str, sample: &'static str, about: &'static str) -> Value {
    Value {
        key,
        kind: ValueKind::Flag,
        sample,
        about,
    }
}

pub const VALUES: &[Value] = &[
    text("player.name", "Aldric", "The name of the character"),
    text("player.level", "12", "The level of the character"),
    text("player.gold", "1,284", "The gold the character owns"),
    text("player.health", "186", "Health now"),
    text("player.health.max", "240", "Health when unhurt"),
    part("player.health.part", "0.78", "How much health is left"),
    text("player.mana", "74", "Mana now"),
    text("player.mana.max", "120", "Mana when full"),
    part("player.mana.part", "0.62", "How much mana is left"),
    text("player.attack", "31", "Attack of the character"),
    text("player.defense", "18", "Defense of the character"),
    part("player.experience.part", "0.4", "The way to the next level"),
    flag("player.dead", "false", "The character is dead"),
    flag("player.in_party", "true", "The character is in a party"),
    text("place.name", "Greenfields", "The name of the place"),
    text(
        "connection",
        "24 ms   144 fps  6.9 ms",
        "Delay to the server, and pictures per second if they are shown",
    ),
    flag("help.open", "false", "The help is open"),
];

/// What a button can do.
pub const ACTIONS: &[(&str, &str)] = &[
    ("help", "Opens and closes the help"),
    ("menu", "Opens the menu"),
];

/// A part that the game draws itself.
#[derive(Clone, Copy, Debug)]
pub struct Component {
    pub name: &'static str,
    /// About what it takes, for the editor.
    pub size: [f32; 2],
    pub about: &'static str,
}

pub const COMPONENTS: &[Component] = &[
    Component {
        name: "party",
        size: [396.0, 120.0],
        about: "The members of the party; grows downwards",
    },
    Component {
        name: "target",
        size: [380.0, 86.0],
        about: "The chosen monster, player or trader with its buttons",
    },
    Component {
        name: "banner",
        size: [900.0, 136.0],
        about: "Big announcements such as a new level",
    },
    Component {
        name: "action_bar",
        size: [640.0, 110.0],
        about: "Attack, skills, potions and the experience bar",
    },
];

/// The samples of [`VALUES`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Sample;

fn sample(key: &str, kind: ValueKind) -> Option<&'static str> {
    let value = VALUES.iter().find(|v| v.key == key && v.kind == kind)?;
    Some(value.sample)
}

impl Source for Sample {
    fn text(&self, key: &str) -> Option<String> {
        sample(key, ValueKind::Text).map(str::to_owned)
    }

    fn part(&self, key: &str) -> Option<f32> {
        sample(key, ValueKind::Part)?.parse().ok()
    }

    fn flag(&self, key: &str) -> Option<bool> {
        sample(key, ValueKind::Flag)?.parse().ok()
    }
}

/// What the screen asks for that the game does not offer.
pub fn unknown(screen: &Screen) -> Vec<String> {
    use crate::screen::{Element, Kind};
    fn known(key: &str, kind: ValueKind) -> bool {
        VALUES.iter().any(|v| v.key == key && v.kind == kind)
    }
    fn walk(elements: &[Element], parent: &str, unknown: &mut Vec<String>) {
        for element in elements {
            let reference = crate::screen::join(parent, &element.name);
            let mut check = |key: &str, kind: ValueKind, what: &str| {
                if !key.is_empty() && !known(key, kind) {
                    unknown.push(format!("{reference}: the game has no {what} \"{key}\""));
                }
            };
            check(&element.visible, ValueKind::Flag, "yes-or-no value");
            match &element.kind {
                Kind::Text { text, .. } | Kind::Badge { text, .. } => {
                    for key in crate::draw::keys(text) {
                        check(key, ValueKind::Text, "text");
                    }
                }
                Kind::Bar { value, text, .. } => {
                    check(value, ValueKind::Part, "part");
                    for key in crate::draw::keys(text) {
                        check(key, ValueKind::Text, "text");
                    }
                }
                Kind::Button {
                    text,
                    action,
                    selected,
                } => {
                    for key in crate::draw::keys(text) {
                        check(key, ValueKind::Text, "text");
                    }
                    check(selected, ValueKind::Flag, "yes-or-no value");
                    if !ACTIONS.iter().any(|(name, _)| name == action) {
                        unknown.push(format!("{reference}: the game has no action \"{action}\""));
                    }
                }
                Kind::Component { component } => {
                    if !COMPONENTS.iter().any(|c| c.name == component) {
                        unknown.push(format!("{reference}: the game has no part \"{component}\""));
                    }
                }
                Kind::Group | Kind::Frame { .. } | Kind::Icon { .. } => {}
            }
            walk(&element.children, &reference, unknown);
        }
    }
    let mut unknown = Vec::new();
    walk(&screen.elements, "", &mut unknown);
    unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_screen_is_sound() {
        let screen = built_in();
        assert_eq!(screen.problems(), Vec::<String>::new());
        assert_eq!(unknown(&screen), Vec::<String>::new());
        // As the editor would save it.
        assert_eq!(
            screen.to_text().replace("\r\n", "\n"),
            BUILT_IN.replace("\r\n", "\n")
        );
    }
}
