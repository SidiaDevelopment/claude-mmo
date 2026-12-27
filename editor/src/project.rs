//! The Project panel: the files of the game's assets as a tree of folders.
//! A file the editor has a workspace for is opened with a click; every other
//! file is listed too, so that the tree is the whole of the assets.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use engine::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, Sense, Shape, Stroke, Ui};

use crate::canvas::ComponentDrag;
use crate::icons::{self, File};
use crate::shell::{self, BAD, CHANGED, DOUBT};
use crate::stories::PieceDrag;

const ROW: f32 = 24.0;
const STEP: f32 = 14.0;
/// How often the folders are read again, and the file that the viewer shows.
pub const INTERVAL: Duration = Duration::from_millis(1000);

/// What the workspaces know about a file, for its row.
#[derive(Default, Clone)]
pub struct Mark {
    /// It has changes that are not saved.
    pub changed: bool,
    /// What it is for, for the mouse over it.
    pub about: String,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    /// The variants of an effect: their names, and whether one has settings
    /// that are not saved.
    pub variants: Vec<(String, bool)>,
    /// It is in no file yet.
    pub unsaved_new: bool,
}

/// What can be done with a file from its menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileAsk {
    Rename,
    Duplicate,
    Delete,
}

/// What the user asked for in the panel.
#[derive(Default)]
pub struct Asked {
    /// Do this with a file.
    pub file: Option<(PathBuf, FileAsk)>,
    /// Make a folder in this one.
    pub new_folder: Option<PathBuf>,
    pub new_story: bool,
    pub new_piece: bool,
    pub new_map: bool,
    /// Open this file, with this variant if it is an effect.
    pub open: Option<(PathBuf, Option<String>)>,
    pub reveal: Option<PathBuf>,
    pub new_panel: bool,
    /// For the line at the bottom.
    pub note: Option<String>,
}

/// The folders that say what a file is.
pub struct Places {
    /// `assets/ui`: screens, components, styles.
    pub ui: PathBuf,
    /// `assets/vfx`: effects.
    pub vfx: PathBuf,
    /// `data/stories`: stories, and their pieces in a folder of it.
    pub stories: Option<PathBuf>,
    /// `data/maps`: maps, and their components in a folder of it.
    pub maps: Option<PathBuf>,
}

impl Places {
    pub fn sort(&self, path: &Path) -> File {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let parent = path.parent();
        let in_ui = |folder: &str| parent == Some(self.ui.join(folder).as_path());
        let in_pieces = self
            .stories
            .as_ref()
            .is_some_and(|stories| path.starts_with(stories.join("pieces")));
        match ext.as_str() {
            "json" if parent == Some(self.ui.as_path()) => {
                if path.file_stem().is_some_and(|s| s == "styles") {
                    File::Styles
                } else {
                    File::Screen
                }
            }
            "json" if in_ui("panels") => File::Screen,
            "component" => File::Component,
            "vfx" if path.starts_with(&self.vfx) => File::Effect,
            "json" if parent.is_some() && parent == self.stories.as_deref() => File::Story,
            "json" if in_pieces => File::Piece,
            "png" | "jpg" | "jpeg" | "ktx2" | "dds" | "tga" => File::Picture,
            "wav" | "ogg" | "mp3" => File::Sound,
            "glb" | "gltf" | "bin" => File::Model,
            "map" if parent.is_some() && parent == self.maps.as_deref() => File::Map,
            "json" | "toml" | "ron" | "map" | "ways" => File::Data,
            _ => File::Other,
        }
    }

    /// The Project panel can rename, copy and delete it: not the files that
    /// the game looks for by a fixed name, and not the tables of the game.
    pub fn manages(&self, path: &Path) -> bool {
        let fixed = path.parent() == Some(self.ui.as_path());
        let in_assets = path.starts_with(&self.ui)
            || path.starts_with(&self.vfx)
            || self
                .ui
                .parent()
                .is_some_and(|assets| path.starts_with(assets));
        match self.sort(path) {
            File::Story | File::Piece => true,
            File::Folder | File::Styles | File::Data | File::Variant | File::Map => false,
            _ => in_assets && !fixed,
        }
    }

    /// The editor has a workspace for it.
    pub fn opens(&self, path: &Path) -> bool {
        matches!(
            self.sort(path),
            File::Screen
                | File::Component
                | File::Styles
                | File::Effect
                | File::Story
                | File::Piece
                | File::Map
        ) || crate::viewer::Viewer::handles(path)
    }
}

#[derive(Clone)]
struct Node {
    path: PathBuf,
    name: String,
    folder: bool,
}

pub struct Project {
    roots: Vec<PathBuf>,
    pub places: Places,
    /// The folders whose contents are shown.
    open: HashSet<PathBuf>,
    /// What is in each folder that was looked into.
    listed: HashMap<PathBuf, Vec<Node>>,
    /// Every file below the roots, for the search.
    all: Vec<Node>,
    all_read: bool,
    looked: Option<Instant>,
    filter: String,
    /// The file whose row is to be scrolled to.
    scroll_to: Option<PathBuf>,
}

/// What a row needs besides its file.
struct Look<'a> {
    marks: &'a HashMap<PathBuf, Mark>,
    active: Option<(&'a Path, Option<&'a str>)>,
}

impl Project {
    /// `assets` is the folder of the game's assets, if it was found; the two
    /// others are shown beside it when they are somewhere else. `data` is
    /// the folder of the game data, with the stories.
    pub fn new(assets: Option<PathBuf>, ui: PathBuf, vfx: PathBuf, data: Option<PathBuf>) -> Self {
        let mut roots: Vec<PathBuf> = assets.into_iter().collect();
        let stories = data.as_ref().map(|data| data.join("stories"));
        let maps = data.as_ref().map(|data| data.join("maps"));
        for folder in [&ui, &vfx] {
            if !roots.iter().any(|root| folder.starts_with(root)) {
                roots.push(folder.clone());
            }
        }
        let mut open: HashSet<PathBuf> = roots.iter().cloned().collect();
        open.insert(ui.clone());
        open.insert(ui.join("panels"));
        open.insert(ui.join("components"));
        open.insert(vfx.clone());
        open.extend(stories.clone());
        open.extend(maps.clone());
        roots.extend(data);
        Self {
            roots,
            places: Places {
                ui,
                vfx,
                stories,
                maps,
            },
            open,
            listed: HashMap::new(),
            all: Vec::new(),
            all_read: false,
            looked: None,
            filter: String::new(),
            scroll_to: None,
        }
    }

    /// The folder of the game's assets.
    pub fn assets(&self) -> Option<PathBuf> {
        let mut roots = self.roots.iter();
        roots.find(|root| root.join("models").is_dir()).cloned()
    }

    /// Looks for files with this in their names.
    pub fn search(&mut self, text: &str) {
        text.clone_into(&mut self.filter);
    }

    /// The path as it is named to people: from the folder above the root.
    pub fn short(&self, path: &Path) -> String {
        let root = self.roots.iter().find(|root| path.starts_with(root));
        let base = root.and_then(|root| root.parent());
        let short = base.and_then(|base| path.strip_prefix(base).ok());
        short
            .unwrap_or(path)
            .display()
            .to_string()
            .replace('\\', "/")
    }

    /// Shows the folders down to this file, and what is under it.
    pub fn reveal(&mut self, path: &Path) {
        self.open.insert(path.to_owned());
        self.scroll_to = Some(path.to_owned());
        let mut folder = path.parent();
        while let Some(at) = folder {
            if !self.roots.iter().any(|root| at.starts_with(root)) {
                break;
            }
            self.open.insert(at.to_owned());
            folder = at.parent();
        }
    }

    fn read(folder: &Path) -> Vec<Node> {
        let mut nodes: Vec<Node> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                // The variants of an effect are shown under it.
                let hidden = name.starts_with('.')
                    || name.ends_with(".variants")
                    // How a file is imported: shown with the file, in the Inspector.
                    || name.ends_with(".meta");
                let folder = path.is_dir();
                (!hidden).then_some(Node { path, name, folder })
            })
            .collect();
        nodes.sort_by(|a, b| {
            (!a.folder, a.name.to_lowercase()).cmp(&(!b.folder, b.name.to_lowercase()))
        });
        nodes
    }

    fn read_all(folder: &Path, into: &mut Vec<Node>) {
        for node in Self::read(folder) {
            if node.folder {
                Self::read_all(&node.path, into);
            } else {
                into.push(node);
            }
        }
    }

    /// Files appear and go while the editor is open.
    fn look(&mut self) {
        let due = self.looked.is_none_or(|at| at.elapsed() >= INTERVAL);
        let searching = !self.filter.trim().is_empty();
        if due {
            self.looked = Some(Instant::now());
            self.listed.clear();
            self.all_read = false;
        }
        if searching && !self.all_read {
            self.all.clear();
            for root in self.roots.clone() {
                Self::read_all(&root, &mut self.all);
            }
            self.all_read = true;
        }
    }

    fn children(&mut self, folder: &Path) -> Vec<Node> {
        if let Some(known) = self.listed.get(folder) {
            return known.clone();
        }
        let nodes = Self::read(folder);
        self.listed.insert(folder.to_owned(), nodes.clone());
        nodes
    }

    /// The panel. `active` is the file that is worked on, and the variant of
    /// it if it is an effect that shows one.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        marks: &HashMap<PathBuf, Mark>,
        active: Option<(&Path, Option<&str>)>,
    ) -> Asked {
        let mut asked = Asked::default();
        shell::header(ui, "Project", |ui| {
            let add = ui.small_button("+").on_hover_text("New…");
            egui::Popup::menu(&add).show(|ui| {
                if ui.button("New panel…").clicked() {
                    asked.new_panel = true;
                }
                if self.places.stories.is_some() {
                    asked.new_story = ui.button("New story…").clicked();
                    asked.new_piece = ui.button("New piece…").clicked();
                }
                if self.places.maps.is_some() {
                    asked.new_map = ui.button("New map…").clicked();
                }
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let field = egui::TextEdit::singleline(&mut self.filter)
                .hint_text("Search files")
                .desired_width(ui.available_width() - 30.0);
            ui.add(field);
            if !self.filter.is_empty() && ui.small_button("×").on_hover_text("Clear").clicked() {
                self.filter.clear();
            }
        });
        ui.add_space(2.0);
        self.look();
        let look = Look { marks, active };
        egui::ScrollArea::vertical()
            .id_salt("project")
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let wanted = self.filter.trim().to_lowercase();
                if !wanted.is_empty() {
                    self.found(ui, &wanted, &look, &mut asked);
                    return;
                }
                for root in self.roots.clone() {
                    let name = root
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| root.display().to_string());
                    let node = Node {
                        path: root,
                        name,
                        folder: true,
                    };
                    self.node(ui, &node, 0, &look, &mut asked);
                }
                // What is open but in no file yet.
                let mut new: Vec<&PathBuf> = marks
                    .iter()
                    .filter(|(path, mark)| mark.unsaved_new && !path.exists())
                    .map(|(path, _)| path)
                    .collect();
                new.sort();
                for path in new {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let node = Node {
                        path: path.clone(),
                        name: name.into_owned(),
                        folder: false,
                    };
                    self.row(ui, &node, 1, &look, None, &mut asked);
                }
            });
        asked
    }

    /// The files whose names have the searched words, without their folders.
    fn found(&mut self, ui: &mut Ui, wanted: &str, look: &Look, asked: &mut Asked) {
        let found: Vec<Node> = self
            .all
            .iter()
            .filter(|node| node.name.to_lowercase().contains(wanted))
            .take(300)
            .cloned()
            .collect();
        if found.is_empty() {
            ui.add_space(8.0);
            ui.weak("No file has this in its name.");
        }
        for node in &found {
            let folder = node.path.parent().map(|p| self.short(p));
            self.row(ui, node, 0, look, folder.as_deref(), asked);
        }
    }

    fn node(&mut self, ui: &mut Ui, node: &Node, depth: usize, look: &Look, asked: &mut Asked) {
        self.row(ui, node, depth, look, None, asked);
        if !self.open.contains(&node.path) {
            return;
        }
        if node.folder {
            for child in self.children(&node.path) {
                self.node(ui, &child, depth + 1, look, asked);
            }
            return;
        }
        let Some(mark) = look.marks.get(&node.path) else {
            return;
        };
        for (variant, changed) in &mark.variants {
            self.variant(ui, node, variant, *changed, depth + 1, look, asked);
        }
    }

    /// One row. `beside` is written small after the name.
    fn row(
        &mut self,
        ui: &mut Ui,
        node: &Node,
        depth: usize,
        look: &Look,
        beside: Option<&str>,
        asked: &mut Asked,
    ) {
        let sort = if node.folder {
            File::Folder
        } else {
            self.places.sort(&node.path)
        };
        let opens = !node.folder && self.places.opens(&node.path);
        let mark = look.marks.get(&node.path);
        let folds = node.folder || mark.is_some_and(|m| !m.variants.is_empty());
        let sense = if matches!(sort, File::Component | File::Piece) {
            Sense::click_and_drag()
        } else {
            Sense::click()
        };
        let size = vec2(ui.available_width(), ROW);
        let (rect, response) = ui.allocate_exact_size(size, sense);
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(egui::Id::unique(("file", node.name.as_str())), rect);
        });
        let is_active = look.active.is_some_and(|(path, _)| path == node.path);
        if self.scroll_to.as_deref() == Some(node.path.as_path()) {
            self.scroll_to = None;
            response.scroll_to_me_animation(
                Some(egui::Align::Center),
                egui::style::ScrollAnimation::none(),
            );
        }
        let painter = ui.painter().clone();
        if is_active {
            let fill = ui.visuals().selection.bg_fill;
            // The effect itself is less marked while one of its variants is shown.
            let whole = look.active.is_some_and(|(_, variant)| variant.is_none());
            let fill = if whole {
                fill
            } else {
                fill.gamma_multiply(0.45)
            };
            painter.rect_filled(rect, 3.0, fill);
        } else if response.hovered() {
            painter.rect_filled(rect, 3.0, ui.visuals().widgets.hovered.weak_bg_fill);
        }
        let color = if is_active {
            Color32::WHITE
        } else if node.folder || opens {
            ui.visuals().text_color()
        } else {
            ui.visuals().weak_text_color()
        };
        let left = rect.left() + 4.0 + depth as f32 * STEP;
        let fold = Rect::from_min_size(pos2(left, rect.top()), vec2(14.0, ROW));
        if folds {
            triangle(&painter, fold, self.open.contains(&node.path), color);
        }
        let picture = Rect::from_min_size(pos2(left + 15.0, rect.top() + 3.0), vec2(18.0, 18.0));
        icons::file(&painter, picture, sort, color);
        // A file that is worked on here is named as the game names it.
        let viewed = matches!(sort, File::Picture | File::Sound | File::Model);
        let name = match (opens && !viewed, node.path.file_stem()) {
            (true, Some(stem)) => stem.to_string_lossy().into_owned(),
            _ => node.name.clone(),
        };
        let at = pos2(left + 39.0, rect.center().y);
        let font = FontId::proportional(13.5);
        let written = painter.text(at, Align2::LEFT_CENTER, &name, font, color);
        let mut right = rect.right() - 10.0;
        if let Some(mark) = mark {
            let dot = if !mark.errors.is_empty() {
                Some(BAD)
            } else if !mark.warnings.is_empty() {
                Some(DOUBT)
            } else {
                None
            };
            if mark.changed {
                painter.circle_filled(pos2(right, rect.center().y), 3.5, CHANGED);
                right -= 14.0;
            }
            if let Some(color) = dot {
                let at = pos2(right, rect.center().y);
                let font = FontId::proportional(13.0);
                painter.text(at, Align2::CENTER_CENTER, "!", font, color);
                right -= 14.0;
            }
        }
        if let Some(beside) = beside {
            let room = right - written.right() - 12.0;
            if room > 60.0 {
                let font = FontId::proportional(11.5);
                let weak = ui.visuals().weak_text_color();
                let at = pos2(right, rect.center().y);
                let galley = painter.layout_no_wrap(beside.to_owned(), font, weak);
                if galley.size().x <= room {
                    let at = at - vec2(galley.size().x, galley.size().y * 0.5);
                    painter.galley(at, galley, weak);
                }
            }
        }

        if response.drag_started() {
            let path = node.path.clone();
            if sort == File::Piece {
                egui::DragAndDrop::set_payload(ui.ctx(), PieceDrag(path));
            } else {
                egui::DragAndDrop::set_payload(ui.ctx(), ComponentDrag(path));
            }
        }
        if response.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if response.clicked() {
            let pointer = ui.input(|i| i.pointer.interact_pos());
            let on_fold = pointer.is_some_and(|at| fold.expand(3.0).contains(at));
            if node.folder || (on_fold && folds) {
                if !self.open.remove(&node.path) {
                    self.open.insert(node.path.clone());
                }
            } else if opens {
                asked.open = Some((node.path.clone(), None));
            } else {
                asked.note = Some(format!(
                    "{}: the editor has no workspace for {} yet.",
                    self.short(&node.path),
                    sort.plural()
                ));
            }
        }
        let short = self.short(&node.path);
        response.context_menu(|ui| {
            if opens && ui.button("Open").clicked() {
                asked.open = Some((node.path.clone(), None));
            }
            let in_panels = node.path.starts_with(self.places.ui.join("panels"));
            if in_panels && ui.button("New panel…").clicked() {
                asked.new_panel = true;
            }
            if node.folder && ui.button("New folder…").clicked() {
                asked.new_folder = Some(node.path.clone());
            }
            if !node.folder && self.places.manages(&node.path) {
                ui.separator();
                for (label, what) in [
                    ("Rename…", FileAsk::Rename),
                    ("Duplicate", FileAsk::Duplicate),
                    ("Delete…", FileAsk::Delete),
                ] {
                    if ui.button(label).clicked() {
                        asked.file = Some((node.path.clone(), what));
                    }
                }
                ui.separator();
            }
            if ui.button("Show in Explorer").clicked() {
                asked.reveal = Some(node.path.clone());
            }
            if ui.button("Copy path").clicked() {
                ui.ctx().copy_text(short.replace('\\', "/"));
                asked.note = Some(format!("Copied {}.", short.replace('\\', "/")));
            }
        });
        if response.hovered() && !response.context_menu_opened() {
            let mut said = vec![short.clone()];
            if let Some(mark) = mark {
                if !mark.about.is_empty() {
                    said.push(mark.about.clone());
                }
                if mark.changed {
                    said.push("Has changes that are not saved.".to_owned());
                }
                said.extend(mark.errors.iter().cloned());
                said.extend(mark.warnings.iter().cloned());
            }
            if sort == File::Component {
                said.push("Drag it onto a screen to put an instance there.".to_owned());
            }
            if sort == File::Piece {
                said.push("Drag it into a story to use it there.".to_owned());
            }
            response.on_hover_text(said.join("\n"));
        }
    }

    /// A variant of an effect, under its file.
    #[allow(clippy::too_many_arguments)]
    fn variant(
        &mut self,
        ui: &mut Ui,
        of: &Node,
        variant: &str,
        changed: bool,
        depth: usize,
        look: &Look,
        asked: &mut Asked,
    ) {
        let size = vec2(ui.available_width(), ROW);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let is_active = look.active == Some((of.path.as_path(), Some(variant)));
        let painter = ui.painter().clone();
        if is_active {
            painter.rect_filled(rect, 3.0, ui.visuals().selection.bg_fill);
        } else if response.hovered() {
            painter.rect_filled(rect, 3.0, ui.visuals().widgets.hovered.weak_bg_fill);
        }
        let color = if is_active {
            Color32::WHITE
        } else {
            ui.visuals().text_color()
        };
        let left = rect.left() + 4.0 + depth as f32 * STEP;
        let picture = Rect::from_min_size(pos2(left + 15.0, rect.top() + 3.0), vec2(18.0, 18.0));
        icons::file(&painter, picture, File::Variant, color);
        let at = pos2(left + 39.0, rect.center().y);
        let font = FontId::proportional(13.5);
        painter.text(at, Align2::LEFT_CENTER, variant, font, color);
        if changed {
            painter.circle_filled(pos2(rect.right() - 10.0, rect.center().y), 3.5, CHANGED);
        }
        if response.clicked() {
            asked.open = Some((of.path.clone(), Some(variant.to_owned())));
        }
        let stem = of.path.file_stem().unwrap_or_default().to_string_lossy();
        let mut said =
            format!("The variant \"{variant}\" of {stem}. A script plays it with :{variant} behind the name.");
        if changed {
            said += "\nIts settings were changed and are not saved.";
        }
        response.on_hover_text(said);
    }
}

fn triangle(painter: &egui::Painter, fold: Rect, open: bool, color: Color32) {
    let c = fold.center();
    let points = if open {
        vec![
            c + vec2(-4.5, -2.5),
            c + vec2(4.5, -2.5),
            c + vec2(0.0, 3.5),
        ]
    } else {
        vec![
            c + vec2(-2.5, -4.5),
            c + vec2(3.5, 0.0),
            c + vec2(-2.5, 4.5),
        ]
    };
    painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("mmo-editor-project-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        for sub in ["ui/panels", "ui/components", "vfx/pictures", "models"] {
            std::fs::create_dir_all(folder.join(sub)).unwrap();
        }
        for file in [
            "ui/hud.json",
            "ui/styles.json",
            "ui/panels/shop.json",
            "ui/components/bar.component",
            "vfx/campfire.vfx",
            "vfx/campfire.variants",
            "vfx/pictures/spark.png",
            "models/wolf.glb",
        ] {
            std::fs::write(folder.join(file), b"").unwrap();
        }
        folder
    }

    #[test]
    fn a_file_is_sorted_by_where_it_is_and_what_it_ends_with() {
        let assets = PathBuf::from("assets");
        let project = Project::new(
            Some(assets.clone()),
            assets.join("ui"),
            assets.join("vfx"),
            None,
        );
        let sort = |path: &str| project.places.sort(&assets.join(path));
        assert_eq!(sort("ui/hud.json"), File::Screen);
        assert_eq!(sort("ui/styles.json"), File::Styles);
        assert_eq!(sort("ui/panels/shop.json"), File::Screen);
        assert_eq!(sort("ui/components/bar.component"), File::Component);
        assert_eq!(sort("vfx/campfire.vfx"), File::Effect);
        assert_eq!(sort("vfx/pictures/spark.png"), File::Picture);
        assert_eq!(sort("models/wolf.glb"), File::Model);
        assert_eq!(sort("townsfolk.toml"), File::Data);
        assert!(project.places.opens(&assets.join("vfx/campfire.vfx")));
        // A model is looked at, the file with its numbers is not.
        assert!(project.places.opens(&assets.join("models/wolf.glb")));
        assert!(!project.places.opens(&assets.join("models/wolf.bin")));
        assert_eq!(project.roots, vec![assets]);
    }

    #[test]
    fn folders_come_first_and_the_variants_file_is_not_listed() {
        let assets = folder("list");
        let names = |folder: &Path| -> Vec<String> {
            let nodes = Project::read(folder);
            nodes.into_iter().map(|node| node.name).collect()
        };
        assert_eq!(names(&assets), ["models", "ui", "vfx"]);
        assert_eq!(names(&assets.join("vfx")), ["pictures", "campfire.vfx"]);
        assert_eq!(
            names(&assets.join("ui")),
            ["components", "panels", "hud.json", "styles.json"]
        );
        let mut all = Vec::new();
        Project::read_all(&assets, &mut all);
        assert_eq!(all.len(), 7);
        std::fs::remove_dir_all(assets).unwrap();
    }

    #[test]
    fn folders_elsewhere_are_roots_of_their_own_and_paths_are_named_from_above() {
        let assets = PathBuf::from("game").join("assets");
        let other = PathBuf::from("elsewhere").join("effects");
        let mut project =
            Project::new(Some(assets.clone()), assets.join("ui"), other.clone(), None);
        assert_eq!(project.roots, vec![assets.clone(), other.clone()]);
        let short = project.short(&assets.join("ui").join("hud.json"));
        assert_eq!(short.replace('\\', "/"), "assets/ui/hud.json");
        let deep = assets.join("models").join("town").join("well.glb");
        assert!(!project.open.contains(&assets.join("models")));
        project.reveal(&deep);
        assert!(project.open.contains(&assets.join("models").join("town")));
        assert!(project.open.contains(&assets.join("models")));
    }
}
