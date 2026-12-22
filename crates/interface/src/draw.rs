//! Draws a screen: in the game, where buttons work, and in the editor, where
//! nothing reacts.

use engine::egui::{
    self, Align2, Color32, FontId, Rect, Sense, Shape, Stroke, StrokeKind, TextStyle, Ui,
};

use crate::screen::{join, Anchor, Element, Font, FrameStyle, Icon, Kind, Layout, Screen};
use crate::skin;

/// The values of the game that a screen shows, by name.
pub trait Source {
    fn text(&self, key: &str) -> Option<String>;
    /// 0 to 1, for bars.
    fn part(&self, key: &str) -> Option<f32>;
    fn flag(&self, key: &str) -> Option<bool>;
}

/// A part that the game draws itself, and where the screen wants it.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub reference: String,
    pub component: String,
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
    pub components: Vec<Placed>,
    /// The actions of the buttons that were clicked.
    pub actions: Vec<String>,
}

impl Drawn {
    pub fn component(&self, name: &str) -> Option<&Placed> {
        self.components.iter().find(|c| c.component == name)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Live,
    Design,
}

struct Pass<'a> {
    layout: &'a Layout,
    source: &'a dyn Source,
    mode: Mode,
    drawn: Drawn,
}

/// Draws the screen over the whole window, for the game.
pub fn live(ctx: &egui::Context, screen: &Screen, source: &dyn Source) -> Drawn {
    let layout = screen.layout(ctx.content_rect());
    let mut pass = Pass {
        layout: &layout,
        source,
        mode: Mode::Live,
        drawn: Drawn::default(),
    };
    for element in &screen.elements {
        if !pass.shown(element) {
            continue;
        }
        let Some(rect) = layout.rect(&element.name) else {
            continue;
        };
        if let Kind::Component { component } = &element.kind {
            pass.place(&element.name, component, element, rect);
            continue;
        }
        let id = egui::Id::unique(("screen", &screen.name, &element.name));
        egui::Area::new(id).fixed_pos(rect.min).show(ctx, |ui| {
            if element.kind != Kind::Group {
                // The mouse on it does not reach the world.
                ui.allocate_rect(rect, Sense::hover());
            }
            pass.element(ui, element, "");
        });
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
    };
    for element in &screen.elements {
        if pass.shown(element) {
            pass.element(ui, element, "");
        }
    }
    pass.drawn
}

impl Pass<'_> {
    fn shown(&self, element: &Element) -> bool {
        element.visible.is_empty() || self.source.flag(&element.visible).unwrap_or(true)
    }

    fn place(&mut self, reference: &str, component: &str, element: &Element, rect: Rect) {
        self.drawn.components.push(Placed {
            reference: reference.to_owned(),
            component: component.to_owned(),
            rect,
            anchor: element.anchor,
        });
    }

    fn element(&mut self, ui: &mut Ui, element: &Element, parent: &str) {
        let reference = join(parent, &element.name);
        let Some(rect) = self.layout.rect(&reference) else {
            return;
        };
        let painter = ui.painter().clone();
        let id = ui.scope_id().with(("element", &reference));
        let mut hint_given = false;
        match &element.kind {
            Kind::Group => {}
            Kind::Frame { style } => match style {
                FrameStyle::Panel => {
                    painter.extend(skin::panel_shapes(rect));
                }
                FrameStyle::Plate => skin::plate(&painter, rect, 1.0),
                FrameStyle::Slot => skin::slot(&painter, rect, false, false),
            },
            Kind::Text {
                text,
                text_size,
                color,
                font,
                align,
                shadow,
            } => {
                let text = fill(text, self.source);
                let font = match font {
                    Font::Body => FontId::proportional(*text_size),
                    Font::Display => skin::display(ui.ctx(), *text_size),
                };
                let align = align.align();
                let at = align.pos_in_rect(&rect);
                if *shadow {
                    skin::shadowed(&painter, at, align, &text, font, color.color());
                } else {
                    painter.text(at, align, text, font, color.color());
                }
            }
            Kind::Bar { value, text, color } => {
                let part = self.source.part(value).unwrap_or(0.0);
                let text = fill(text, self.source);
                skin::bar_at(&painter, rect, part, &text, color.color());
            }
            Kind::Badge { text, caption } => {
                let radius = rect.size().min_elem() * 0.5 - 3.0;
                let text = fill(text, self.source);
                let caption = Some(caption.as_str()).filter(|c| !c.is_empty());
                skin::medallion(&painter, rect.center(), radius.max(4.0), &text, caption);
            }
            Kind::Icon { icon } => match icon {
                Icon::Coin => skin::coin(&painter, rect.center(), rect.size().min_elem()),
            },
            Kind::Button {
                text,
                action,
                selected,
            } => {
                let selected = self.source.flag(selected).unwrap_or(false);
                let text = fill(text, self.source);
                let visuals = match self.mode {
                    Mode::Live => {
                        let response = ui.interact(rect, id, Sense::click());
                        if response.clicked() {
                            self.drawn.actions.push(action.clone());
                        }
                        let visuals = ui.style().interact_selectable(&response, selected);
                        if !element.hint.is_empty() {
                            response.on_hover_text(&element.hint);
                        }
                        visuals
                    }
                    Mode::Design if selected => ui.style().visuals.widgets.open,
                    Mode::Design => ui.style().visuals.widgets.inactive,
                };
                hint_given = true;
                painter.rect(
                    rect,
                    visuals.corner_radius,
                    visuals.weak_bg_fill,
                    visuals.bg_stroke,
                    StrokeKind::Inside,
                );
                let font = TextStyle::Button.resolve(ui.style());
                let color = visuals.text_color();
                painter.text(rect.center(), Align2::CENTER_CENTER, text, font, color);
            }
            Kind::Component { component } => {
                self.place(&reference, component, element, rect);
                if self.mode == Mode::Design {
                    outline(&painter, rect, component);
                }
            }
        }
        if self.mode == Mode::Live && !hint_given && !element.hint.is_empty() {
            ui.interact(rect, id.with("hint"), Sense::hover())
                .on_hover_text(&element.hint);
        }
        for child in &element.children {
            if self.shown(child) {
                self.element(ui, child, &reference);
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
        format!("{name}\ndrawn by the game"),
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
        let sample = hud::Sample;
        let text = fill("{player.name}, level {player.level}", &sample);
        assert_eq!(text, "Aldric, level 12");
        assert_eq!(fill("{nothing} {open", &sample), "{nothing} {open");
        assert_eq!(keys("a {b} c {d.e}"), ["b", "d.e"]);
    }

    #[test]
    fn the_editor_draws_the_screen_of_the_world() {
        let ctx = egui::Context::default();
        let screen = hud::built_in();
        let mut drawn = Drawn::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let area = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(2560.0, 1440.0));
            drawn = design(ui, &screen, area, &hud::Sample);
        });
        output.textures_delta.clear();
        for component in hud::COMPONENTS {
            assert!(
                drawn.component(component.name).is_some(),
                "{}",
                component.name
            );
        }
        assert!(drawn.actions.is_empty());
    }

    #[test]
    fn a_click_on_a_button_is_its_action() {
        let ctx = egui::Context::default();
        let screen = hud::built_in();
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
            let mut output = ctx.run_ui(input, |ui| drawn = live(ui.ctx(), &screen, &hud::Sample));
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
        assert_eq!(drawn.actions, ["menu"]);
    }
}
