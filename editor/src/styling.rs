//! The styles page: the looks of images (boxes and lines), which
//! the elements of all screens name. A list of the styles, the fields of the
//! chosen one, and samples of it in the middle.

use std::path::PathBuf;
use std::sync::Arc;

use engine::egui::{
    self, vec2, Align, Color32, DragValue, Key, Layout, Rect, RichText, ScrollArea, Sense, Ui,
};
use interface::screen::clean_name;
use interface::skin;
use interface::style::{self, DividerLook, FrameLook, Rgba, Sort, Styles, Tints};

/// How many steps can be taken back.
const STEPS: usize = 200;

pub struct Styling {
    path: PathBuf,
    pub styles: Styles,
    saved: Styles,
    /// The style that is worked on.
    pub sort: Sort,
    pub name: String,
    /// The name of a style that is about to be made.
    naming: Option<String>,
    undo: Vec<Styles>,
    redo: Vec<Styles>,
    /// The styles before a change that is still going on (a drag).
    before: Option<Styles>,
}

impl Styling {
    /// Reads the styles next to the screens. Returns a note if the file
    /// could not be used.
    pub fn open(path: PathBuf) -> (Self, Option<String>) {
        let read = match std::fs::read_to_string(&path) {
            Ok(text) => Styles::parse(&text).map_err(|e| format!("{}: {e}", path.display())),
            // No file yet: the styles of the game, and saving makes it.
            Err(_) => Ok(Styles::built_in()),
        };
        let (styles, note) = match read {
            Ok(styles) => (styles, None),
            Err(problem) => (
                Styles::built_in(),
                Some(format!("{problem}. Showing the built-in styles.")),
            ),
        };
        let styling = Self {
            path,
            saved: styles.clone(),
            styles,
            sort: Sort::Frame,
            name: style::PANEL.to_owned(),
            naming: None,
            undo: Vec::new(),
            redo: Vec::new(),
            before: None,
        };
        (styling, note)
    }

    pub fn path(&self) -> &PathBuf {
        &self.path
    }

    pub fn changed(&self) -> bool {
        self.styles != self.saved
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) {
        if let Some(styles) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.styles, styles));
            self.keep_choice();
        }
    }

    pub fn redo(&mut self) {
        if let Some(styles) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.styles, styles));
            self.keep_choice();
        }
    }

    /// The chosen style may be gone after a step back.
    fn keep_choice(&mut self) {
        if !self.styles.has(self.sort, &self.name) {
            self.name = self.sort.usual().to_owned();
        }
    }

    /// Chooses a style. False if there is none with this name.
    pub fn choose(&mut self, sort: Sort, name: &str) -> bool {
        if !self.styles.has(sort, name) {
            return false;
        }
        self.sort = sort;
        self.name = name.to_owned();
        true
    }

    /// Makes one step to take back of everything that changed since
    /// `start`, once the mouse and the keyboard are done with it.
    pub fn settle(&mut self, start: Styles, busy: bool) {
        if self.styles != start && self.before.is_none() {
            self.before = Some(start);
        }
        if busy {
            return;
        }
        if let Some(before) = self.before.take() {
            if before != self.styles {
                self.undo.push(before);
                if self.undo.len() > STEPS {
                    self.undo.remove(0);
                }
                self.redo.clear();
            }
        }
    }

    /// Writes the styles to their file. Returns what to tell.
    pub fn save(&mut self) -> String {
        if let Some(folder) = self.path.parent() {
            // Fails again at the write below, with a message.
            let _ = std::fs::create_dir_all(folder);
        }
        match std::fs::write(&self.path, self.styles.to_text()) {
            Ok(()) => {
                self.saved = self.styles.clone();
                format!(
                    "Saved {}. A running game shows it at once.",
                    self.path.display()
                )
            }
            Err(error) => format!("Cannot write {}: {error}", self.path.display()),
        }
    }

    /// The list of styles, by what they are for.
    pub fn list(&mut self, ui: &mut Ui, note: &mut String) {
        ui.horizontal(|ui| {
            ui.strong("Styles");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let hint = "A new style that starts as a copy of the chosen one";
                if ui.small_button("New style").on_hover_text(hint).clicked() {
                    self.naming = Some(String::new());
                }
            });
        });
        if let Some(name) = &mut self.naming {
            let mut make = false;
            let mut cancel = false;
            ui.horizontal(|ui| {
                let field = egui::TextEdit::singleline(name)
                    .hint_text(format!("Name of the copy of {}", self.name))
                    .desired_width(180.0);
                ui.add(field).request_focus();
                let enter = ui.input(|i| i.key_pressed(Key::Enter));
                make = (ui.button("Make").clicked() || enter) && !name.trim().is_empty();
                cancel = ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape));
            });
            if make {
                let wish = self.naming.take().unwrap_or_default();
                *note = self.make(&wish);
            } else if cancel {
                self.naming = None;
            }
        }
        ScrollArea::vertical().id_salt("styles").show(ui, |ui| {
            for sort in Sort::ALL {
                ui.add_space(8.0);
                ui.label(RichText::new(sort.label()).color(Color32::from_gray(170)));
                for name in self.styles.names(sort) {
                    let chosen = self.sort == sort && self.name == name;
                    ui.horizontal(|ui| {
                        ui.add_space(10.0);
                        if ui.selectable_label(chosen, &name).clicked() {
                            self.sort = sort;
                            self.name.clone_from(&name);
                        }
                        if !Styles::is_built_in(sort, &name) {
                            ui.weak("own");
                        } else if !self.as_built(sort, &name) {
                            ui.weak("changed");
                        }
                    });
                }
            }
        });
    }

    fn as_built(&self, sort: Sort, name: &str) -> bool {
        let built = Styles::built_in();
        match sort {
            Sort::Frame => built.frames.get(name) == self.styles.frames.get(name),
            Sort::Divider => built.dividers.get(name) == self.styles.dividers.get(name),
        }
    }

    fn make(&mut self, wish: &str) -> String {
        let name = clean_name(wish);
        if name.is_empty() {
            return "A name needs letters or numbers.".to_owned();
        }
        if self.styles.has(self.sort, &name) {
            return format!("There is a style \"{name}\" already.");
        }
        let Some(copy) = self.styles.copy(self.sort, &self.name) else {
            return "Choose a style to copy first.".to_owned();
        };
        self.styles.rename(self.sort, &copy, &name);
        let from = std::mem::replace(&mut self.name, name.clone());
        format!("Made the style \"{name}\" from \"{from}\". Elements can choose it under Style.")
    }

    /// The fields of the chosen style.
    pub fn side(&mut self, ui: &mut Ui, note: &mut String) {
        let (sort, name) = (self.sort, self.name.clone());
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.heading(&name);
            ui.weak(match sort {
                Sort::Frame => "box",
                Sort::Divider => "line",
            });
        });
        let built_in = Styles::is_built_in(sort, &name);
        ui.horizontal(|ui| {
            if built_in {
                let reset = egui::Button::new("Back to built-in");
                let hint = "Makes the style as the game was built with it";
                let changed = !self.as_built(sort, &name);
                if ui.add_enabled(changed, reset).on_hover_text(hint).clicked() {
                    self.styles.remove(sort, &name);
                }
                ui.weak("comes with the game");
            } else {
                let hint = "Elements that name it then look like the usual style";
                if ui.button("Delete").on_hover_text(hint).clicked() {
                    self.styles.remove(sort, &name);
                    self.name = sort.usual().to_owned();
                    *note = format!("Deleted the style \"{name}\".");
                }
            }
        });
        ui.separator();
        ScrollArea::vertical()
            .id_salt("style fields")
            .show(ui, |ui| {
                let grid = egui::Grid::new("style").num_columns(2).spacing([12.0, 6.0]);
                let styles = &mut self.styles;
                grid.show(ui, |ui| match sort {
                    Sort::Frame => styles.frames.get_mut(&name).map(|l| frame_fields(ui, l)),
                    Sort::Divider => styles
                        .dividers
                        .get_mut(&name)
                        .map(|l| divider_fields(ui, l)),
                });
                ui.add_space(10.0);
                ui.weak("A colour with no opacity leaves its part out.");
            });
    }

    /// Samples of the chosen style, as in the game.
    pub fn samples(&self, ui: &mut Ui, game_style: &Arc<egui::Style>) {
        let area = ui.available_rect_before_wrap();
        ui.allocate_rect(area, Sense::hover());
        let painter = ui.painter_at(area);
        // Sky and grass, as far as a window of the game may be over them.
        let middle = area.top() + area.height() * 0.42;
        let sky = area.with_max_y(middle);
        let (high, low) = (
            Color32::from_rgb(98, 150, 206),
            Color32::from_rgb(176, 208, 228),
        );
        painter.add(skin::gradient(sky, high, low));
        let (near, far) = (
            Color32::from_rgb(112, 164, 76),
            Color32::from_rgb(70, 118, 52),
        );
        painter.add(skin::gradient(area.with_min_y(middle), near, far));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(area));
        ui.set_style(game_style.clone());
        let painter = ui.painter_at(area);
        let caption = |at: egui::Pos2, text: &str| {
            let font = egui::FontId::proportional(14.0);
            let align = egui::Align2::LEFT_BOTTOM;
            skin::shadowed(&painter, at, align, text, font, Color32::WHITE);
        };
        let origin = area.center();
        match self.sort {
            Sort::Frame => {
                let look = self.styles.frame(&self.name);
                let big = Rect::from_center_size(origin - vec2(60.0, 0.0), vec2(420.0, 280.0));
                style::frame(&painter, big, look, Rgba::NONE, None);
                let small =
                    Rect::from_min_size(big.right_top() + vec2(40.0, 0.0), vec2(72.0, 72.0));
                style::frame(&painter, small, look, Rgba::NONE, None);
                let line = small
                    .translate(vec2(0.0, 110.0))
                    .with_max_x(small.left() + 220.0);
                style::frame(
                    &painter,
                    line.with_max_y(line.top() + 36.0),
                    look,
                    Rgba::NONE,
                    None,
                );
            }
            Sort::Divider => {
                let look = self.styles.divider(&self.name);
                let backing = Rect::from_center_size(origin, vec2(480.0, 220.0));
                style::frame(
                    &painter,
                    backing,
                    self.styles.frame(style::PANEL),
                    Rgba::NONE,
                    None,
                );
                let wide =
                    Rect::from_center_size(backing.center() - vec2(0.0, 30.0), vec2(420.0, 10.0));
                style::divider(&painter, wide, look);
                let narrow =
                    Rect::from_center_size(backing.center() + vec2(0.0, 40.0), vec2(160.0, 10.0));
                style::divider(&painter, narrow, look);
            }
        }
        let note = "Samples of the style. Every element that names it looks like this.";
        caption(area.left_bottom() + vec2(14.0, -12.0), note);
    }
}

/// A colour to click and change. Left alone it stays exactly as it is: the
/// way through the colour picker and back rounds what is half clear.
fn swatch(ui: &mut Ui, color: &mut Rgba) -> egui::Response {
    let mut picked = color.0;
    let response = ui.color_edit_button_srgba_unmultiplied(&mut picked);
    if response.changed() {
        color.0 = picked;
    }
    response
}

pub fn color(ui: &mut Ui, label: &str, hint: &str, color: &mut Rgba) {
    ui.label(label).on_hover_text(hint);
    ui.horizontal(|ui| {
        swatch(ui, color);
        if !color.shown() {
            ui.weak("left out");
        }
    });
    ui.end_row();
}

pub fn two(ui: &mut Ui, label: &str, hint: &str, top: &mut Rgba, bottom: &mut Rgba) {
    ui.label(label).on_hover_text(hint);
    ui.horizontal(|ui| {
        swatch(ui, top).on_hover_text("At the top");
        swatch(ui, bottom).on_hover_text("At the bottom");
        if top != bottom && ui.small_button("one colour").clicked() {
            *bottom = *top;
        }
    });
    ui.end_row();
}

pub fn number(ui: &mut Ui, label: &str, hint: &str, value: &mut f32, most: f32) {
    ui.label(label).on_hover_text(hint);
    ui.add(DragValue::new(value).speed(0.1).range(0.0..=most));
    ui.end_row();
}

fn opacity(ui: &mut Ui, label: &str, hint: &str, value: &mut u8) {
    ui.label(label).on_hover_text(hint);
    ui.add(egui::Slider::new(value, 0..=255));
    ui.end_row();
}

fn frame_fields(ui: &mut Ui, look: &mut FrameLook) {
    two(
        ui,
        "Inside",
        "From the top to the bottom",
        &mut look.top,
        &mut look.bottom,
    );
    color(
        ui,
        "Band",
        "The dark band around everything",
        &mut look.edge,
    );
    number(ui, "Band width", "", &mut look.edge_width, 12.0);
    color(ui, "Rim", "The line of metal in the band", &mut look.rim);
    color(
        ui,
        "Inner line",
        "A dark line inside the rim",
        &mut look.inner,
    );
    opacity(
        ui,
        "Light on top",
        "A light line at the top",
        &mut look.highlight,
    );
    color(ui, "Corners", "The reinforced corners", &mut look.corners);
    number(ui, "Corner length", "", &mut look.corner_reach, 60.0);
    number(ui, "Rounding", "", &mut look.radius, 30.0);
    opacity(
        ui,
        "Shadow",
        "The shadow on what is behind",
        &mut look.shadow,
    );
}

/// What a button lays over its image and its label.
pub fn tint_fields(ui: &mut Ui, tints: &mut Tints) {
    let hint = "Laid over the image; its opacity is how much. Opacity 0: no change";
    color(ui, "Hover", hint, &mut tints.hover);
    color(ui, "Pressed", hint, &mut tints.pressed);
    color(ui, "Lit", hint, &mut tints.chosen);
    let hint = "Laid over the label; its opacity is how much. Opacity 0: no change";
    color(ui, "Label hover", hint, &mut tints.label_hover);
    color(ui, "Label lit", hint, &mut tints.label_chosen);
}

fn divider_fields(ui: &mut Ui, look: &mut DividerLook) {
    color(ui, "Line", "It fades out to both ends", &mut look.line);
    number(ui, "Thickness", "", &mut look.thickness, 12.0);
    color(ui, "Diamond", "In the middle", &mut look.diamond);
    number(ui, "Diamond size", "0: none", &mut look.diamond_size, 30.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_style_is_a_copy_and_changes_are_taken_back() {
        let folder = std::env::temp_dir().join(format!("mmo-styles-{}", std::process::id()));
        let path = folder.join("styles.json");
        let (mut styling, note) = Styling::open(path.clone());
        assert!(note.is_none());
        assert!(styling.choose(Sort::Frame, "slot"));
        let start = styling.styles.clone();
        styling.make("Big One");
        assert_eq!(styling.name, "big_one");
        styling.styles.frames.get_mut("big_one").unwrap().radius = 30.0;
        // While the mouse is down nothing is kept as a step.
        styling.settle(start.clone(), true);
        assert!(!styling.can_undo());
        styling.settle(styling.styles.clone(), false);
        assert!(styling.can_undo() && styling.changed());

        assert!(styling.save().starts_with("Saved"));
        assert!(!styling.changed());
        let (read, _) = Styling::open(path);
        assert_eq!(read.styles.frame("big_one").radius, 30.0);
        assert_eq!(read.styles.frame("slot"), start.frame("slot"));

        styling.undo();
        assert_eq!(styling.styles, start);
        // The style it was on is gone: back to the usual one.
        assert_eq!(styling.name, "panel");
        styling.redo();
        assert!(styling.styles.has(Sort::Frame, "big_one"));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
