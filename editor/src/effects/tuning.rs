//! The variables of the chosen effect: what they are set to here, and the
//! variants that such settings are saved as.

use std::collections::HashMap;

use engine::egui::{self, Key, RichText, Ui};
use ids::AssetId;
use vfx::{Effect, EffectRef, Library, Setting, Settings, Variable, Variants};

use super::{BAD, DOUBT};

#[derive(Default)]
pub struct Tuning {
    /// The effect that the rest is about.
    of: Option<AssetId>,
    /// What differs from the file: only what was set.
    settings: Settings,
    /// The variant that the settings were taken from or saved as.
    variant: Option<String>,
    /// What was set for the effects that were looked at before, so that
    /// nothing is lost by a look at another one.
    kept: HashMap<AssetId, (Settings, Option<String>)>,
    /// The name typed for a new variant.
    name: String,
    /// Delete was clicked and waits for a yes.
    deleting: bool,
    problem: Option<String>,
}

/// What was done in the panel.
#[derive(Debug, Default, PartialEq)]
pub struct Done {
    /// The settings are others than before.
    pub changed: bool,
}

/// What is typed, as far as the name of a variant can have it.
fn as_name(typed: &str) -> String {
    let fit = |c: char| match c {
        'a'..='z' | '0'..='9' | '_' => Some(c),
        'A'..='Z' => Some(c.to_ascii_lowercase()),
        ' ' | '-' => Some('_'),
        _ => None,
    };
    typed.chars().filter_map(fit).collect()
}

fn shown(setting: Setting) -> String {
    let short = |number: f32| format!("{number:.2}");
    match setting {
        Setting::Number(number) => short(number),
        Setting::Color(color) => color.map(short).join(", "),
    }
}

impl Tuning {
    /// Goes on with what was set for this effect when it was looked at last.
    /// `true` if another one is chosen than before.
    pub fn follow(&mut self, library: &mut Library, chosen: Option<AssetId>) -> bool {
        if self.of == chosen {
            return false;
        }
        if let Some(before) = self.of.take() {
            library.try_out(&before.into(), None);
            let left = (std::mem::take(&mut self.settings), self.variant.take());
            self.kept.insert(before, left);
        }
        let (settings, variant) = chosen
            .and_then(|id| self.kept.remove(&id))
            .unwrap_or_default();
        self.of = chosen;
        self.settings = settings;
        self.variant = variant;
        self.name.clear();
        self.deleting = false;
        self.problem = None;
        true
    }

    /// Puts the effect with the settings of here in the place of its file, or
    /// the file back if nothing is set.
    pub fn apply(&self, library: &mut Library) {
        let Some(id) = self.of else {
            return;
        };
        let tried = if self.settings.is_empty() {
            None
        } else {
            library.with_settings(id, &self.settings)
        };
        library.try_out(&id.into(), tried);
    }

    /// Takes the settings of a variant, or those of the file with `None`.
    pub fn take(&mut self, variants: &Variants, variant: Option<&str>) {
        let settings = variant.and_then(|name| variants.get(name));
        self.settings = settings.cloned().unwrap_or_default();
        self.variant = variant.filter(|_| settings.is_some()).map(str::to_owned);
        self.deleting = false;
    }

    /// Sets some variables besides what is set already.
    pub fn set(&mut self, settings: &Settings) {
        self.settings.extend(settings.clone());
    }

    pub fn variant(&self) -> Option<&str> {
        self.variant.as_deref()
    }

    /// Whether what is set is saved nowhere.
    pub fn unsaved(&self, variants: &Variants) -> bool {
        match self.variant.as_ref().and_then(|v| variants.get(v)) {
            Some(saved) => saved != &self.settings,
            None => !self.settings.is_empty(),
        }
    }

    fn now(&self, variable: &Variable) -> Setting {
        let set = self.settings.get(&variable.name).copied();
        set.unwrap_or(variable.default)
    }

    /// The panel.
    pub fn show(&mut self, ui: &mut Ui, effect: &Effect, library: &mut Library) -> Done {
        let mut done = Done::default();
        let Some(id) = self.of else {
            return done;
        };
        ui.add_space(6.0);
        ui.strong("Variables");
        if effect.variables.is_empty() {
            ui.weak("This effect declares none: nothing of it can be set here.");
            return done;
        }
        let variants = library.variants(id).cloned().unwrap_or_default();
        let unsaved = self.unsaved(&variants);
        ui.horizontal(|ui| {
            ui.weak("Variant");
            let mut shown = self.variant.as_deref().unwrap_or("none: as the file says");
            let changed = format!("{shown} (changed)");
            if unsaved {
                shown = &changed;
            }
            egui::ComboBox::from_id_salt("variant")
                .selected_text(shown)
                .width(220.0)
                .show_ui(ui, |ui| {
                    let file =
                        ui.selectable_label(self.variant.is_none(), "none: as the file says");
                    if file.clicked() {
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
        egui::Grid::new("variables")
            .num_columns(3)
            .max_col_width(250.0)
            .show(ui, |ui| {
                for variable in &effect.variables {
                    let before = self.now(variable);
                    let set = before != variable.default;
                    // What is not as the file says stands out.
                    let title = RichText::new(&variable.name);
                    ui.label(if set { title.strong() } else { title });
                    let mut after = edit(ui, variable, before);
                    let back = ui
                        .add_enabled(set, egui::Button::new("↺").small())
                        .on_hover_text(format!(
                            "Back to what the file says: {}",
                            shown(variable.default)
                        ));
                    if back.clicked() {
                        after = variable.default;
                    }
                    if after != before {
                        if after == variable.default {
                            self.settings.remove(&variable.name);
                        } else {
                            self.settings.insert(variable.name.clone(), after);
                        }
                        done.changed = true;
                    }
                    ui.end_row();
                    if !variable.note.is_empty() {
                        ui.label("");
                        ui.add(
                            egui::Label::new(RichText::new(&variable.note).weak().small()).wrap(),
                        );
                        ui.end_row();
                    }
                }
            });
        ui.add_space(2.0);
        if let Some(variant) = self.variant.clone() {
            ui.horizontal(|ui| {
                if self.deleting {
                    ui.label(format!("Delete \"{variant}\"?"));
                    let yes = RichText::new("Delete").color(BAD);
                    if ui.button(yes).clicked() {
                        let mut fewer = variants.clone();
                        fewer.remove(&variant);
                        self.problem = said(library.save_variants(id, &fewer));
                        // What was set stays, as something that is not saved.
                        self.variant = None;
                        self.deleting = false;
                    }
                    if ui.button("Keep").clicked() {
                        self.deleting = false;
                    }
                    return;
                }
                let save =
                    ui.add_enabled(unsaved, egui::Button::new(format!("Save \"{variant}\"")));
                if save
                    .on_disabled_hover_text("It is saved as it is.")
                    .clicked()
                {
                    self.save(library, id, variants.clone(), &variant);
                }
                let undo = ui.add_enabled(unsaved, egui::Button::new("Undo changes"));
                if undo
                    .on_hover_text("Back to the variant as it was saved.")
                    .clicked()
                {
                    self.take(&variants, Some(&variant));
                    done.changed = true;
                }
                if ui.button("Delete…").clicked() {
                    self.deleting = true;
                }
            });
        }
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.name)
                    .hint_text("name of a new variant")
                    .desired_width(180.0),
            );
            self.name = as_name(&self.name);
            let there = variants.contains_key(&self.name);
            let text = if there { "Overwrite" } else { "Save as new" };
            let button = ui.add_enabled(!self.name.is_empty(), egui::Button::new(text));
            let entered = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
            if (button.clicked() || entered) && !self.name.is_empty() {
                let variant = std::mem::take(&mut self.name);
                self.save(library, id, variants.clone(), &variant);
            }
        });
        if let Some(variant) = &self.variant {
            ui.horizontal(|ui| {
                let variant = Some(variant.clone());
                let whole = library.name(&EffectRef { id, variant });
                let whole = whole.unwrap_or_default();
                ui.weak("In the game:");
                ui.monospace(&whole);
                if ui.small_button("Copy").clicked() {
                    ui.ctx().copy_text(whole);
                }
            });
        }
        if unsaved {
            ui.label(RichText::new("These settings are not saved yet.").color(DOUBT));
        }
        if let Some(problem) = &self.problem {
            ui.label(RichText::new(format!("Could not be saved: {problem}")).color(BAD));
        }
        done
    }

    fn save(&mut self, library: &mut Library, id: AssetId, mut variants: Variants, variant: &str) {
        variants.insert(variant.to_owned(), self.settings.clone());
        self.problem = said(library.save_variants(id, &variants));
        if self.problem.is_none() {
            self.variant = Some(variant.to_owned());
        }
    }
}

fn said(result: std::io::Result<()>) -> Option<String> {
    result.err().map(|error| error.to_string())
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
                } else {
                    ui.weak(shown(Setting::Color(color)));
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

    fn blue() -> Settings {
        [("size".to_owned(), Setting::Number(2.0))].into()
    }

    #[test]
    fn settings_come_from_a_variant_and_are_kept_for_each_effect() {
        let mut library = Library::empty();
        let mut tuning = Tuning::default();
        let (fire, ice) = (AssetId::new_random(), AssetId::new_random());
        assert!(tuning.follow(&mut library, Some(fire)));
        assert!(!tuning.follow(&mut library, Some(fire)));
        let mut variants = Variants::new();
        variants.insert("blue".to_owned(), blue());
        tuning.take(&variants, Some("blue"));
        assert_eq!(
            (tuning.settings.clone(), tuning.variant()),
            (blue(), Some("blue"))
        );
        assert!(!tuning.unsaved(&variants));
        // One that is not there is the file.
        tuning.take(&variants, Some("green"));
        assert!(tuning.settings.is_empty() && tuning.variant().is_none());
        tuning.take(&variants, Some("blue"));
        tuning.set(&[("glow".to_owned(), Setting::Color([0.0, 1.0, 0.0]))].into());
        assert!(tuning.unsaved(&variants));
        // A look at another effect loses nothing.
        assert!(tuning.follow(&mut library, Some(ice)));
        assert!(tuning.settings.is_empty() && tuning.variant().is_none());
        assert!(!tuning.unsaved(&Variants::new()));
        assert!(tuning.follow(&mut library, Some(fire)));
        assert_eq!((tuning.settings.len(), tuning.variant()), (2, Some("blue")));
    }

    #[test]
    fn what_is_typed_becomes_a_name() {
        assert_eq!(as_name("Blue Fire-2!"), "blue_fire_2");
        assert_eq!(as_name("größer"), "grer");
    }
}
