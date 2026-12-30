//! A new map: its size, flat ground, and a place where players appear.

use std::path::Path;

use engine::egui::{self, Align, Id, Key, Layout, Ui};
use gamedata::map::file::{Ground, MapFile};
use ids::MapId;

use crate::shell::BAD;

/// Metres.
pub const SIDES: std::ops::RangeInclusive<f32> = 32.0..=2048.0;
/// Metres from one height of the ground to the next, with how that is written.
const SPACINGS: [(f32, &str); 4] = [(0.25, "0.25"), (0.5, "0.5"), (1.0, "1"), (2.0, "2")];
/// More places along a side than this no picture of the ground may have.
const MOST: f32 = 4096.0;
/// The ground can be shaped between these heights later; flat ground is at 0.
const LOW: f32 = -10.0;
const HIGH: f32 = 20.0;
/// 0 metres: exactly a third of the way up.
const FLAT: u16 = u16::MAX / 3;

/// What was asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Wish {
    pub name: String,
    pub key: String,
    pub side: f32,
    /// Metres from one height of its ground to the next.
    pub spacing: f32,
}

pub struct Dialog {
    name: String,
    /// None: made from the name.
    key: Option<String>,
    side: f32,
    spacing: f32,
    focused: bool,
}

pub enum Step {
    Open,
    Cancelled,
    Make(Wish),
}

/// "The Old Mine" becomes "the_old_mine".
pub fn key_of(name: &str) -> String {
    let mut key = String::new();
    for c in name.trim().chars() {
        let folded = match c.to_ascii_lowercase() {
            'ä' | 'Ä' => "ae".to_owned(),
            'ö' | 'Ö' => "oe".to_owned(),
            'ü' | 'Ü' => "ue".to_owned(),
            'ß' => "ss".to_owned(),
            c if c.is_ascii_alphanumeric() => c.to_string(),
            _ if key.is_empty() || key.ends_with('_') => String::new(),
            _ => "_".to_owned(),
        };
        key += &folded;
    }
    key.trim_end_matches('_').to_owned()
}

impl Dialog {
    pub fn new() -> Self {
        Self {
            name: String::new(),
            key: None,
            side: 128.0,
            spacing: 0.5,
            focused: false,
        }
    }

    /// For pictures.
    pub fn named(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            ..Self::new()
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, taken: impl Fn(&str) -> bool) -> Step {
        let mut step = Step::Open;
        let modal = egui::Modal::new(Id::unique("new map")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.heading("New map");
            ui.add_space(8.0);
            let field = |ui: &mut Ui, name: &str| {
                let size = egui::vec2(110.0, 20.0);
                let from_left = egui::Layout::left_to_right(Align::Center);
                ui.allocate_ui_with_layout(size, from_left, |ui| {
                    ui.set_min_width(size.x);
                    ui.label(name);
                });
            };
            ui.horizontal(|ui| {
                field(ui, "Name");
                let edit = egui::TextEdit::singleline(&mut self.name).hint_text("The old mine");
                let edit = ui.add(edit.desired_width(290.0));
                if !std::mem::replace(&mut self.focused, true) {
                    edit.request_focus();
                }
            });
            let mut key = self.key.clone().unwrap_or_else(|| key_of(&self.name));
            ui.horizontal(|ui| {
                field(ui, "Name of the file");
                let edit = egui::TextEdit::singleline(&mut key).desired_width(230.0);
                if ui.add(edit).changed() {
                    self.key = (!key.is_empty()).then(|| key.clone());
                }
                ui.weak(".map");
            });
            ui.horizontal(|ui| {
                field(ui, "Size");
                let side = egui::DragValue::new(&mut self.side)
                    .range(SIDES)
                    .speed(1.0)
                    .max_decimals(0);
                ui.add(side);
                ui.label("metres on each side");
            });
            ui.horizontal(|ui| {
                field(ui, "");
                for side in [64.0, 128.0, 256.0, 512.0, 1024.0, 2048.0] {
                    if ui.small_button(format!("{side}")).clicked() {
                        self.side = side;
                    }
                }
            });
            ui.horizontal(|ui| {
                field(ui, "A height every");
                for (spacing, name) in SPACINGS {
                    let fits = self.side / spacing <= MOST;
                    let button = egui::Button::selectable(self.spacing == spacing, name);
                    if ui.add_enabled(fits, button).clicked() {
                        self.spacing = spacing;
                    }
                }
                // The next one that is possible for this size.
                while self.side / self.spacing > MOST {
                    self.spacing *= 2.0;
                }
                ui.label("metres");
            });
            ui.add_space(4.0);
            ui.weak("Flat grass with a wood around it. Players appear in the middle.");
            let problem = if self.name.trim().is_empty() {
                Some("")
            } else if !gamedata::map::is_key(&key) {
                Some("The file can only have small letters, digits and _ in its name.")
            } else if taken(&key) {
                Some("There is a map with this file name already.")
            } else {
                None
            };
            ui.add_space(4.0);
            ui.colored_label(BAD, problem.unwrap_or_default());
            ui.add_space(6.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Cancel").clicked() {
                    step = Step::Cancelled;
                }
                let make = egui::Button::new("Make the map").fill(ui.visuals().selection.bg_fill);
                let make = ui.add_enabled(problem.is_none(), make).clicked();
                let enter = problem.is_none() && ui.input(|i| i.key_pressed(Key::Enter));
                if make || enter {
                    step = Step::Make(Wish {
                        name: self.name.trim().to_owned(),
                        key,
                        side: self.side.round(),
                        spacing: self.spacing,
                    });
                }
            });
        });
        if modal.should_close() && matches!(step, Step::Open) {
            step = Step::Cancelled;
        }
        step
    }
}

fn write(
    path: &Path,
    side: u32,
    color: png::ColorType,
    depth: png::BitDepth,
    bytes: &[u8],
) -> Result<(), String> {
    let failed = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let out = std::fs::File::create(path).map_err(|e| failed(&e))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(out), side, side);
    encoder.set_color(color);
    encoder.set_depth(depth);
    let mut writer = encoder.write_header().map_err(|e| failed(&e))?;
    writer.write_image_data(bytes).map_err(|e| failed(&e))?;
    writer.finish().map_err(|e| failed(&e))
}

/// Writes the files of a new map into the folder of the maps: the map, and the pictures
/// with the heights and the surface of its ground.
pub fn make(folder: &Path, id: MapId, wish: &Wish) -> Result<(), String> {
    let path = folder.join(format!("{}.map", wish.key));
    if path.exists() {
        return Err(format!("{} is there already", path.display()));
    }
    let points = (wish.side / wish.spacing).round().clamp(1.0, MOST) as u32 + 1;
    let count = (points * points) as usize;
    let heights: Vec<u8> = FLAT.to_be_bytes().repeat(count);
    // No cobbles, no earth, and grass everywhere.
    let surface: Vec<u8> = [0, 0, 255].repeat(count);
    let grey = (png::ColorType::Grayscale, png::BitDepth::Sixteen);
    let rgb = (png::ColorType::Rgb, png::BitDepth::Eight);
    for (name, (color, depth), bytes) in [
        ("height", grey, &heights),
        ("ground", grey, &heights),
        ("surface", rgb, &surface),
    ] {
        let path = folder.join(format!("{}.{name}.png", wish.key));
        write(&path, points, color, depth, bytes)?;
    }
    let mut map = MapFile::new(id, &wish.key, &wish.name, wish.side);
    map.terrain = Some(Ground {
        min: map.min,
        max: map.max,
        low: LOW,
        high: HIGH,
        water: None,
    });
    std::fs::write(&path, map.to_text()).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_becomes_a_file_name() {
        assert_eq!(key_of("The Old  Mine!"), "the_old_mine");
        assert_eq!(key_of(" Höhle 2 "), "hoehle_2");
        assert!(gamedata::map::is_key(&key_of("Bär & Wolf")));
        assert_eq!(key_of("?!"), "");
    }

    #[test]
    fn flat_ground_is_at_zero() {
        let height = LOW + (HIGH - LOW) * f32::from(FLAT) / f32::from(u16::MAX);
        assert!(height.abs() < 1e-5, "{height}");
    }
}
