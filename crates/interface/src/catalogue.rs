//! What the game offers a screen by name: values to show, actions for
//! buttons and parts it draws itself. Every screen has its own catalogue;
//! the client gives the real values, the editor shows the samples.

use std::collections::HashMap;

use crate::draw::{keys, Source};
use crate::screen::{join, Element, Kind, Screen};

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

pub const fn text(key: &'static str, sample: &'static str, about: &'static str) -> Value {
    Value {
        key,
        kind: ValueKind::Text,
        sample,
        about,
    }
}

pub const fn part(key: &'static str, sample: &'static str, about: &'static str) -> Value {
    Value {
        key,
        kind: ValueKind::Part,
        sample,
        about,
    }
}

pub const fn flag(key: &'static str, sample: &'static str, about: &'static str) -> Value {
    Value {
        key,
        kind: ValueKind::Flag,
        sample,
        about,
    }
}

/// A part that the game draws itself.
#[derive(Clone, Copy, Debug)]
pub struct GamePart {
    pub name: &'static str,
    /// About what it takes, for the editor.
    pub size: [f32; 2],
    pub about: &'static str,
}

/// Everything the game offers one screen.
#[derive(Clone, Copy, Debug)]
pub struct Catalogue {
    pub values: &'static [Value],
    /// What a button can do, each with what it is for.
    pub actions: &'static [(&'static str, &'static str)],
    pub game_parts: &'static [GamePart],
}

/// For a screen the game does not know (yet): it can show fixed things only.
pub const EMPTY: Catalogue = Catalogue {
    values: &[],
    actions: &[],
    game_parts: &[],
};

/// The catalogue of the screen with this name.
pub fn of(screen: &str) -> &'static Catalogue {
    if screen == "hud" {
        return &crate::hud::CATALOGUE;
    }
    crate::panels::find(screen).map_or(&EMPTY, |panel| &panel.catalogue)
}

impl Catalogue {
    fn value(&self, key: &str, kind: ValueKind) -> Option<&'static Value> {
        self.values.iter().find(|v| v.key == key && v.kind == kind)
    }

    /// What the screen asks for that the game does not offer.
    pub fn unknown(&self, screen: &Screen) -> Vec<String> {
        let mut unknown = Vec::new();
        self.walk(&screen.elements, "", &mut unknown);
        unknown
    }

    fn walk(&self, elements: &[Element], parent: &str, unknown: &mut Vec<String>) {
        for element in elements {
            let reference = join(parent, &element.name);
            let mut check = |key: &str, kind: ValueKind, what: &str| {
                if !key.is_empty() && self.value(key, kind).is_none() {
                    unknown.push(format!("{reference}: the game has no {what} \"{key}\""));
                }
            };
            check(&element.visible, ValueKind::Flag, "yes-or-no value");
            match &element.kind {
                Kind::Text { text, .. } => {
                    for key in keys(text) {
                        check(key, ValueKind::Text, "text");
                    }
                }
                Kind::Bar { value, .. } => check(value, ValueKind::Part, "part"),
                Kind::Button {
                    action,
                    selected,
                    enabled,
                    ..
                } => {
                    check(selected, ValueKind::Flag, "yes-or-no value");
                    check(enabled, ValueKind::Flag, "yes-or-no value");
                    // With no action it is for a script to listen to.
                    let known = self.actions.iter().any(|(name, _)| name == action);
                    if !action.is_empty() && !known {
                        unknown.push(format!("{reference}: the game has no action \"{action}\""));
                    }
                }
                Kind::GamePart { part } => {
                    if !self.game_parts.iter().any(|c| c.name == part) {
                        unknown.push(format!("{reference}: the game has no part \"{part}\""));
                    }
                }
                Kind::Group | Kind::Image { .. } | Kind::Instance { .. } => {}
            }
            self.walk(&element.children, &reference, unknown);
        }
    }
}

/// The samples of a catalogue as its values.
#[derive(Clone, Copy, Debug)]
pub struct Sample(pub &'static Catalogue);

impl Source for Sample {
    fn text(&self, key: &str) -> Option<String> {
        Some(self.0.value(key, ValueKind::Text)?.sample.to_owned())
    }

    fn part(&self, key: &str) -> Option<f32> {
        self.0.value(key, ValueKind::Part)?.sample.parse().ok()
    }

    fn flag(&self, key: &str) -> Option<bool> {
        self.0.value(key, ValueKind::Flag)?.sample.parse().ok()
    }
}

/// Values that were put together for one frame, by name.
#[derive(Clone, Debug, Default)]
pub struct Values {
    texts: HashMap<String, String>,
    parts: HashMap<String, f32>,
    flags: HashMap<String, bool>,
    /// By the reference of the text element.
    put: HashMap<String, String>,
}

impl Values {
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn text(mut self, key: &str, value: impl ToString) -> Self {
        self.texts.insert(key.to_owned(), value.to_string());
        self
    }

    /// What the text in a slot of a script shows. An empty slot shows
    /// nothing of it.
    #[must_use]
    pub fn put(mut self, slot: &crate::script::Text, value: impl ToString) -> Self {
        if let Some(reference) = slot.reference() {
            self.put.insert(reference.to_owned(), value.to_string());
        }
        self
    }

    #[must_use]
    pub fn part(mut self, key: &str, value: f32) -> Self {
        self.parts.insert(key.to_owned(), value);
        self
    }

    #[must_use]
    pub fn flag(mut self, key: &str, value: bool) -> Self {
        self.flags.insert(key.to_owned(), value);
        self
    }
}

impl Source for Values {
    fn text(&self, key: &str) -> Option<String> {
        self.texts.get(key).cloned()
    }

    fn part(&self, key: &str) -> Option<f32> {
        self.parts.get(key).copied()
    }

    fn flag(&self, key: &str) -> Option<bool> {
        self.flags.get(key).copied()
    }

    fn text_of(&self, reference: &str) -> Option<String> {
        self.put.get(reference).cloned()
    }
}
