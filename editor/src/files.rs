//! What the Project panel does with a file: the questions before it is
//! renamed or deleted, and before a folder is made.

use std::path::{Path, PathBuf};

use engine::egui::{self, Align, Id, Key, Layout, RichText, Ui};

use gamedata::map::component::Component;
use ids::asset::{files, AssetId};

use crate::shell::BAD;

/// A question that is open.
pub enum Dialog {
    Rename {
        path: PathBuf,
        /// The new name, without the ending of the file.
        name: String,
        /// What follows from it, said under the field.
        notes: Vec<String>,
    },
    Delete {
        path: PathBuf,
        /// What still uses it: then it cannot be deleted.
        users: Vec<String>,
        /// What goes with it.
        notes: Vec<String>,
    },
    NewFolder {
        parent: PathBuf,
        name: String,
    },
}

/// What was decided.
pub enum Wanted {
    Rename { from: PathBuf, to: PathBuf },
    Delete(PathBuf),
    NewFolder(PathBuf),
}

pub enum Step {
    /// The question is still open.
    Open,
    Cancelled,
    Do(Wanted),
}

/// The name a file is shown and asked by: without its ending.
pub fn stem(path: &Path) -> String {
    let stem = if path.is_dir() {
        path.file_name()
    } else {
        path.file_stem()
    };
    stem.unwrap_or_default().to_string_lossy().into_owned()
}

/// The file beside `path` with this name and the ending of `path`.
pub fn renamed(path: &Path, name: &str) -> PathBuf {
    let ending = path.extension().filter(|_| !path.is_dir());
    match ending {
        Some(ending) => path.with_file_name(format!("{name}.{}", ending.to_string_lossy())),
        None => path.with_file_name(name),
    }
}

/// A name for a copy of this file that no file has yet.
pub fn free_copy(path: &Path) -> PathBuf {
    let stem = stem(path);
    let mut number = 1;
    loop {
        let name = if number == 1 {
            format!("{stem}_copy")
        } else {
            format!("{stem}_copy{number}")
        };
        let free = renamed(path, &name);
        if !free.exists() {
            return free;
        }
        number += 1;
    }
}

/// Gives a component of the interface the name of its new file. Its id stays, so whatever
/// uses it goes on doing so.
pub fn rename_component(from: &Path, to: &Path) -> Result<(), String> {
    let failed = |path: &Path, error| format!("{}: {error}", path.display());
    let text = named_component(from, &stem(to), None)?;
    std::fs::rename(from, to).map_err(|e| failed(from, e))?;
    std::fs::write(to, text).map_err(|e| failed(to, e))
}

/// A component of maps, if this is one: they lie in a folder of their own.
pub fn map_component(path: &Path) -> Option<Result<Component, String>> {
    let mut folders = path.ancestors().skip(1);
    let is_theirs = |folder: &Path| folder.ends_with("maps/components");
    folders.any(is_theirs).then(|| {
        let text = std::fs::read_to_string(path);
        let text = text.map_err(|e| format!("{}: {e}", path.display()))?;
        Component::parse(&stem(path), &text)
    })
}

/// The text of a component, of screens or of maps, with another name; and with another id
/// if it is a copy.
pub fn named_component(path: &Path, name: &str, id: Option<AssetId>) -> Result<String, String> {
    if let Some(component) = map_component(path) {
        let mut component = component?;
        name.clone_into(&mut component.name);
        component.id = id.unwrap_or(component.id);
        if id.is_some() {
            // Two with the same title could not be told apart.
            component.title = None;
        }
        return Ok(component.to_text());
    }
    let mut component = interface::component::load(path)?;
    name.clone_into(&mut component.name);
    component.id = id.unwrap_or(component.id);
    Ok(component.to_text())
}

/// Adds the number of something that was deleted to the text of `retired.toml`, and changes
/// nothing else in it. `kind`: "story", "area".
pub fn retire(text: &str, kind: &str, number: u16) -> Result<String, String> {
    let mut document: toml_edit::DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
    let list = document
        .entry(kind)
        .or_insert(toml_edit::value(toml_edit::Array::new()));
    let list = list
        .as_array_mut()
        .ok_or("the list of numbers is no list")?;
    let number = i64::from(number);
    if !list.iter().any(|known| known.as_integer() == Some(number)) {
        list.push(number);
    }
    Ok(document.to_string())
}

/// The files in these folders, data and code, that have this id in them.
pub fn naming(id: AssetId, folders: &[&Path]) -> Vec<PathBuf> {
    let endings = ["json", "component", "map", "toml", "vfx", "variants", "rs"];
    let id = id.to_string();
    let mut found = Vec::new();
    for folder in folders {
        for ending in endings {
            let files = files(folder, ending).unwrap_or_default();
            let names =
                |path: &PathBuf| std::fs::read_to_string(path).is_ok_and(|text| text.contains(&id));
            found.extend(files.into_iter().filter(names));
        }
    }
    found
}

/// Why a file cannot have this name; empty if it can.
fn problem(name: &str, taken: bool) -> &'static str {
    let name = name.trim();
    if name.is_empty() {
        "It needs a name."
    } else if name.starts_with('.') || name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
    {
        "A name cannot have \\ / : * ? \" < > | in it, or begin with a dot."
    } else if taken {
        "There is a file with this name already."
    } else {
        ""
    }
}

impl Dialog {
    pub fn rename(path: &Path, notes: Vec<String>) -> Self {
        Self::Rename {
            name: stem(path),
            path: path.to_owned(),
            notes,
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Step {
        let mut step = Step::Open;
        let enter = ctx.input(|i| i.key_pressed(Key::Enter));
        let modal = egui::Modal::new(Id::unique("file question")).show(ctx, |ui| {
            ui.set_width(440.0);
            match self {
                Self::Rename { path, name, notes } => {
                    ui.heading(format!("Rename {}", stem(path)));
                    ui.add_space(6.0);
                    field(ui, name);
                    let to = renamed(path, name.trim());
                    let same = name.trim() == stem(path);
                    let problem = problem(name, !same && to.exists());
                    said(ui, problem, notes);
                    let ok = problem.is_empty() && !same;
                    if buttons(ui, "Rename", ok, &mut step) || (enter && ok) {
                        step = Step::Do(Wanted::Rename {
                            from: path.clone(),
                            to,
                        });
                    }
                }
                Self::Delete { path, users, notes } => {
                    ui.heading(format!("Delete {}?", stem(path)));
                    ui.add_space(6.0);
                    if users.is_empty() {
                        ui.label("It is moved to the recycle bin.");
                    } else {
                        ui.colored_label(BAD, "It is still used, so it cannot be deleted. By:");
                        for user in users.iter() {
                            ui.label(format!("  {user}"));
                        }
                    }
                    said(ui, "", notes);
                    if buttons(ui, "Delete", users.is_empty(), &mut step) {
                        step = Step::Do(Wanted::Delete(path.clone()));
                    }
                }
                Self::NewFolder { parent, name } => {
                    ui.heading(format!("New folder in {}", stem(parent)));
                    ui.add_space(6.0);
                    field(ui, name);
                    let folder = parent.join(name.trim());
                    let problem = problem(name, folder.exists());
                    said(ui, problem, &[]);
                    let ok = problem.is_empty();
                    if buttons(ui, "Make it", ok, &mut step) || (enter && ok) {
                        step = Step::Do(Wanted::NewFolder(folder));
                    }
                }
            }
        });
        if modal.should_close() && matches!(step, Step::Open) {
            step = Step::Cancelled;
        }
        step
    }
}

fn field(ui: &mut Ui, name: &mut String) {
    let edit = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY));
    if ui.memory(|m| m.focused().is_none()) {
        edit.request_focus();
    }
}

fn said(ui: &mut Ui, problem: &str, notes: &[String]) {
    ui.add_space(4.0);
    if !problem.is_empty() {
        ui.colored_label(BAD, problem);
    }
    for note in notes {
        ui.label(RichText::new(note).weak());
    }
    ui.add_space(8.0);
}

/// The buttons at the bottom. True if the one that does it was clicked.
fn buttons(ui: &mut Ui, yes: &str, enabled: bool, step: &mut Step) -> bool {
    let mut done = false;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if ui.button("Cancel").clicked() {
            *step = Step::Cancelled;
        }
        let button = egui::Button::new(yes).fill(ui.visuals().selection.bg_fill);
        done = ui.add_enabled(enabled, button).clicked();
    });
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_keep_the_ending_and_copies_get_a_free_name() {
        let folder = std::env::temp_dir().join(format!("mmo-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("badge.component");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(stem(&file), "badge");
        assert_eq!(renamed(&file, "medal"), folder.join("medal.component"));
        let copy = free_copy(&file);
        assert_eq!(copy, folder.join("badge_copy.component"));
        std::fs::write(&copy, "x").unwrap();
        assert_eq!(free_copy(&file), folder.join("badge_copy2.component"));
        assert_eq!(problem("medal", false), "");
        assert!(!problem(" ", false).is_empty());
        assert!(!problem("a/b", false).is_empty());
        assert!(!problem("medal", true).is_empty());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
