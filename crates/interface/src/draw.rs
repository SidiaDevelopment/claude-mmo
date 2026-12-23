//! Draws a screen: in the game, where buttons work, and in the editor, where
//! nothing reacts.

use std::collections::HashMap;

use engine::egui::{self, vec2, Align2, Color32, FontId, Rect, Sense, Shape, Stroke, Ui};

use crate::screen::{join, Anchor, Element, Font, Kind, Layout, Screen};
use crate::skin;
use crate::style::{self, Look, Pressing, Rgba};

/// The values of the game that a screen shows, by name.
pub trait Source {
    fn text(&self, key: &str) -> Option<String>;
    /// 0 to 1, for bars.
    fn part(&self, key: &str) -> Option<f32>;
    fn flag(&self, key: &str) -> Option<bool>;
    /// What the text element with this reference shows instead of its own
    /// words: for a text in the slot of a script.
    fn text_of(&self, _reference: &str) -> Option<String> {
        None
    }
}

/// A part that the game draws itself, and where the screen wants it.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub reference: String,
    pub part: String,
    pub rect: Rect,
    /// The point of `rect` that stays where it is when the part is bigger or
    /// smaller than the rectangle.
    pub anchor: Anchor,
}

impl Placed {
    /// An area that hangs where the screen wants the part.
    pub fn area(&self, id: &str) -> egui::Area {
        let align = self.anchor.align();
        egui::Area::new(egui::Id::unique(id))
            .pivot(align)
            .fixed_pos(align.pos_in_rect(&self.rect))
    }
}

/// What came of drawing a screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawn {
    pub game_parts: Vec<Placed>,
    /// The actions of the buttons that were clicked.
    pub actions: Vec<String>,
    /// The references of the buttons that were clicked, for scripts.
    pub clicked: Vec<String>,
}

impl Drawn {
    pub fn part(&self, name: &str) -> Option<&Placed> {
        self.game_parts.iter().find(|c| c.part == name)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Live,
    Design,
}

/// Draws a part of the game where the screen has it.
pub type Body<'a> = &'a mut dyn FnMut(&mut Ui, &Placed);

struct Pass<'a, 'b> {
    layout: &'a Layout,
    source: &'a dyn Source,
    mode: Mode,
    drawn: Drawn,
    /// Draws the parts of the game at once, in front of what they are in.
    /// Without it they are only listed in `drawn`.
    body: Option<Body<'b>>,
    /// What the buttons drawn so far do to the elements that show them, by
    /// the reference of the element.
    worn: HashMap<String, Worn>,
    /// How much of their width the fills of the bars drawn so far show.
    cut: HashMap<String, f32>,
}

/// What a button does to its image or its label in this frame.
#[derive(Clone, Copy)]
struct Worn {
    over: Rgba,
    /// The button does not work now.
    faded: bool,
}

/// How a screen is put on the window by [`live_with`].
#[derive(Clone, Copy, Debug)]
pub struct Show {
    /// Windows are in the middle; what is over everything is in front.
    pub order: egui::Order,
    /// Moves everything, for the same screen several times below itself.
    pub shift: egui::Vec2,
    /// Tells apart the same screen shown several times.
    pub instance: usize,
}

impl Default for Show {
    fn default() -> Self {
        Self {
            order: egui::Order::Middle,
            shift: egui::Vec2::ZERO,
            instance: 0,
        }
    }
}

/// Draws the screen over the whole window, for the game. The parts of the
/// game are listed for the caller to draw.
pub fn live(ctx: &egui::Context, screen: &Screen, source: &dyn Source) -> Drawn {
    areas(ctx, screen, source, Show::default(), None)
}

/// Draws the screen over the whole window, and with `body` the parts of the
/// game in it: in front of the frame they are in, and behind what comes
/// after them. Returns the buttons that were clicked.
pub fn live_with(
    ctx: &egui::Context,
    screen: &Screen,
    source: &dyn Source,
    show: Show,
    body: Body,
) -> Drawn {
    areas(ctx, screen, source, show, Some(body))
}

fn areas(
    ctx: &egui::Context,
    screen: &Screen,
    source: &dyn Source,
    show: Show,
    body: Option<Body>,
) -> Drawn {
    let layout = screen.layout(ctx.content_rect().translate(show.shift));
    let listed = body.is_none();
    let mut pass = Pass {
        layout: &layout,
        source,
        mode: Mode::Live,
        drawn: Drawn::default(),
        body,
        worn: HashMap::new(),
        cut: HashMap::new(),
    };
    for element in &screen.elements {
        if !pass.shown(element) {
            continue;
        }
        let Some(rect) = layout.rect(&element.name) else {
            continue;
        };
        if let (true, Kind::GamePart { part }) = (listed, &element.kind) {
            pass.place(&element.name, part, element, rect);
            continue;
        }
        let id = egui::Id::unique(("screen", &screen.name, &element.name, show.instance));
        let area = egui::Area::new(id).order(show.order).fixed_pos(rect.min);
        area.show(ctx, |ui| {
            if element.kind != Kind::Group {
                // The mouse on it does not reach the world.
                ui.allocate_rect(rect, Sense::click());
            }
            pass.element(ui, element, "");
        });
    }
    pass.drawn
}

/// Draws the screen into `area` of `ui`, for the game: on a sheet that
/// covers the window. See [`live_with`].
pub fn live_in(ui: &mut Ui, screen: &Screen, area: Rect, source: &dyn Source, body: Body) -> Drawn {
    let layout = screen.layout(area);
    let mut pass = Pass {
        layout: &layout,
        source,
        mode: Mode::Live,
        drawn: Drawn::default(),
        body: Some(body),
        worn: HashMap::new(),
        cut: HashMap::new(),
    };
    for element in &screen.elements {
        if !pass.shown(element) {
            continue;
        }
        if let (Some(rect), false) = (layout.rect(&element.name), element.kind == Kind::Group) {
            // A click on it is not one on the sheet behind.
            let id = ui.scope_id().with(("top", &element.name));
            ui.interact(rect, id, Sense::click());
        }
        pass.element(ui, element, "");
    }
    pass.drawn
}

/// Draws the screen into `area` of `ui` as it would look, for the editor.
/// Parts of the game are only outlined.
pub fn design(ui: &mut Ui, screen: &Screen, area: Rect, source: &dyn Source) -> Drawn {
    let layout = screen.layout(area);
    let mut pass = Pass {
        layout: &layout,
        source,
        mode: Mode::Design,
        drawn: Drawn::default(),
        body: None,
        worn: HashMap::new(),
        cut: HashMap::new(),
    };
    for element in &screen.elements {
        if pass.shown(element) {
            pass.element(ui, element, "");
        }
    }
    pass.drawn
}

impl Pass<'_, '_> {
    fn shown(&self, element: &Element) -> bool {
        element.visible.is_empty() || self.source.flag(&element.visible).unwrap_or(true)
    }

    fn place(&mut self, reference: &str, part: &str, element: &Element, rect: Rect) {
        self.drawn.game_parts.push(Placed {
            reference: reference.to_owned(),
            part: part.to_owned(),
            rect,
            anchor: element.anchor,
        });
    }

    fn element(&mut self, ui: &mut Ui, element: &Element, parent: &str) {
        let reference = join(parent, &element.name);
        let Some(mut rect) = self.layout.rect(&reference) else {
            return;
        };
        let whole = rect;
        if let Some(part) = self.cut.get(&reference) {
            rect.set_width(rect.width() * part);
        }
        let mut painter = ui.painter().clone();
        let worn = self.worn.get(&reference).copied();
        if worn.is_some_and(|worn| worn.faded) {
            painter.set_opacity(0.45);
        }
        let over = worn.map_or(Rgba::NONE, |worn| worn.over);
        let tinted = |color: Color32| {
            let [r, g, b, a] = color.to_srgba_unmultiplied();
            Rgba([r, g, b, a]).under(over).color()
        };
        let styles = style::current(ui.ctx());
        let id = ui.scope_id().with(("element", &reference));
        let mut hint_given = false;
        match &element.kind {
            Kind::Group | Kind::Instance { .. } => {}
            Kind::Image { .. } if rect.width() <= 0.0 => {}
            Kind::Image {
                picture,
                borders,
                color,
                ..
            } if !picture.is_empty() => {
                let tint = tinted(color.map_or(Color32::WHITE, |color| color.color()));
                match crate::picture::get(ui.ctx(), picture) {
                    Some(texture) => crate::picture::draw(&painter, rect, &texture, *borders, tint),
                    // Seen in the editor, so that it can be put right.
                    None if self.mode == Mode::Design => {
                        outline(&painter, rect, &format!("no picture \"{picture}\""));
                    }
                    None => {}
                }
            }
            Kind::Image { look, color, .. } => {
                let color = color.map(|color| color.color());
                match styles.look(look) {
                    Look::Box(look) => style::frame(&painter, rect, look, over, color),
                    Look::Line(look) => style::divider(&painter, rect, look),
                    Look::Coin => skin::coin(&painter, rect.center(), rect.size().min_elem()),
                    Look::Medallion => {
                        let radius = rect.size().min_elem() * 0.5 - 3.0;
                        skin::medallion_plate(&painter, rect.center(), radius.max(4.0));
                    }
                    Look::Cross => {
                        let reach = (rect.size().min_elem() * 0.5).max(3.0);
                        let line = Stroke::new(2.0, tinted(color.unwrap_or(skin::TEXT)));
                        for side in [-1.0, 1.0] {
                            let arm = vec2(reach, reach * side);
                            painter.line_segment([rect.center() - arm, rect.center() + arm], line);
                        }
                    }
                }
            }
            Kind::Text {
                text,
                text_size,
                color,
                font,
                align,
                shadow,
                wrap,
            } => {
                let text = match self.source.text_of(&reference) {
                    Some(text) => text,
                    None => fill(text, self.source),
                };
                let font = match font {
                    Font::Body => FontId::proportional(*text_size),
                    Font::Display => skin::display(ui.ctx(), *text_size),
                };
                let align = align.align();
                let mut at = align.pos_in_rect(&rect);
                let color = tinted(color.color());
                if *wrap {
                    let mut job = egui::text::LayoutJob::simple(text, font, color, rect.width());
                    job.halign = align.x();
                    let lines = painter.layout_job(job);
                    // The lines of the text hang on `at.x` by their side.
                    let top = align.align_size_within_rect(lines.size(), rect).top();
                    painter.galley(egui::pos2(at.x, top), lines, color);
                    return self.rest(ui, element, &reference, rect, id, false);
                }
                if worn.is_some() && align.y() == egui::Align::Center {
                    // On a button the letters are in the middle, not their line.
                    at.y += skin::middle_shift(&painter, &font);
                }
                if *shadow {
                    skin::shadowed(&painter, at, align, &text, font, color);
                } else {
                    painter.text(at, align, text, font, color);
                }
            }
            Kind::Bar { value, fill } => {
                let part = self.source.part(value).unwrap_or(0.0).clamp(0.0, 1.0);
                if !fill.is_empty() {
                    self.cut.insert(fill.clone(), part);
                }
            }
            Kind::Button {
                action,
                selected,
                enabled,
                image,
                label,
                tints,
            } => {
                let chosen = self.source.flag(selected).unwrap_or(false);
                let enabled = enabled.is_empty() || self.source.flag(enabled).unwrap_or(true);
                let live = self.mode == Mode::Live && enabled;
                let response = live.then(|| {
                    let response = ui.interact(rect, id, Sense::click());
                    if response.clicked() {
                        self.drawn.clicked.push(reference.clone());
                        if !action.is_empty() {
                            self.drawn.actions.push(action.clone());
                        }
                    }
                    if element.hint.is_empty() {
                        response
                    } else {
                        response.on_hover_text(&element.hint)
                    }
                });
                hint_given = true;
                let now = Pressing {
                    hovered: response.as_ref().is_some_and(egui::Response::hovered),
                    down: response
                        .as_ref()
                        .is_some_and(egui::Response::is_pointer_button_down_on),
                    chosen,
                };
                if self.mode == Mode::Design && image.is_empty() && label.is_empty() {
                    // Nothing shows it yet: seen in the editor all the same.
                    let line = Stroke::new(1.0, Color32::from_white_alpha(150));
                    let corners = [
                        rect.left_top(),
                        rect.right_top(),
                        rect.right_bottom(),
                        rect.left_bottom(),
                        rect.left_top(),
                    ];
                    painter.extend(Shape::dashed_line(&corners, line, 5.0, 4.0));
                }
                let faded = !enabled;
                for (shown, over) in [(image, tints.image(now)), (label, tints.label(now))] {
                    if !shown.is_empty() {
                        self.worn.insert(shown.clone(), Worn { over, faded });
                    }
                }
            }
            Kind::GamePart { part } => {
                if self.mode == Mode::Design {
                    outline(&painter, rect, &format!("{part}\ndrawn by the game"));
                }
                if let Some(body) = self.body.as_mut() {
                    let placed = Placed {
                        reference: reference.clone(),
                        part: part.clone(),
                        rect,
                        anchor: element.anchor,
                    };
                    let builder = egui::UiBuilder::new().max_rect(rect).id_salt(&reference);
                    let mut child = ui.new_child(builder);
                    body(&mut child, &placed);
                } else {
                    self.place(&reference, part, element, rect);
                }
            }
        }
        self.rest(ui, element, &reference, whole, id, hint_given);
    }

    /// The hint of an element and what is in it.
    fn rest(
        &mut self,
        ui: &mut Ui,
        element: &Element,
        reference: &str,
        rect: Rect,
        id: egui::Id,
        hint_given: bool,
    ) {
        if self.mode == Mode::Live && !hint_given && !element.hint.is_empty() {
            ui.interact(rect, id.with("hint"), Sense::hover())
                .on_hover_text(&element.hint);
        }
        for child in &element.children {
            if self.shown(child) {
                self.element(ui, child, reference);
            }
        }
    }
}

/// Stands for a part that only the game can draw.
fn outline(painter: &egui::Painter, rect: Rect, name: &str) {
    painter.rect_filled(rect, 3.0, Color32::from_black_alpha(90));
    let line = Stroke::new(1.5, Color32::from_white_alpha(150));
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ];
    painter.extend(Shape::dashed_line(&corners, line, 8.0, 6.0));
    let size = (rect.height() * 0.3).clamp(12.0, 22.0);
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        name,
        FontId::proportional(size),
        Color32::from_white_alpha(210),
    );
}

/// Puts the values of the game in the places of their names in braces. A name
/// the game does not know stays as it is, to be seen.
pub fn fill(template: &str, source: &dyn Source) -> String {
    let mut filled = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        filled.push_str(&rest[..open]);
        let key = &rest[open + 1..open + close];
        match source.text(key) {
            Some(value) => filled.push_str(&value),
            None => filled.push_str(&rest[open..=open + close]),
        }
        rest = &rest[open + close + 1..];
    }
    filled.push_str(rest);
    filled
}

/// The names in braces in `template`.
pub fn keys(template: &str) -> Vec<&str> {
    let mut keys = Vec::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        keys.push(&rest[open + 1..open + close]);
        rest = &rest[open + close + 1..];
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud;

    #[test]
    fn values_take_the_place_of_their_names() {
        let sample = hud::sample();
        let text = fill("{player.name}, level {player.level}", &sample);
        assert_eq!(text, "Aldric, level 12");
        assert_eq!(fill("{nothing} {open", &sample), "{nothing} {open");
        assert_eq!(keys("a {b} c {d.e}"), ["b", "d.e"]);
    }

    #[test]
    fn the_editor_draws_the_screen_of_the_world() {
        let ctx = egui::Context::default();
        // A button is an instance of a component.
        let screen = crate::Components::located().expand(&hud::built_in());
        let mut drawn = Drawn::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let area = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(2560.0, 1440.0));
            drawn = design(ui, &screen, area, &hud::sample());
        });
        output.textures_delta.clear();
        for part in hud::GAME_PARTS {
            assert!(drawn.part(part.name).is_some(), "{}", part.name);
        }
        assert!(drawn.actions.is_empty());
    }

    #[test]
    fn a_click_on_a_button_reaches_its_script() {
        let ctx = egui::Context::default();
        // A button is an instance of a component.
        let screen = crate::Components::located().expand(&hud::built_in());
        let size = egui::vec2(2560.0, 1440.0);
        let at = screen
            .layout(Rect::from_min_size(egui::Pos2::ZERO, size))
            .rect("menu")
            .unwrap()
            .center();
        let mut time = 0.0;
        let mut frame = |events: Vec<egui::Event>| {
            time += 0.016;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut drawn = Drawn::default();
            let mut output =
                ctx.run_ui(input, |ui| drawn = live(ui.ctx(), &screen, &hud::sample()));
            output.textures_delta.clear();
            drawn
        };
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        // New areas take some frames to find their size and order.
        for _ in 0..4 {
            frame(vec![egui::Event::PointerMoved(at)]);
        }
        frame(vec![button(true)]);
        let drawn = frame(vec![button(false)]);
        // The button in the instance, which the script of the screen asks for.
        assert_eq!(drawn.clicked, ["menu/button"]);
        let script = <crate::script::Hud as crate::script::Bound>::of(&screen).unwrap();
        assert!(script.menu.clicked(&drawn.clicked));
        assert!(!script.help.clicked(&drawn.clicked));
    }
}
