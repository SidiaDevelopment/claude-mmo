//! The variables of the chosen effect: what they are set to here, and the
//! variants that such settings are saved as.

use engine::egui::{self, RichText, Ui};
use vfx::{Effect, Library, Setting, Settings, Variable, Variants};

use super::{BAD, DOUBT};

#[derive(Default)]
pub struct Tuning {
    /// The effect that the rest is about.
    of: Option<String>,
    /// What differs from the file: only what was set.
    settings: Settings,
    /// The variant that the settings were taken from or saved as.
    variant: Option<String>,
    /// The name typed for a new variant.
    name: String,
    problem: Option<String>,
}

/// What was done in the panel.
#[derive(Debug, Default, PartialEq)]
pub struct Done {
    /// The settings are others than before.
    pub changed: bool,
}

impl Tuning {
    /// Forgets everything when another effect is chosen. `true` if it was.
    pub fn follow(&mut self, library: &mut Library, chosen: Option<&str>) -> bool {
        if self.of.as_deref() == chosen {
            return false;
        }
        if let Some(before) = self.of.take() {
            library.try_out(&before, None);
        }
        *self = Self {
            of: chosen.map(str::to_owned),
            ..Self::default()
        };
        true
    }

    /// Puts the effect with the settings of here in the place of its file, or
    /// the file back if nothing is set.
    pub fn apply(&self, library: &mut Library) {
        let Some(name) = &self.of else {
            return;
        };
        let tried = if self.settings.is_empty() {
            None
        } else {
            library.with_settings(name, &self.settings)
        };
        library.try_out(name, tried);
    }

    /// Takes the settings of a variant, or those of the file with `None`.
    pub fn take(&mut self, variants: &Variants, variant: Option<&str>) {
        let settings = variant.and_then(|name| variants.get(name));
        self.settings = settings.cloned().unwrap_or_default();
        self.variant = variant.filter(|_| settings.is_some()).map(str::to_owned);
    }

    fn now(&self, variable: &Variable) -> Setting {
        let set = self.settings.get(&variable.name).copied();
        set.unwrap_or(variable.default)
    }

    /// The panel. `variants`: those that are saved.
    pub fn show(&mut self, ui: &mut Ui, effect: &Effect, library: &mut Library) -> Done {
        let mut done = Done::default();
        let Some(name) = self.of.clone() else {
            return done;
        };
        if effect.variables.is_empty() {
            return done;
        }
        let variants = library.variants(&name).cloned().unwrap_or_default();
        ui.add_space(6.0);
        ui.strong("Variables");
        ui.horizontal(|ui| {
            ui.weak("Variant");
            let shown = self.variant.as_deref().unwrap_or("as the file says");
            egui::ComboBox::from_id_salt("variant")
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.variant.is_none(), "as the file says")
                        .clicked()
                    {
                        self.take(&variants, None);
                        done.changed = true;
                    }
                    for variant in variants.keys() {
                        let chosen = self.variant.as_deref() == Some(variant);
                        if ui.selectable_label(chosen, variant).clicked() {
                            self.take(&variants, Some(variant));
                            done.changed = true;
                        }
                    }
                });
        });
        egui::Grid::new("variables").num_columns(2).show(ui, |ui| {
            for variable in &effect.variables {
                let label = ui.label(&variable.name);
                if !variable.note.is_empty() {
                    label.on_hover_text(&variable.note);
                }
                let before = self.now(variable);
                let after = edit(ui, variable, before);
                if after != before {
                    if after == variable.default {
                        self.settings.remove(&variable.name);
                    } else {
                        self.settings.insert(variable.name.clone(), after);
                    }
                    done.changed = true;
                }
                ui.end_row();
            }
        });
        let saved = self.variant.as_ref().and_then(|v| variants.get(v));
        let unsaved = match saved {
            Some(saved) => saved != &self.settings,
            None => !self.settings.is_empty(),
        };
        ui.horizontal(|ui| {
            if let Some(variant) = self.variant.clone() {
                if ui
                    .add_enabled(unsaved, egui::Button::new("Save"))
                    .on_hover_text(format!(
                        "Writes these settings into the variant \"{variant}\"."
                    ))
                    .clicked()
                {
                    self.save(library, &name, variants.clone(), &variant);
                }
                if ui.button("Delete").clicked() {
                    let mut fewer = variants.clone();
                    fewer.remove(&variant);
                    self.problem = library
                        .save_variants(&name, &fewer)
                        .err()
                        .map(|e| e.to_string());
                    self.variant = None;
                }
            }
            if ui
                .add_enabled(!self.settings.is_empty(), egui::Button::new("Reset"))
                .on_hover_text("Back to what the file says.")
                .clicked()
            {
                self.take(&variants, None);
                done.changed = true;
            }
        });
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.name)
                    .hint_text("name of a new variant")
                    .desired_width(180.0),
            );
            let fits = vfx::variant_name(&self.name);
            let button = ui.add_enabled(fits, egui::Button::new("Save as new"));
            if button
                .on_disabled_hover_text("A name of small letters, digits and _.")
                .clicked()
            {
                let variant = std::mem::take(&mut self.name);
                self.save(library, &name, variants.clone(), &variant);
            }
        });
        if let Some(variant) = &self.variant {
            ui.weak(format!("The game plays it as {name}:{variant}"));
        }
        if unsaved {
            ui.label(RichText::new("These settings are not saved.").color(DOUBT));
        }
        if let Some(problem) = &self.problem {
            ui.label(RichText::new(format!("Could not be saved: {problem}")).color(BAD));
        }
        done
    }

    fn save(&mut self, library: &mut Library, name: &str, mut variants: Variants, variant: &str) {
        variants.insert(variant.to_owned(), self.settings.clone());
        self.problem = library
            .save_variants(name, &variants)
            .err()
            .map(|e| e.to_string());
        if self.problem.is_none() {
            self.variant = Some(variant.to_owned());
        }
    }
}

/// The field for one variable; what it is set to afterwards.
fn edit(ui: &mut Ui, variable: &Variable, now: Setting) -> Setting {
    match now {
        Setting::Number(mut number) => {
            ui.add(egui::Slider::new(
                &mut number,
                variable.least..=variable.most,
            ));
            Setting::Number(number)
        }
        Setting::Color(color) => {
            let mut color = color;
            ui.horizontal(|ui| {
                // The field knows colours up to 1: what glows is that colour
                // times a brightness.
                let peak = color.iter().copied().fold(0.0_f32, f32::max);
                let bright = variable.most > 1.0;
                let scale = if bright && peak > 1e-4 { peak } else { 1.0 };
                let mut plain = color.map(|part| part / scale);
                let mut brightness = scale;
                let picked = ui.color_edit_button_rgb(&mut plain).changed();
                let mut dragged = false;
                if bright {
                    let slider = egui::Slider::new(&mut brightness, 0.05..=variable.most);
                    dragged = ui.add(slider.text("bright")).changed();
                }
                if picked || dragged {
                    let top = plain.iter().copied().fold(0.0_f32, f32::max);
                    let fill = if bright && top > 1e-4 { 1.0 / top } else { 1.0 };
                    color = plain.map(|part| {
                        (part * fill * brightness).clamp(variable.least, variable.most)
                    });
                }
            });
            Setting::Color(color)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_come_from_a_variant_and_go_when_another_effect_is_chosen() {
        let mut library = Library::empty();
        let mut tuning = Tuning::default();
        assert!(tuning.follow(&mut library, Some("fire")));
        assert!(!tuning.follow(&mut library, Some("fire")));
        let mut variants = Variants::new();
        let blue: Settings = [("size".to_owned(), Setting::Number(2.0))].into();
        variants.insert("blue".to_owned(), blue.clone());
        tuning.take(&variants, Some("blue"));
        assert_eq!(
            (tuning.settings.clone(), tuning.variant.as_deref()),
            (blue, Some("blue"))
        );
        // One that is not there is the file.
        tuning.take(&variants, Some("green"));
        assert!(tuning.settings.is_empty() && tuning.variant.is_none());
        tuning.take(&variants, Some("blue"));
        assert!(tuning.follow(&mut library, Some("ice")));
        assert!(tuning.settings.is_empty() && tuning.variant.is_none());
    }
}
