//! The values the editor shows in place of those of the game. They start as
//! the samples and can be changed, to see a screen in another state.

use std::collections::BTreeMap;

use engine::egui::{self, Ui};
use interface::catalogue::ValueKind;
use interface::{Catalogue, Source};

pub struct Preview {
    /// Only what differs from the samples.
    changed: BTreeMap<&'static str, String>,
    catalogue: Option<&'static Catalogue>,
}

impl Preview {
    pub fn new(catalogue: &'static Catalogue) -> Self {
        Self {
            changed: BTreeMap::new(),
            catalogue: Some(catalogue),
        }
    }

    fn value(&self, key: &str, kind: ValueKind) -> Option<&str> {
        let values = self.catalogue?.values;
        let value = values.iter().find(|v| v.key == key && v.kind == kind)?;
        Some(
            self.changed
                .get(value.key)
                .map_or(value.sample, String::as_str),
        )
    }

    /// The list of all values, each to change and to copy. Returns the key
    /// that was copied.
    pub fn panel(&mut self, ui: &mut Ui, catalogue: &Catalogue) -> Option<&'static str> {
        let mut copied = None;
        egui::Grid::new("preview")
            .num_columns(3)
            .spacing([8.0, 5.0])
            .striped(true)
            .show(ui, |ui| {
                for value in catalogue.values {
                    let name = egui::Button::new(value.key).frame(false);
                    let hint = format!("{}\nClick to copy {{{}}}", value.about, value.key);
                    if ui.add(name).on_hover_text(hint).clicked() {
                        ui.ctx().copy_text(format!("{{{}}}", value.key));
                        copied = Some(value.key);
                    }
                    let mut now = self.value(value.key, value.kind).unwrap_or("").to_owned();
                    match value.kind {
                        ValueKind::Text => {
                            ui.add(egui::TextEdit::singleline(&mut now).desired_width(120.0));
                        }
                        ValueKind::Part => {
                            let mut part: f32 = now.parse().unwrap_or(0.0);
                            let slider = egui::Slider::new(&mut part, 0.0..=1.0).show_value(false);
                            ui.spacing_mut().slider_width = 120.0;
                            ui.add(slider);
                            now = format!("{part:.2}");
                        }
                        ValueKind::Flag => {
                            let mut yes = now == "true";
                            let label = if yes { "yes" } else { "no" };
                            ui.checkbox(&mut yes, label);
                            now = yes.to_string();
                        }
                    }
                    let same = match value.kind {
                        ValueKind::Part => {
                            let sample: f32 = value.sample.parse().unwrap_or(0.0);
                            (now.parse::<f32>().unwrap_or(0.0) - sample).abs() < 0.005
                        }
                        _ => now == value.sample,
                    };
                    if same {
                        self.changed.remove(value.key);
                        ui.label("");
                    } else {
                        self.changed.insert(value.key, now);
                        if ui.small_button("Reset").clicked() {
                            self.changed.remove(value.key);
                        }
                    }
                    ui.end_row();
                }
            });
        copied
    }
}

impl Source for Preview {
    fn text(&self, key: &str) -> Option<String> {
        self.value(key, ValueKind::Text).map(str::to_owned)
    }

    fn part(&self, key: &str) -> Option<f32> {
        self.value(key, ValueKind::Part)?.parse().ok()
    }

    fn flag(&self, key: &str) -> Option<bool> {
        self.value(key, ValueKind::Flag)?.parse().ok()
    }
}
