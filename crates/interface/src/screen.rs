//! The format of a screen and where its elements are.

use std::collections::HashMap;

use engine::egui::{vec2, Align2, Color32, Pos2, Rect};
use serde::{Deserialize, Serialize};

use crate::skin;

/// One screen of the game: everything on it, back to front.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Screen {
    pub name: String,
    pub elements: Vec<Element>,
}

/// One thing on a screen. Its place is given from a point of what it is in
/// (or of another element, see [`Attach`]): the same point of the element is
/// put there, moved by `offset`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Element {
    /// Unique among its siblings; part of the reference.
    pub name: String,
    #[serde(default)]
    pub anchor: Anchor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attach: Option<Attach>,
    #[serde(default)]
    pub offset: [f32; 2],
    pub size: [f32; 2],
    /// The name of a yes-or-no value of the game; empty: always shown.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub visible: String,
    /// Shown while the mouse rests on it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hint: String,
    #[serde(flatten)]
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Element>,
}

/// Places an element against another one instead of against what it is in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Attach {
    /// The reference of an element that is drawn earlier.
    pub element: String,
    /// The point of that element.
    pub point: Anchor,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Kind {
    /// Nothing of its own: holds other elements together.
    Group,
    Frame {
        #[serde(default)]
        style: FrameStyle,
    },
    /// `text` may hold values of the game in braces: `{player.name}`.
    Text {
        text: String,
        text_size: f32,
        #[serde(default)]
        color: Tint,
        #[serde(default)]
        font: Font,
        /// Where in its rectangle the text stands.
        #[serde(default)]
        align: Anchor,
        #[serde(default)]
        shadow: bool,
        /// Long text goes on in the next line instead of out of the box.
        #[serde(default, skip_serializing_if = "is_false")]
        wrap: bool,
    },
    /// `value` names a part (0 to 1) of the game; `text` is written on it.
    Bar {
        value: String,
        #[serde(default)]
        text: String,
        #[serde(default)]
        color: Tint,
    },
    /// A round badge with a number.
    Badge {
        text: String,
        #[serde(default)]
        caption: String,
    },
    Icon {
        icon: Icon,
    },
    /// `action` is what the game does on a click; `selected` names a
    /// yes-or-no value that shows the button as chosen.
    Button {
        text: String,
        action: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        selected: String,
        #[serde(default, skip_serializing_if = "ButtonStyle::is_plain")]
        style: ButtonStyle,
        /// Names a yes-or-no value: the button only works while it is yes.
        /// Empty: always.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        enabled: String,
    },
    /// A fading line with a small diamond, between two parts of a window.
    Divider,
    /// A part that the game draws itself, at this place.
    Component {
        component: String,
    },
}

impl Kind {
    pub fn label(&self) -> &'static str {
        match self {
            Kind::Group => "Group",
            Kind::Frame { .. } => "Frame",
            Kind::Text { .. } => "Text",
            Kind::Bar { .. } => "Bar",
            Kind::Badge { .. } => "Badge",
            Kind::Icon { .. } => "Icon",
            Kind::Button { .. } => "Button",
            Kind::Divider => "Divider",
            Kind::Component { .. } => "Component",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameStyle {
    /// The frame of windows.
    #[default]
    Panel,
    /// A dark plate without a rim.
    Plate,
    /// The hollow of an item.
    Slot,
}

impl FrameStyle {
    pub const ALL: [Self; 3] = [Self::Panel, Self::Plate, Self::Slot];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonStyle {
    #[default]
    Plain,
    /// The golden button for what a window is there for.
    Main,
    /// Green: agrees to something.
    Confirm,
    /// Red: something that cannot be undone.
    Danger,
    /// A small square with a cross, that closes a window. Its text is not
    /// shown.
    Close,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl ButtonStyle {
    pub const ALL: [Self; 5] = [
        Self::Plain,
        Self::Main,
        Self::Confirm,
        Self::Danger,
        Self::Close,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Plain => "Plain",
            Self::Main => "Main (gold)",
            Self::Confirm => "Confirm (green)",
            Self::Danger => "Danger (red)",
            Self::Close => "Close (cross)",
        }
    }

    fn is_plain(&self) -> bool {
        *self == Self::Plain
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Font {
    #[default]
    Body,
    /// The font of titles and big numbers.
    Display,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Icon {
    Coin,
}

/// A colour of the skin by name, or one of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tint {
    #[default]
    Text,
    Muted,
    Gold,
    Title,
    Problem,
    Gain,
    OwnName,
    PlayerName,
    Health,
    EnemyHealth,
    Mana,
    Experience,
    White,
    /// Red, green, blue, opacity.
    Custom([u8; 4]),
}

impl Tint {
    pub const NAMED: [Self; 13] = [
        Self::Text,
        Self::Muted,
        Self::Gold,
        Self::Title,
        Self::Problem,
        Self::Gain,
        Self::OwnName,
        Self::PlayerName,
        Self::Health,
        Self::EnemyHealth,
        Self::Mana,
        Self::Experience,
        Self::White,
    ];

    pub fn color(self) -> Color32 {
        match self {
            Self::Text => skin::TEXT,
            Self::Muted => skin::MUTED,
            Self::Gold => skin::GOLD,
            Self::Title => skin::TITLE,
            Self::Problem => skin::PROBLEM,
            Self::Gain => skin::GAIN,
            Self::OwnName => skin::OWN_NAME,
            Self::PlayerName => skin::PLAYER_NAME,
            Self::Health => skin::HEALTH,
            Self::EnemyHealth => skin::ENEMY_HEALTH,
            Self::Mana => skin::MANA,
            Self::Experience => skin::EXPERIENCE,
            Self::White => Color32::WHITE,
            Self::Custom([r, g, b, a]) => Color32::from_rgba_unmultiplied(r, g, b, a),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Muted => "Muted",
            Self::Gold => "Gold",
            Self::Title => "Title",
            Self::Problem => "Problem",
            Self::Gain => "Gain",
            Self::OwnName => "Own name",
            Self::PlayerName => "Player name",
            Self::Health => "Health",
            Self::EnemyHealth => "Enemy health",
            Self::Mana => "Mana",
            Self::Experience => "Experience",
            Self::White => "White",
            Self::Custom(_) => "Own colour",
        }
    }
}

/// One of nine points of a rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    #[default]
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl Anchor {
    /// Row by row.
    pub const ALL: [Self; 9] = [
        Self::TopLeft,
        Self::Top,
        Self::TopRight,
        Self::Left,
        Self::Center,
        Self::Right,
        Self::BottomLeft,
        Self::Bottom,
        Self::BottomRight,
    ];

    pub fn align(self) -> Align2 {
        match self {
            Self::TopLeft => Align2::LEFT_TOP,
            Self::Top => Align2::CENTER_TOP,
            Self::TopRight => Align2::RIGHT_TOP,
            Self::Left => Align2::LEFT_CENTER,
            Self::Center => Align2::CENTER_CENTER,
            Self::Right => Align2::RIGHT_CENTER,
            Self::BottomLeft => Align2::LEFT_BOTTOM,
            Self::Bottom => Align2::CENTER_BOTTOM,
            Self::BottomRight => Align2::RIGHT_BOTTOM,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::TopLeft => "top left",
            Self::Top => "top",
            Self::TopRight => "top right",
            Self::Left => "left",
            Self::Center => "centre",
            Self::Right => "right",
            Self::BottomLeft => "bottom left",
            Self::Bottom => "bottom",
            Self::BottomRight => "bottom right",
        }
    }
}

impl Element {
    pub fn new(name: &str, size: [f32; 2], kind: Kind) -> Self {
        Self {
            name: name.to_owned(),
            anchor: Anchor::TopLeft,
            attach: None,
            offset: [0.0, 0.0],
            size,
            visible: String::new(),
            hint: String::new(),
            kind,
            children: Vec::new(),
        }
    }

    /// Where the element is, given where it hangs.
    fn place(&self, from: Rect, point: Anchor) -> Rect {
        let at = point.align().pos_in_rect(&from) + vec2(self.offset[0], self.offset[1]);
        let size = vec2(self.size[0].max(0.0), self.size[1].max(0.0));
        self.anchor.align().anchor_size(at, size)
    }
}

/// The reference of `name` in the element `parent` (`""`: the screen).
pub fn join(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    }
}

/// The reference of what `reference` is in, and its own name.
pub fn split(reference: &str) -> (&str, &str) {
    reference.rsplit_once('/').unwrap_or(("", reference))
}

/// Whether `reference` is `of` or something in it.
pub fn within(reference: &str, of: &str) -> bool {
    reference == of
        || reference
            .strip_prefix(of)
            .is_some_and(|rest| rest.starts_with('/'))
}

impl Screen {
    pub fn parse(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    pub fn to_text(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).expect("a screen is plain data");
        text.push('\n');
        text
    }

    pub fn find(&self, reference: &str) -> Option<&Element> {
        let mut names = reference.split('/');
        let first = names.next()?;
        let mut found = self.elements.iter().find(|e| e.name == first)?;
        for name in names {
            found = found.children.iter().find(|e| e.name == name)?;
        }
        Some(found)
    }

    pub fn find_mut(&mut self, reference: &str) -> Option<&mut Element> {
        let mut names = reference.split('/');
        let first = names.next()?;
        let mut found = self.elements.iter_mut().find(|e| e.name == first)?;
        for name in names {
            found = found.children.iter_mut().find(|e| e.name == name)?;
        }
        Some(found)
    }

    /// The elements in `parent`; `""` is the screen itself.
    pub fn children(&self, parent: &str) -> Option<&Vec<Element>> {
        if parent.is_empty() {
            Some(&self.elements)
        } else {
            self.find(parent).map(|e| &e.children)
        }
    }

    pub fn children_mut(&mut self, parent: &str) -> Option<&mut Vec<Element>> {
        if parent.is_empty() {
            Some(&mut self.elements)
        } else {
            self.find_mut(parent).map(|e| &mut e.children)
        }
    }

    /// All references, in the order of drawing.
    pub fn references(&self) -> Vec<String> {
        fn walk(elements: &[Element], parent: &str, all: &mut Vec<String>) {
            for element in elements {
                let reference = join(parent, &element.name);
                all.push(reference.clone());
                walk(&element.children, &reference, all);
            }
        }
        let mut all = Vec::new();
        walk(&self.elements, "", &mut all);
        all
    }

    /// Where every element is on a screen that fills `area`, in the order of
    /// drawing.
    pub fn layout(&self, area: Rect) -> Layout {
        fn walk(elements: &[Element], parent: &str, inside: Rect, layout: &mut Layout) {
            for element in elements {
                let reference = join(parent, &element.name);
                let attached = element.attach.as_ref().and_then(|attach| {
                    let rect = layout.rect(&attach.element)?;
                    Some((rect, attach.point))
                });
                let (from, point) = attached.unwrap_or((inside, element.anchor));
                let rect = element.place(from, point);
                layout.places.insert(reference.clone(), layout.order.len());
                layout.order.push((reference.clone(), rect));
                walk(&element.children, &reference, rect, layout);
            }
        }
        let mut layout = Layout {
            area,
            order: Vec::new(),
            places: HashMap::new(),
        };
        walk(&self.elements, "", area, &mut layout);
        layout
    }

    /// A name that no element in `parent` has yet, as close to `wish` as can
    /// be.
    pub fn free_name(&self, parent: &str, wish: &str) -> String {
        let wish = clean_name(wish);
        let taken = |name: &str| {
            self.children(parent)
                .is_some_and(|all| all.iter().any(|e| e.name == name))
        };
        if !taken(&wish) {
            return wish;
        }
        let stem = wish.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
        (2..)
            .map(|n| format!("{stem}_{n}"))
            .find(|name| !taken(name))
            .expect("there is always a free number")
    }

    /// Gives the element another name and keeps everything that points at it
    /// or at something in it. Returns the new reference.
    pub fn rename(&mut self, reference: &str, name: &str) -> Option<String> {
        let (parent, old) = split(reference);
        let name = clean_name(name);
        if name == old {
            return Some(reference.to_owned());
        }
        let name = self.free_name(parent, &name);
        let renamed = join(parent, &name);
        self.find_mut(reference)?.name = name;
        self.repoint(reference, &renamed);
        Some(renamed)
    }

    /// Lets everything that points at `from` (or into it) point at `to`.
    pub fn repoint(&mut self, from: &str, to: &str) {
        fn walk(elements: &mut [Element], from: &str, to: &str) {
            for element in elements {
                if let Some(attach) = &mut element.attach {
                    if within(&attach.element, from) {
                        attach.element = format!("{to}{}", &attach.element[from.len()..]);
                    }
                }
                walk(&mut element.children, from, to);
            }
        }
        walk(&mut self.elements, from, to);
    }

    /// Takes the element out of the screen.
    pub fn remove(&mut self, reference: &str) -> Option<Element> {
        let (parent, name) = split(reference);
        let children = self.children_mut(parent)?;
        let index = children.iter().position(|e| e.name == name)?;
        Some(children.remove(index))
    }

    /// What is wrong with the screen, in words. Nothing: all is well.
    pub fn problems(&self) -> Vec<String> {
        fn walk(elements: &[Element], parent: &str, problems: &mut Vec<String>) {
            for (index, element) in elements.iter().enumerate() {
                let reference = join(parent, &element.name);
                if element.name.is_empty() || element.name != clean_name(&element.name) {
                    problems.push(format!("\"{reference}\" is not a usable name"));
                }
                if elements[..index].iter().any(|e| e.name == element.name) {
                    problems.push(format!("there are two \"{reference}\""));
                }
                walk(&element.children, &reference, problems);
            }
        }
        let mut problems = Vec::new();
        walk(&self.elements, "", &mut problems);
        let order = self.references();
        for (index, reference) in order.iter().enumerate() {
            let Some(attach) = self.find(reference).and_then(|e| e.attach.as_ref()) else {
                continue;
            };
            match order.iter().position(|r| *r == attach.element) {
                None => problems.push(format!(
                    "\"{reference}\" hangs on \"{}\", which does not exist",
                    attach.element
                )),
                Some(other) if other >= index || within(reference, &attach.element) => problems
                    .push(format!(
                        "\"{reference}\" hangs on \"{}\", which must come before it and not hold it",
                        attach.element
                    )),
                Some(_) => {}
            }
        }
        problems
    }
}

/// Names are part of references and of file names: small letters, digits and
/// `_` only.
pub fn clean_name(name: &str) -> String {
    let mut clean: String = name
        .trim()
        .chars()
        .map(|c| match c {
            'A'..='Z' => c.to_ascii_lowercase(),
            'a'..='z' | '0'..='9' | '_' => c,
            _ => '_',
        })
        .collect();
    if clean.is_empty() {
        clean.push_str("element");
    }
    clean
}

/// Where the elements of a screen are.
#[derive(Clone, Debug)]
pub struct Layout {
    pub area: Rect,
    /// In the order of drawing: what is in an element comes right after it.
    pub order: Vec<(String, Rect)>,
    places: HashMap<String, usize>,
}

impl Layout {
    pub fn rect(&self, reference: &str) -> Option<Rect> {
        self.places.get(reference).map(|&index| self.order[index].1)
    }

    /// The point an element is placed from, before its offset: on what it is
    /// in, or on the element it hangs on.
    pub fn hang_point(&self, reference: &str, element: &Element) -> Pos2 {
        // As in the layout: only an element that is drawn earlier counts.
        let own = self.places.get(reference).copied().unwrap_or(usize::MAX);
        let attached = element.attach.as_ref().and_then(|attach| {
            let index = *self.places.get(&attach.element)?;
            (index < own).then(|| (self.order[index].1, attach.point))
        });
        let (from, point) = attached.unwrap_or((self.parent_rect(reference), element.anchor));
        point.align().pos_in_rect(&from)
    }

    /// The rectangle an element is placed in: that of what it is in.
    pub fn parent_rect(&self, reference: &str) -> Rect {
        let (parent, _) = split(reference);
        self.rect(parent).unwrap_or(self.area)
    }
}

#[cfg(test)]
mod tests {
    use engine::egui::pos2;

    use super::*;

    fn frame(name: &str, size: [f32; 2]) -> Element {
        Element::new(
            name,
            size,
            Kind::Frame {
                style: FrameStyle::Panel,
            },
        )
    }

    fn screen() -> Screen {
        let mut own = frame("own", [400.0, 100.0]);
        own.offset = [16.0, 16.0];
        let mut bar = Element::new(
            "health",
            [200.0, 20.0],
            Kind::Bar {
                value: "player.health.part".to_owned(),
                text: String::new(),
                color: Tint::Health,
            },
        );
        bar.anchor = Anchor::BottomRight;
        bar.offset = [-10.0, -10.0];
        own.children.push(bar);
        let mut party = frame("party", [400.0, 50.0]);
        party.attach = Some(Attach {
            element: "own".to_owned(),
            point: Anchor::BottomLeft,
        });
        party.offset = [0.0, 8.0];
        Screen {
            name: "test".to_owned(),
            elements: vec![own, party],
        }
    }

    fn area() -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), vec2(2560.0, 1440.0))
    }

    #[test]
    fn elements_hang_on_their_anchor() {
        let layout = screen().layout(area());
        let own = layout.rect("own").unwrap();
        assert_eq!(own.min, pos2(16.0, 16.0));
        let health = layout.rect("own/health").unwrap();
        assert_eq!(health.max, pos2(406.0, 106.0));
        assert_eq!(health.size(), vec2(200.0, 20.0));
        assert_eq!(layout.parent_rect("own/health"), own);
    }

    #[test]
    fn an_element_can_hang_on_another() {
        let layout = screen().layout(area());
        let party = layout.rect("party").unwrap();
        assert_eq!(party.min, pos2(16.0, 124.0));
    }

    #[test]
    fn renaming_keeps_what_points_at_it() {
        let mut screen = screen();
        let renamed = screen.rename("own", "My Frame").unwrap();
        assert_eq!(renamed, "my_frame");
        assert!(screen.find("my_frame/health").is_some());
        let attach = screen.find("party").unwrap().attach.clone().unwrap();
        assert_eq!(attach.element, "my_frame");
        assert!(screen.problems().is_empty());
    }

    #[test]
    fn a_name_is_never_given_twice() {
        let mut screen = screen();
        assert_eq!(screen.free_name("", "own"), "own_2");
        assert_eq!(screen.free_name("own", "own"), "own");
        assert_eq!(screen.rename("party", "own").unwrap(), "own_2");
    }

    #[test]
    fn the_text_form_reads_back_the_same() {
        let screen = screen();
        assert_eq!(Screen::parse(&screen.to_text()).unwrap(), screen);
    }

    #[test]
    fn problems_are_named() {
        let mut screen = screen();
        screen.find_mut("own").unwrap().attach = Some(Attach {
            element: "party".to_owned(),
            point: Anchor::Top,
        });
        assert_eq!(screen.problems().len(), 1);
        screen.elements.push(frame("own", [1.0, 1.0]));
        assert_eq!(screen.problems().len(), 2);
    }
}
