//! The looks of frames, buttons, bars and dividers, by name.
//!
//! An element of a screen names its style; what the style looks like is in
//! `assets/ui/styles.json`, which the editor changes. The styles the game was
//! built with are always there ([`Styles::built_in`]): the file changes them
//! and adds new ones.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

use engine::egui::epaint::Shadow;
use engine::egui::{self, vec2, Align2, Color32, FontId, Painter, Rect, Shape, Stroke, StrokeKind};
use serde::{Deserialize, Serialize};

use crate::file::locate;
use crate::screen::Font;
use crate::skin;

/// Where the styles are, from the folder of the game.
pub const FILE: &str = "assets/ui/styles.json";

/// The style of a frame that names none.
pub const PANEL: &str = "panel";
/// The style of a button that names none.
pub const PLAIN: &str = "plain";
/// The style of a bar or a divider that names none.
pub const DEFAULT: &str = "default";

/// Red, green, blue, opacity. An opacity of 0 leaves the part out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgba(pub [u8; 4]);

impl Rgba {
    pub const NONE: Self = Self([0, 0, 0, 0]);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self([r, g, b, 255])
    }

    pub const fn black(opacity: u8) -> Self {
        Self([0, 0, 0, opacity])
    }

    pub fn color(self) -> Color32 {
        let [r, g, b, a] = self.0;
        Color32::from_rgba_unmultiplied(r, g, b, a)
    }

    pub fn shown(self) -> bool {
        self.0[3] > 0
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FrameLook {
    /// The inside goes from `top` to `bottom`.
    pub top: Rgba,
    pub bottom: Rgba,
    /// The dark band around everything, `edge_width` wide.
    pub edge: Rgba,
    pub edge_width: f32,
    /// The line of metal in the band.
    pub rim: Rgba,
    /// A dark line inside the rim.
    pub inner: Rgba,
    /// A light line at the top, as of light from above. Its opacity.
    pub highlight: u8,
    /// The reinforced corners, `corner_reach` long.
    pub corners: Rgba,
    pub corner_reach: f32,
    pub radius: f32,
    /// The opacity of the shadow on what is behind. 0: none.
    pub shadow: u8,
}

impl Default for FrameLook {
    fn default() -> Self {
        Self {
            top: Rgba([42, 36, 29, 248]),
            bottom: Rgba([19, 17, 15, 248]),
            edge: Rgba::rgb(9, 8, 7),
            edge_width: 2.0,
            rim: Rgba::rgb(134, 106, 62),
            inner: Rgba::black(120),
            highlight: 15,
            corners: Rgba::rgb(214, 176, 104),
            corner_reach: 11.0,
            radius: 4.0,
            shadow: 140,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ButtonLook {
    pub top: Rgba,
    pub bottom: Rgba,
    /// With the mouse on it.
    pub hover_top: Rgba,
    pub hover_bottom: Rgba,
    /// While it is pressed.
    pub pressed_top: Rgba,
    pub pressed_bottom: Rgba,
    /// While what it stands for is chosen (a tab, a setting).
    pub chosen_top: Rgba,
    pub chosen_bottom: Rgba,
    /// A dark band around the button.
    pub edge: Rgba,
    pub rim: Rgba,
    pub rim_hover: Rgba,
    /// A dark line inside the rim.
    pub inner: Rgba,
    pub text: Rgba,
    pub text_hover: Rgba,
    pub text_chosen: Rgba,
    pub font: Font,
    pub text_size: f32,
    pub text_shadow: bool,
    pub radius: f32,
    /// A cross instead of the words: closes a window.
    pub cross: bool,
}

impl Default for ButtonLook {
    fn default() -> Self {
        let fill = Rgba::rgb(54, 46, 37);
        let hover = Rgba::rgb(80, 66, 46);
        let pressed = Rgba::rgb(118, 88, 40);
        let chosen = Rgba::rgb(126, 92, 38);
        Self {
            top: fill,
            bottom: fill,
            hover_top: hover,
            hover_bottom: hover,
            pressed_top: pressed,
            pressed_bottom: pressed,
            chosen_top: chosen,
            chosen_bottom: chosen,
            edge: Rgba::NONE,
            rim: Rgba::rgb(84, 68, 44),
            rim_hover: Rgba::rgb(214, 176, 104),
            inner: Rgba::NONE,
            text: Rgba::rgb(234, 226, 208),
            text_hover: Rgba::rgb(255, 255, 255),
            text_chosen: Rgba::rgb(214, 176, 104),
            font: Font::Body,
            text_size: skin::BODY,
            text_shadow: false,
            radius: 3.0,
            cross: false,
        }
    }
}

impl ButtonLook {
    /// One colour, brighter under the mouse.
    fn coloured(fill: (u8, u8, u8)) -> Self {
        let lit = |c: u8| (f32::from(c) * 1.25).min(255.0) as u8;
        let plain = Rgba::rgb(fill.0, fill.1, fill.2);
        let hover = Rgba::rgb(lit(fill.0), lit(fill.1), lit(fill.2));
        Self {
            top: plain,
            bottom: plain,
            hover_top: hover,
            hover_bottom: hover,
            pressed_top: plain,
            pressed_bottom: plain,
            chosen_top: plain,
            chosen_bottom: plain,
            text_chosen: Rgba::rgb(255, 255, 255),
            ..Self::default()
        }
    }

    /// The golden button for what a window is there for.
    fn main() -> Self {
        let rim = Rgba::rgb(240, 204, 128);
        let text = Rgba::rgb(255, 244, 214);
        Self {
            top: Rgba::rgb(176, 130, 56),
            bottom: Rgba::rgb(104, 72, 28),
            hover_top: Rgba::rgb(206, 156, 70),
            hover_bottom: Rgba::rgb(128, 90, 36),
            pressed_top: Rgba::rgb(112, 78, 30),
            pressed_bottom: Rgba::rgb(150, 108, 44),
            chosen_top: Rgba::rgb(206, 156, 70),
            chosen_bottom: Rgba::rgb(128, 90, 36),
            edge: Rgba::rgb(9, 8, 7),
            rim,
            rim_hover: rim,
            inner: Rgba::black(70),
            text,
            text_hover: text,
            text_chosen: text,
            font: Font::Display,
            text_size: skin::MAIN_BUTTON_TEXT,
            text_shadow: true,
            radius: 4.0,
            cross: false,
        }
    }

    /// A small hollow with a cross.
    fn close() -> Self {
        let top = Rgba::rgb(15, 13, 11);
        let hover = Rgba::rgb(66, 55, 40);
        Self {
            top,
            bottom: Rgba::rgb(41, 36, 30),
            hover_top: top,
            hover_bottom: hover,
            pressed_top: top,
            pressed_bottom: hover,
            chosen_top: top,
            chosen_bottom: hover,
            edge: Rgba::rgb(9, 8, 7),
            text: Rgba::rgb(168, 158, 140),
            text_hover: Rgba::rgb(255, 214, 92),
            text_chosen: Rgba::rgb(255, 214, 92),
            radius: 4.0,
            cross: true,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarLook {
    /// The dark band around the bar.
    pub edge: Rgba,
    pub rim: Rgba,
    /// The empty part goes from `groove_top` to `groove_bottom`.
    pub groove_top: Rgba,
    pub groove_bottom: Rgba,
    /// The opacity of the shine on the upper part of what is filled.
    pub gloss: u8,
    pub text: Rgba,
}

impl Default for BarLook {
    fn default() -> Self {
        Self {
            edge: Rgba::rgb(9, 8, 7),
            rim: Rgba::rgb(84, 68, 44),
            groove_top: Rgba::rgb(9, 8, 7),
            groove_bottom: Rgba::rgb(32, 28, 24),
            gloss: 30,
            text: Rgba::rgb(255, 255, 255),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DividerLook {
    /// The line fades out to both ends.
    pub line: Rgba,
    pub thickness: f32,
    /// The diamond in the middle. Size 0: none, and the line is whole.
    pub diamond: Rgba,
    pub diamond_size: f32,
}

impl Default for DividerLook {
    fn default() -> Self {
        Self {
            line: Rgba::rgb(134, 106, 62),
            thickness: 1.0,
            diamond: Rgba::rgb(214, 176, 104),
            diamond_size: 4.0,
        }
    }
}

/// Which elements a style is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sort {
    Frame,
    Button,
    Bar,
    Divider,
}

impl Sort {
    pub const ALL: [Self; 4] = [Self::Frame, Self::Button, Self::Bar, Self::Divider];

    pub fn label(self) -> &'static str {
        match self {
            Self::Frame => "Frames",
            Self::Button => "Buttons",
            Self::Bar => "Bars",
            Self::Divider => "Dividers",
        }
    }

    /// The style of an element that names none. It cannot be removed.
    pub fn usual(self) -> &'static str {
        match self {
            Self::Frame => PANEL,
            Self::Button => PLAIN,
            Self::Bar | Self::Divider => DEFAULT,
        }
    }
}

/// All styles, by name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Styles {
    pub frames: BTreeMap<String, FrameLook>,
    pub buttons: BTreeMap<String, ButtonLook>,
    pub bars: BTreeMap<String, BarLook>,
    pub dividers: BTreeMap<String, DividerLook>,
}

static BUILT_IN: LazyLock<Styles> = LazyLock::new(Styles::built_in);

impl Default for Styles {
    fn default() -> Self {
        Self::built_in()
    }
}

impl Styles {
    /// The styles the game was built with.
    pub fn built_in() -> Self {
        let plate = FrameLook {
            top: Rgba::black(150),
            bottom: Rgba::black(150),
            edge: Rgba::NONE,
            edge_width: 0.0,
            rim: Rgba::black(120),
            inner: Rgba::NONE,
            highlight: 0,
            corners: Rgba::NONE,
            corner_reach: 0.0,
            radius: 3.0,
            shadow: 0,
        };
        let slot = FrameLook {
            top: Rgba::rgb(15, 13, 11),
            bottom: Rgba::rgb(41, 36, 30),
            edge_width: 1.5,
            rim: Rgba::rgb(84, 68, 44),
            inner: Rgba::NONE,
            highlight: 0,
            corners: Rgba::NONE,
            corner_reach: 0.0,
            shadow: 0,
            ..FrameLook::default()
        };
        let named = |name: &str| name.to_owned();
        Self {
            frames: BTreeMap::from([
                (named(PANEL), FrameLook::default()),
                (named("plate"), plate),
                (named("slot"), slot),
            ]),
            buttons: BTreeMap::from([
                (named(PLAIN), ButtonLook::default()),
                (named("main"), ButtonLook::main()),
                (named("confirm"), ButtonLook::coloured((50, 110, 52))),
                (named("danger"), ButtonLook::coloured((140, 40, 32))),
                (named("close"), ButtonLook::close()),
            ]),
            bars: BTreeMap::from([(named(DEFAULT), BarLook::default())]),
            dividers: BTreeMap::from([(named(DEFAULT), DividerLook::default())]),
        }
    }

    /// Reads the text of a styles file. Styles of the game that the file
    /// leaves out are there as built.
    pub fn parse(text: &str) -> Result<Self, String> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Stored {
            frames: BTreeMap<String, FrameLook>,
            buttons: BTreeMap<String, ButtonLook>,
            bars: BTreeMap<String, BarLook>,
            dividers: BTreeMap<String, DividerLook>,
        }
        let stored: Stored = serde_json::from_str(text).map_err(|error| error.to_string())?;
        let mut styles = Self::built_in();
        styles.frames.extend(stored.frames);
        styles.buttons.extend(stored.buttons);
        styles.bars.extend(stored.bars);
        styles.dividers.extend(stored.dividers);
        Ok(styles)
    }

    /// As the editor saves it.
    pub fn to_text(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).unwrap_or_default();
        text.push('\n');
        text
    }

    pub fn frame(&self, name: &str) -> &FrameLook {
        let found = self.frames.get(name).or_else(|| self.frames.get(PANEL));
        found.unwrap_or_else(|| &BUILT_IN.frames[PANEL])
    }

    pub fn button(&self, name: &str) -> &ButtonLook {
        let found = self.buttons.get(name).or_else(|| self.buttons.get(PLAIN));
        found.unwrap_or_else(|| &BUILT_IN.buttons[PLAIN])
    }

    pub fn bar(&self, name: &str) -> &BarLook {
        let found = self.bars.get(name).or_else(|| self.bars.get(DEFAULT));
        found.unwrap_or_else(|| &BUILT_IN.bars[DEFAULT])
    }

    pub fn divider(&self, name: &str) -> &DividerLook {
        let found = self.dividers.get(name);
        let found = found.or_else(|| self.dividers.get(DEFAULT));
        found.unwrap_or_else(|| &BUILT_IN.dividers[DEFAULT])
    }

    pub fn names(&self, sort: Sort) -> Vec<String> {
        match sort {
            Sort::Frame => self.frames.keys().cloned().collect(),
            Sort::Button => self.buttons.keys().cloned().collect(),
            Sort::Bar => self.bars.keys().cloned().collect(),
            Sort::Divider => self.dividers.keys().cloned().collect(),
        }
    }

    pub fn has(&self, sort: Sort, name: &str) -> bool {
        match sort {
            Sort::Frame => self.frames.contains_key(name),
            Sort::Button => self.buttons.contains_key(name),
            Sort::Bar => self.bars.contains_key(name),
            Sort::Divider => self.dividers.contains_key(name),
        }
    }

    /// Whether the game was built with this style: it can be changed and put
    /// back, but not removed.
    pub fn is_built_in(sort: Sort, name: &str) -> bool {
        BUILT_IN.has(sort, name)
    }

    /// A copy of `from` under a new name. Returns the name, or `None` if
    /// there is no such style.
    pub fn copy(&mut self, sort: Sort, from: &str) -> Option<String> {
        let name = (2..)
            .map(|number| format!("{from}_{number}"))
            .find(|name| !self.has(sort, name))?;
        match sort {
            Sort::Frame => {
                let look = self.frames.get(from)?.clone();
                self.frames.insert(name.clone(), look);
            }
            Sort::Button => {
                let look = self.buttons.get(from)?.clone();
                self.buttons.insert(name.clone(), look);
            }
            Sort::Bar => {
                let look = self.bars.get(from)?.clone();
                self.bars.insert(name.clone(), look);
            }
            Sort::Divider => {
                let look = self.dividers.get(from)?.clone();
                self.dividers.insert(name.clone(), look);
            }
        }
        Some(name)
    }

    /// Removes a style, or puts one of the game back as it was built.
    pub fn remove(&mut self, sort: Sort, name: &str) {
        match sort {
            Sort::Frame => match BUILT_IN.frames.get(name) {
                Some(look) => drop(self.frames.insert(name.to_owned(), look.clone())),
                None => drop(self.frames.remove(name)),
            },
            Sort::Button => match BUILT_IN.buttons.get(name) {
                Some(look) => drop(self.buttons.insert(name.to_owned(), look.clone())),
                None => drop(self.buttons.remove(name)),
            },
            Sort::Bar => match BUILT_IN.bars.get(name) {
                Some(look) => drop(self.bars.insert(name.to_owned(), look.clone())),
                None => drop(self.bars.remove(name)),
            },
            Sort::Divider => match BUILT_IN.dividers.get(name) {
                Some(look) => drop(self.dividers.insert(name.to_owned(), look.clone())),
                None => drop(self.dividers.remove(name)),
            },
        }
    }

    /// Gives a style another name. Says no if the name is taken or the style
    /// is one of the game.
    pub fn rename(&mut self, sort: Sort, from: &str, to: &str) -> bool {
        if to.is_empty() || self.has(sort, to) || Self::is_built_in(sort, from) {
            return false;
        }
        fn moved<T>(map: &mut BTreeMap<String, T>, from: &str, to: &str) -> bool {
            let Some(look) = map.remove(from) else {
                return false;
            };
            map.insert(to.to_owned(), look);
            true
        }
        match sort {
            Sort::Frame => moved(&mut self.frames, from, to),
            Sort::Button => moved(&mut self.buttons, from, to),
            Sort::Bar => moved(&mut self.bars, from, to),
            Sort::Divider => moved(&mut self.dividers, from, to),
        }
    }
}

fn key() -> egui::Id {
    egui::Id::unique("interface styles")
}

/// The styles that screens are drawn with now.
pub fn current(ctx: &egui::Context) -> Arc<Styles> {
    let known = ctx.data(|d| d.get_temp::<Arc<Styles>>(key()));
    known.unwrap_or_else(|| Arc::new(BUILT_IN.clone()))
}

/// Draws every screen with these styles from now on.
pub fn set(ctx: &egui::Context, styles: Arc<Styles>) {
    ctx.data_mut(|d| d.insert_temp(key(), styles));
}

/// How often the file is looked at.
const INTERVAL: Duration = Duration::from_millis(400);

struct Watched {
    path: Option<PathBuf>,
    changed: Option<SystemTime>,
    looked: Instant,
}

/// Reads the styles of the game from their file, and again whenever the
/// file changes: what the editor saves shows in the running game at once.
/// Cheap; call every frame. Returns why a changed file could not be used:
/// the last good styles stay then.
pub fn refresh(ctx: &egui::Context) -> Option<String> {
    let id = egui::Id::unique("interface styles file");
    let watched = ctx.data_mut(|d| {
        let new = || {
            Arc::new(Mutex::new(Watched {
                path: locate(FILE),
                changed: None,
                looked: Instant::now() - INTERVAL,
            }))
        };
        d.get_temp_mut_or_insert_with(id, new).clone()
    });
    let mut watched = watched.lock().ok()?;
    if watched.looked.elapsed() < INTERVAL {
        return None;
    }
    watched.looked = Instant::now();
    let path = watched.path.clone()?;
    let changed = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    if changed.is_none() || changed == watched.changed {
        return None;
    }
    watched.changed = changed;
    let read = std::fs::read_to_string(&path).map_err(|error| error.to_string());
    match read.and_then(|text| Styles::parse(&text)) {
        Ok(styles) => {
            set(ctx, Arc::new(styles));
            None
        }
        Err(problem) => Some(format!("{}: {problem}", path.display())),
    }
}

/// A rectangle from one colour at the top to another at the bottom.
fn fill(painter: &Painter, rect: Rect, radius: f32, top: Rgba, bottom: Rgba, rounded: bool) {
    if top == bottom || rounded {
        if top.shown() {
            painter.rect_filled(rect, radius, top.color());
        }
        if top != bottom {
            // Rounded and in two colours: the lower one fades in.
            let lower = rect.shrink(radius.min(rect.height() * 0.5));
            painter.add(skin::gradient(lower, Color32::TRANSPARENT, bottom.color()));
        }
    } else {
        painter.add(skin::gradient(rect, top.color(), bottom.color()));
    }
}

/// Draws a frame.
pub fn frame(painter: &Painter, rect: Rect, look: &FrameLook) {
    if look.shadow > 0 {
        let shadow = Shadow {
            offset: [0, 5],
            blur: 22,
            spread: 0,
            color: Color32::from_black_alpha(look.shadow),
        };
        painter.add(shadow.as_shape(rect, look.radius));
    }
    let banded = look.edge.shown() && look.edge_width > 0.0;
    let inside = if banded {
        painter.rect_filled(rect, look.radius, look.edge.color());
        rect.shrink(look.edge_width)
    } else {
        rect
    };
    fill(painter, inside, look.radius, look.top, look.bottom, !banded);
    if look.rim.shown() {
        let at = if banded {
            rect.shrink(look.edge_width * 0.5)
        } else {
            rect
        };
        let rim = Stroke::new(1.0, look.rim.color());
        let radius = (look.radius - 1.0).max(0.0);
        painter.rect_stroke(at, radius, rim, StrokeKind::Inside);
    }
    if look.inner.shown() {
        let inner = Stroke::new(1.0, look.inner.color());
        let radius = (look.radius - 2.0).max(0.0);
        painter.rect_stroke(inside, radius, inner, StrokeKind::Inside);
    }
    if look.highlight > 0 {
        let light = Stroke::new(1.0, Color32::from_white_alpha(look.highlight));
        let ends = [
            inside.left_top() + vec2(10.0, 1.5),
            inside.right_top() + vec2(-10.0, 1.5),
        ];
        painter.line_segment(ends, light);
    }
    if look.corners.shown() && look.corner_reach > 0.0 {
        let reach = look.corner_reach.min(rect.height() * 0.3);
        for (corner, x, y) in [
            (rect.left_top(), 1.0, 1.0),
            (rect.right_top(), -1.0, 1.0),
            (rect.right_bottom(), -1.0, -1.0),
            (rect.left_bottom(), 1.0, -1.0),
        ] {
            let at = corner + vec2(x, y);
            let points = vec![at + vec2(x * reach, 0.0), at, at + vec2(0.0, y * reach)];
            painter.add(Shape::line(points, Stroke::new(2.0, look.corners.color())));
        }
    }
}

/// What the mouse and the game do with a button right now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pressing {
    pub hovered: bool,
    pub down: bool,
    pub chosen: bool,
}

/// Draws a button with its words.
pub fn button(painter: &Painter, rect: Rect, text: &str, look: &ButtonLook, now: Pressing) {
    let (top, bottom) = if now.down {
        (look.pressed_top, look.pressed_bottom)
    } else if now.chosen {
        (look.chosen_top, look.chosen_bottom)
    } else if now.hovered {
        (look.hover_top, look.hover_bottom)
    } else {
        (look.top, look.bottom)
    };
    let banded = look.edge.shown();
    let face = if banded {
        painter.rect_filled(rect, look.radius, look.edge.color());
        rect.shrink(1.5)
    } else {
        rect
    };
    fill(painter, face, look.radius, top, bottom, !banded);
    let lit = now.hovered || now.down;
    let rim = if lit { look.rim_hover } else { look.rim };
    let radius = (look.radius - 1.0).max(0.0);
    if rim.shown() {
        let rim = Stroke::new(1.0, rim.color());
        painter.rect_stroke(face, radius, rim, StrokeKind::Inside);
    }
    if look.inner.shown() {
        let inner = Stroke::new(1.0, look.inner.color());
        painter.rect_stroke(face.shrink(1.0), radius, inner, StrokeKind::Inside);
    }
    let color = if now.chosen {
        look.text_chosen
    } else if lit {
        look.text_hover
    } else {
        look.text
    };
    let color = color.color();
    if look.cross {
        let reach = (rect.size().min_elem() * 0.2).max(3.0);
        for side in [-1.0, 1.0] {
            let arm = vec2(reach, reach * side);
            let ends = [rect.center() - arm, rect.center() + arm];
            painter.line_segment(ends, Stroke::new(2.0, color));
        }
        return;
    }
    let font = match look.font {
        Font::Body => FontId::proportional(look.text_size),
        Font::Display => skin::display(painter.ctx(), look.text_size),
    };
    let at = rect.center() + vec2(0.0, skin::middle_shift(painter, &font));
    if look.text_shadow {
        skin::shadowed(painter, at, Align2::CENTER_CENTER, text, font, color);
    } else {
        painter.text(at, Align2::CENTER_CENTER, text, font, color);
    }
}

/// Draws a bar in its groove. `part` is how much of it is filled, 0..1.
pub fn bar(painter: &Painter, rect: Rect, part: f32, text: &str, color: Color32, look: &BarLook) {
    let round = (rect.height() * 0.25).min(3.0);
    let around = rect.expand(1.5);
    if look.edge.shown() {
        painter.rect_filled(around, round + 1.0, look.edge.color());
    }
    let (top, bottom) = (look.groove_top.color(), look.groove_bottom.color());
    painter.add(skin::gradient(rect, top, bottom));
    let part = part.clamp(0.0, 1.0);
    if part > 0.0 {
        let filled = Rect::from_min_size(rect.min, vec2(rect.width() * part, rect.height()));
        let (light, dark) = (skin::shade(color, 1.3), skin::shade(color, 0.62));
        painter.add(skin::gradient(filled, light, dark));
        let gloss = filled.with_max_y(filled.top() + filled.height() * 0.42);
        painter.rect_filled(gloss, 0.0, Color32::from_white_alpha(look.gloss));
        if part < 1.0 && filled.width() > 2.0 {
            let end = Stroke::new(1.0, Color32::from_white_alpha(110));
            painter.vline(filled.right() - 0.5, filled.y_range(), end);
        }
    }
    if look.rim.shown() {
        let rim = Stroke::new(1.0, look.rim.color());
        painter.rect_stroke(around, round + 1.0, rim, StrokeKind::Outside);
    }
    if !text.is_empty() {
        let font = FontId::proportional((rect.height() - 5.0).clamp(11.0, 16.0));
        let at = rect.center();
        let color = look.text.color();
        skin::shadowed(painter, at, Align2::CENTER_CENTER, text, font, color);
    }
}

/// Draws the line of a divider through the middle of `rect`.
pub fn divider(painter: &Painter, rect: Rect, look: &DividerLook) {
    let center = rect.center();
    let half = rect.width() * 0.5;
    let diamond = look.diamond.shown() && look.diamond_size > 0.0;
    let gap = if diamond {
        look.diamond_size + 5.0
    } else {
        0.0
    };
    let thick = look.thickness.max(0.5) * 0.5;
    let line = |from: f32, to: f32| {
        Rect::from_min_max(
            egui::pos2(center.x + from.min(to), center.y - thick),
            egui::pos2(center.x + from.max(to), center.y + thick),
        )
    };
    let metal = look.line.color();
    if look.line.shown() {
        let clear = Color32::TRANSPARENT;
        painter.add(skin::sideways(line(-half, -gap), clear, metal));
        painter.add(skin::sideways(line(gap, half), metal, clear));
    }
    if diamond {
        let reach = look.diamond_size;
        let points = vec![
            center - vec2(reach, 0.0),
            center - vec2(0.0, reach),
            center + vec2(reach, 0.0),
            center + vec2(0.0, reach),
        ];
        let fill = look.diamond.color();
        painter.add(Shape::convex_polygon(points, fill, Stroke::NONE));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_changes_and_adds_but_never_takes_away() {
        let text = r#"{"buttons": {"plain": {"text_size": 30.0}, "ghost": {"radius": 9.0}}}"#;
        let styles = Styles::parse(text).unwrap();
        assert_eq!(styles.button("plain").text_size, 30.0);
        assert_eq!(styles.button("ghost").radius, 9.0);
        // What the file leaves out is as built.
        assert_eq!(styles.button("main"), BUILT_IN.button("main"));
        assert_eq!(styles.frame("panel"), &FrameLook::default());
        // An unknown name looks like the usual style.
        assert_eq!(styles.button("nothing").text_size, 30.0);
        assert_eq!(Styles::parse(&styles.to_text()).unwrap(), styles);
    }

    #[test]
    fn styles_are_copied_renamed_and_removed() {
        let mut styles = Styles::built_in();
        let copy = styles.copy(Sort::Button, "main").unwrap();
        assert_eq!(copy, "main_2");
        assert!(styles.rename(Sort::Button, &copy, "big"));
        assert!(!styles.rename(Sort::Button, "main", "other"));
        assert!(!styles.rename(Sort::Button, "big", "plain"));
        styles.buttons.get_mut("main").unwrap().text_size = 40.0;
        // One of the game goes back to how it was built; an own one goes.
        styles.remove(Sort::Button, "main");
        styles.remove(Sort::Button, "big");
        assert_eq!(styles, Styles::built_in());
    }

    #[test]
    fn the_styles_file_is_sound() {
        let Some(path) = locate(FILE) else {
            return;
        };
        let text = std::fs::read_to_string(path).unwrap();
        let styles = Styles::parse(&text).unwrap();
        assert_eq!(styles.to_text(), text, "not as the editor saves it");
    }
}
