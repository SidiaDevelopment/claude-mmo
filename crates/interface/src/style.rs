//! The looks of images, by name: boxes and lines, and a few fixed shapes.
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
use engine::egui::{self, vec2, Color32, Painter, Rect, Shape, Stroke, StrokeKind};
use serde::{Deserialize, Serialize};

use crate::file::locate;
use crate::skin;

/// Where the styles are, from the folder of the game.
pub const FILE: &str = "assets/ui/styles.json";

/// The style of a frame that names none.
pub const PANEL: &str = "panel";
/// The line that names no other look.
pub const DIVIDER: &str = "divider";
/// Fixed shapes that an image can name as its look.
pub const COIN: &str = "coin";
pub const CROSS: &str = "cross";
pub const MEDALLION: &str = "medallion";
pub const FIXED: [&str; 3] = [COIN, CROSS, MEDALLION];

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

    /// This colour with `over` laid over it, as much as `over` is opaque.
    /// What is not there stays away.
    pub fn under(self, over: Rgba) -> Self {
        if !self.shown() {
            return self;
        }
        let part = f32::from(over.0[3]) / 255.0;
        let mix =
            |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * part).round() as u8;
        let [r, g, b, a] = self.0;
        Self([mix(r, over.0[0]), mix(g, over.0[1]), mix(b, over.0[2]), a])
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
    /// The opacity of a shine on the upper part.
    pub gloss: u8,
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
            gloss: 0,
        }
    }
}

impl FrameLook {
    /// Nothing but a dark band: to start another look from.
    fn bare() -> Self {
        Self {
            top: Rgba::NONE,
            bottom: Rgba::NONE,
            edge: Rgba::rgb(9, 8, 7),
            edge_width: 0.0,
            rim: Rgba::NONE,
            inner: Rgba::NONE,
            highlight: 0,
            corners: Rgba::NONE,
            corner_reach: 0.0,
            radius: 0.0,
            shadow: 0,
            gloss: 0,
        }
    }

    /// The face of a button.
    fn face(top: Rgba, bottom: Rgba, radius: f32) -> Self {
        Self {
            top,
            bottom,
            edge: Rgba::NONE,
            rim: Rgba::rgb(84, 68, 44),
            radius,
            ..Self::bare()
        }
    }
}

/// What an image is drawn as.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look<'a> {
    Box(&'a FrameLook),
    Line(&'a DividerLook),
    Coin,
    /// Two crossed lines in the colour of the image.
    Cross,
    /// The round plate of a badge.
    Medallion,
}

/// What a button lays over its image and its label while the mouse is on it,
/// while it is pressed and while what it stands for is chosen. The opacity
/// of a colour is how much of it is laid over; 0 leaves them as they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tints {
    pub hover: Rgba,
    pub pressed: Rgba,
    pub chosen: Rgba,
    pub label_hover: Rgba,
    pub label_chosen: Rgba,
}

impl Default for Tints {
    fn default() -> Self {
        Self {
            hover: Rgba([255, 236, 190, 40]),
            pressed: Rgba::black(70),
            chosen: Rgba([214, 150, 40, 90]),
            label_hover: Rgba([255, 255, 255, 200]),
            label_chosen: Rgba::rgb(214, 176, 104),
        }
    }
}

impl Tints {
    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    /// What is laid over the image now.
    pub fn image(&self, now: Pressing) -> Rgba {
        if now.down {
            self.pressed
        } else if now.chosen {
            self.chosen
        } else if now.hovered {
            self.hover
        } else {
            Rgba::NONE
        }
    }

    /// What is laid over the label now.
    pub fn label(&self, now: Pressing) -> Rgba {
        if now.chosen {
            self.label_chosen
        } else if now.hovered || now.down {
            self.label_hover
        } else {
            Rgba::NONE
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
    Divider,
}

impl Sort {
    pub const ALL: [Self; 2] = [Self::Frame, Self::Divider];

    pub fn label(self) -> &'static str {
        match self {
            Self::Frame => "Boxes",
            Self::Divider => "Lines",
        }
    }

    /// The style of an element that names none. It cannot be removed.
    pub fn usual(self) -> &'static str {
        match self {
            Self::Frame => PANEL,
            Self::Divider => DIVIDER,
        }
    }
}

/// All styles, by name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Styles {
    pub frames: BTreeMap<String, FrameLook>,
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
            gloss: 0,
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
        let groove = FrameLook {
            top: Rgba::rgb(9, 8, 7),
            bottom: Rgba::rgb(32, 28, 24),
            edge_width: 1.5,
            rim: Rgba::rgb(84, 68, 44),
            radius: 3.0,
            ..FrameLook::bare()
        };
        // An image gives it its colour.
        let bar_fill = FrameLook {
            top: Rgba::rgb(190, 190, 190),
            bottom: Rgba::rgb(90, 90, 90),
            edge: Rgba::NONE,
            radius: 0.0,
            gloss: 30,
            ..FrameLook::bare()
        };
        let plain = Rgba::rgb(54, 46, 37);
        let confirm = Rgba::rgb(50, 110, 52);
        let danger = Rgba::rgb(140, 40, 32);
        let main = FrameLook {
            edge: Rgba::rgb(9, 8, 7),
            edge_width: 1.5,
            rim: Rgba::rgb(240, 204, 128),
            inner: Rgba::black(70),
            ..FrameLook::face(Rgba::rgb(176, 130, 56), Rgba::rgb(104, 72, 28), 4.0)
        };
        let close = FrameLook {
            edge: Rgba::rgb(9, 8, 7),
            edge_width: 1.5,
            ..FrameLook::face(Rgba::rgb(15, 13, 11), Rgba::rgb(41, 36, 30), 4.0)
        };
        let named = |name: &str| name.to_owned();
        Self {
            frames: BTreeMap::from([
                (named(PANEL), FrameLook::default()),
                (named("plate"), plate),
                (named("slot"), slot),
                (named("groove"), groove),
                (named("bar_fill"), bar_fill),
                (named("button"), FrameLook::face(plain, plain, 3.0)),
                (named("main_button"), main),
                (
                    named("confirm_button"),
                    FrameLook::face(confirm, confirm, 3.0),
                ),
                (named("danger_button"), FrameLook::face(danger, danger, 3.0)),
                (named("close_button"), close),
            ]),
            dividers: BTreeMap::from([(named(DIVIDER), DividerLook::default())]),
        }
    }

    /// Reads the text of a styles file. Styles of the game that the file
    /// leaves out are there as built.
    pub fn parse(text: &str) -> Result<Self, String> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Stored {
            frames: BTreeMap<String, FrameLook>,
            dividers: BTreeMap<String, DividerLook>,
        }
        let stored: Stored = serde_json::from_str(text).map_err(|error| error.to_string())?;
        let mut styles = Self::built_in();
        styles.frames.extend(stored.frames);
        styles.dividers.extend(stored.dividers);
        Ok(styles)
    }

    /// As the editor saves it.
    pub fn to_text(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).unwrap_or_default();
        text.push('\n');
        text
    }

    /// The look an image names: a fixed shape, a box or a line. An unknown
    /// name is the usual box.
    pub fn look(&self, name: &str) -> Look<'_> {
        match name {
            COIN => Look::Coin,
            CROSS => Look::Cross,
            MEDALLION => Look::Medallion,
            _ => match (self.frames.get(name), self.dividers.get(name)) {
                (None, Some(line)) => Look::Line(line),
                _ => Look::Box(self.frame(name)),
            },
        }
    }

    /// All names an image can have as its look.
    pub fn looks(&self) -> Vec<String> {
        let mut names = self.names(Sort::Frame);
        names.extend(self.names(Sort::Divider));
        names.extend(FIXED.map(str::to_owned));
        names
    }

    /// Which sort a look is of; `None`: a fixed shape or nothing.
    pub fn sort_of(&self, name: &str) -> Option<Sort> {
        Sort::ALL.into_iter().find(|sort| self.has(*sort, name))
    }

    pub fn frame(&self, name: &str) -> &FrameLook {
        let found = self.frames.get(name).or_else(|| self.frames.get(PANEL));
        found.unwrap_or_else(|| &BUILT_IN.frames[PANEL])
    }

    pub fn divider(&self, name: &str) -> &DividerLook {
        let found = self.dividers.get(name);
        let found = found.or_else(|| self.dividers.get(DIVIDER));
        found.unwrap_or_else(|| &BUILT_IN.dividers[DIVIDER])
    }

    pub fn names(&self, sort: Sort) -> Vec<String> {
        match sort {
            Sort::Frame => self.frames.keys().cloned().collect(),
            Sort::Divider => self.dividers.keys().cloned().collect(),
        }
    }

    pub fn has(&self, sort: Sort, name: &str) -> bool {
        match sort {
            Sort::Frame => self.frames.contains_key(name),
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

/// Draws a box. `over` is laid over its colours; `color` takes the place of
/// its fill: as it is if the fill is one colour, from lighter to darker if
/// it is two.
pub fn frame(painter: &Painter, rect: Rect, look: &FrameLook, over: Rgba, color: Option<Color32>) {
    let (top, bottom) = match color {
        None => (look.top, look.bottom),
        Some(color) => {
            let own = |color: Color32| {
                let [r, g, b, a] = color.to_srgba_unmultiplied();
                Rgba([r, g, b, a])
            };
            if look.top == look.bottom {
                (own(color), own(color))
            } else {
                (own(skin::shade(color, 1.3)), own(skin::shade(color, 0.62)))
            }
        }
    };
    let (top, bottom) = (top.under(over), bottom.under(over));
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
    fill(painter, inside, look.radius, top, bottom, !banded);
    if look.gloss > 0 {
        let upper = inside.with_max_y(inside.top() + inside.height() * 0.42);
        painter.rect_filled(upper, 0.0, Color32::from_white_alpha(look.gloss));
    }
    if look.rim.shown() {
        let at = if banded {
            rect.shrink(look.edge_width * 0.5)
        } else {
            rect
        };
        let rim = Stroke::new(1.0, look.rim.under(over).color());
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
        let text = r#"{"frames": {"panel": {"radius": 30.0}, "ghost": {"radius": 9.0}}}"#;
        let styles = Styles::parse(text).unwrap();
        assert_eq!(styles.frame("panel").radius, 30.0);
        assert_eq!(styles.frame("ghost").radius, 9.0);
        // What the file leaves out is as built.
        assert_eq!(styles.frame("slot"), BUILT_IN.frame("slot"));
        assert_eq!(styles.look("divider"), Look::Line(&DividerLook::default()));
        assert_eq!(styles.look("coin"), Look::Coin);
        // An unknown name looks like the usual style.
        assert_eq!(styles.frame("nothing").radius, 30.0);
        assert_eq!(Styles::parse(&styles.to_text()).unwrap(), styles);
    }

    #[test]
    fn styles_are_copied_renamed_and_removed() {
        let mut styles = Styles::built_in();
        let copy = styles.copy(Sort::Frame, "slot").unwrap();
        assert_eq!(copy, "slot_2");
        assert!(styles.rename(Sort::Frame, &copy, "big"));
        assert!(!styles.rename(Sort::Frame, "slot", "other"));
        assert!(!styles.rename(Sort::Frame, "big", "panel"));
        styles.frames.get_mut("slot").unwrap().radius = 40.0;
        // One of the game goes back to how it was built; an own one goes.
        styles.remove(Sort::Frame, "slot");
        styles.remove(Sort::Frame, "big");
        assert_eq!(styles, Styles::built_in());
    }

    #[test]
    fn a_colour_is_laid_over_another() {
        let grey = Rgba::rgb(100, 100, 100);
        assert_eq!(grey.under(Rgba::NONE), grey);
        assert_eq!(grey.under(Rgba::rgb(255, 0, 0)), Rgba::rgb(255, 0, 0));
        assert_eq!(grey.under(Rgba([200, 100, 0, 128])).0, [150, 100, 50, 255]);
        assert_eq!(Rgba::NONE.under(Rgba::rgb(255, 0, 0)), Rgba::NONE);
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
