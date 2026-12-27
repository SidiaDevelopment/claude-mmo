//! Components: pieces that are made once and used in many places.
//!
//! A component is a file of its own (`title_bar.component`) that holds elements. A
//! screen, or another component, has an *instance* of it: an element that only names
//! the component and says where it stands. When the component changes, every instance of
//! it changes with it.
//!
//! A component has a random id in its file, and an instance names that. What the component
//! and its file are called is only for people: the file can be renamed, and moved into
//! folders within the folder of the components.
//!
//! The words: a **component** is the piece that is kept, an **instance** is one use of
//! it, and to **update** is to bring the instances up to a changed component (the
//! game and the editor do that by themselves when the file is saved).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ids::asset::{file_in, files, missing, refresh_label, AssetId, Claimed};
use serde::{Deserialize, Serialize};
pub use serde_json::Value;

use crate::file::locate;
use crate::screen::{clean_name, join, Element, Kind, Screen, Tint};

/// Where the components of the interface are, from the folder of the game.
pub const FOLDER: &str = "assets/ui/components";
/// What a file of a component ends in.
pub const EXTENSION: &str = "component";
/// The version of the format that is written.
pub const VERSION: u32 = 1;
/// How deep components may be in components. Deeper, or a component in itself, shows
/// nothing.
const DEPTH: usize = 12;

/// The components the game was built with: they are there even without their
/// files. A file with the same id takes their place.
const BUILT_IN: &[&str] = &[
    include_str!("../../../assets/ui/components/button.component"),
    include_str!("../../../assets/ui/components/main_button.component"),
    include_str!("../../../assets/ui/components/confirm_button.component"),
    include_str!("../../../assets/ui/components/danger_button.component"),
    include_str!("../../../assets/ui/components/close_button.component"),
];

fn all_built_in() -> impl Iterator<Item = Component> {
    let texts = BUILT_IN.iter();
    texts.filter_map(|text| Component::parse(text).ok())
}

/// A component the game was built with.
pub fn built_in(id: AssetId) -> Option<Component> {
    all_built_in().find(|component| component.id == id)
}

/// The same by its name, for code that makes screens of its own.
pub fn built_in_named(name: &str) -> Option<Component> {
    all_built_in().find(|component| component.name == name)
}

/// A piece of the interface that is kept in a file of its own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Component {
    /// The version of the format, for files that are read much later.
    pub component: u32,
    /// Random, and never another one.
    pub id: AssetId,
    /// For people: in lists, and beside the id in each instance.
    pub name: String,
    /// How big an instance is when it is made. The elements are placed in a
    /// rectangle of this size, as on a screen.
    pub size: [f32; 2],
    pub elements: Vec<Element>,
}

impl Component {
    /// With an id of its own.
    pub fn new(name: &str, size: [f32; 2], elements: Vec<Element>) -> Self {
        Self {
            component: VERSION,
            id: AssetId::new_random(),
            name: clean_name(name),
            size,
            elements,
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let component: Self = serde_json::from_str(text).map_err(|error| error.to_string())?;
        if component.component > VERSION {
            return Err(format!(
                "it is of version {}, newer than this program knows ({VERSION})",
                component.component
            ));
        }
        Ok(component)
    }

    /// As the editor saves it.
    pub fn to_text(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).expect("a component is plain data");
        text.push('\n');
        text
    }

    /// The elements as a screen, to check and to work on them.
    pub fn screen(&self) -> Screen {
        Screen {
            name: self.name.clone(),
            elements: self.elements.clone(),
        }
    }

    /// An element that is an instance of this component.
    pub fn instance(&self, name: &str) -> Element {
        let kind = Kind::Instance {
            component: self.id,
            component_name: self.name.clone(),
            set: BTreeMap::new(),
        };
        Element::new(name, self.size, kind)
    }
}

/// The file that a new component of this name gets in `folder`.
pub fn path(folder: &Path, name: &str) -> PathBuf {
    folder.join(format!("{name}.{EXTENSION}"))
}

/// Reads a component and refuses one that is not sound.
pub fn load(path: &Path) -> Result<Component, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let component = Component::parse(&text)
        .map_err(|error| format!("{} is not a component: {error}", path.display()))?;
    match component.screen().problems().first() {
        Some(problem) => Err(format!("{}: {problem}", path.display())),
        None => Ok(component),
    }
}

/// Gives every instance in the screen the elements of its component, so that it can
/// be laid out and drawn like any other screen. `read` finds a component by its id.
/// What points at an element inside a component is made to point at it inside
/// the instance.
pub fn expand(screen: &Screen, read: &mut dyn FnMut(AssetId) -> Option<Component>) -> Screen {
    fn walk(
        elements: &mut [Element],
        parent: &str,
        within: &mut Vec<AssetId>,
        read: &mut dyn FnMut(AssetId) -> Option<Component>,
    ) {
        for element in elements {
            let reference = join(parent, &element.name);
            let Kind::Instance { component, set, .. } = &element.kind else {
                walk(&mut element.children, &reference, within, read);
                continue;
            };
            // Whatever a file may say: what is in an instance comes from its component.
            element.children.clear();
            if within.len() >= DEPTH || within.contains(component) {
                continue;
            }
            let Some(found) = read(*component) else {
                continue;
            };
            let mut inside = found.elements;
            point_into(&mut inside, &reference);
            within.push(*component);
            walk(&mut inside, &reference, within, read);
            within.pop();
            // Last, so that what is set here wins over what a component in the
            // component sets.
            for (key, value) in set {
                set_field(&mut inside, key, value);
            }
            element.children = inside;
        }
    }
    /// In a component, elements point at each other from the component on.
    fn point_into(elements: &mut [Element], instance: &str) {
        for element in elements {
            for pointer in element.pointers_mut() {
                *pointer = join(instance, pointer);
            }
            point_into(&mut element.children, instance);
        }
    }
    let mut expanded = screen.clone();
    walk(&mut expanded.elements, "", &mut Vec::new(), read);
    expanded
}

/// The reference and the field of a key of what an instance sets:
/// `button/label.text`.
pub fn key_parts(key: &str) -> Option<(&str, &str)> {
    key.rsplit_once('.')
}

/// The key of a field of an element in a component.
pub fn key_of(reference: &str, field: &str) -> String {
    format!("{reference}.{field}")
}

/// A colour as it is in a file, and back.
pub fn tint_value(tint: Tint) -> Value {
    serde_json::to_value(tint).unwrap_or(Value::Null)
}

pub fn value_tint(value: &Value) -> Option<Tint> {
    serde_json::from_value(value.clone()).ok()
}

/// The value of a field of an element, as it is in a file.
pub fn field(element: &Element, field: &str) -> Option<serde_json::Value> {
    let mut bare = element.clone();
    bare.children.clear();
    serde_json::to_value(&bare).ok()?.get(field).cloned()
}

/// Gives a field of one of `elements` another value. What does not fit (no
/// such element, a value the field cannot have) changes nothing.
fn set_field(elements: &mut [Element], key: &str, value: &serde_json::Value) {
    let Some((reference, field)) = key_parts(key) else {
        return;
    };
    let mut names = reference.split('/');
    let first = names.next().unwrap_or_default();
    let Some(mut found) = elements.iter_mut().find(|e| e.name == first) else {
        return;
    };
    for name in names {
        match found.children.iter_mut().find(|e| e.name == name) {
            Some(child) => found = child,
            None => return,
        }
    }
    if matches!(field, "name" | "type" | "children") {
        return;
    }
    let children = std::mem::take(&mut found.children);
    let changed = serde_json::to_value(&*found).ok().and_then(|mut stored| {
        stored
            .as_object_mut()?
            .insert(field.to_owned(), value.clone());
        serde_json::from_value::<Element>(stored).ok()
    });
    if let Some(changed) = changed {
        *found = changed;
    }
    found.children = children;
}

/// An element that is an instance of a component.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Use {
    /// The reference of the instance: "window/close".
    pub element: String,
    pub component: AssetId,
    /// What the instance says that the component is called.
    pub label: String,
}

/// All instances in a screen, without those in their components.
pub fn uses(screen: &Screen) -> Vec<Use> {
    fn walk(elements: &[Element], parent: &str, uses: &mut Vec<Use>) {
        for element in elements {
            let reference = join(parent, &element.name);
            walk(&element.children, &reference, uses);
            if let Kind::Instance {
                component,
                component_name,
                ..
            } = &element.kind
            {
                uses.push(Use {
                    element: reference,
                    component: *component,
                    label: component_name.clone(),
                });
            }
        }
    }
    let mut uses = Vec::new();
    walk(&screen.elements, "", &mut uses);
    uses
}

/// What is wrong with the instances in a screen: those whose component is nowhere, in words.
/// `is_there`: whether there is a component with this id.
pub fn missing_in(screen: &Screen, is_there: &mut dyn FnMut(AssetId) -> bool) -> Vec<String> {
    let gone = uses(screen).into_iter().filter(|u| !is_there(u.component));
    let gone = gone.map(|u| {
        let missing = missing("component", u.component, &u.label);
        format!("{:?}: {missing}", u.element)
    });
    gone.collect()
}

/// Brings what the instances say that their components are called up to date: for whoever
/// writes the file. `name`: what a component is called now. Says whether one has changed.
pub fn refresh_labels(elements: &mut [Element], name: &dyn Fn(AssetId) -> Option<String>) -> bool {
    let mut changed = false;
    for element in elements {
        if let Kind::Instance {
            component,
            component_name,
            ..
        } = &mut element.kind
        {
            changed |= refresh_label(component_name, name(*component).as_deref());
        }
        changed |= refresh_labels(&mut element.children, name);
    }
    changed
}

/// Puts the elements of its component in the place of an instance: a group that no
/// longer follows the component. `None`: `instance` is not an instance, or its component is
/// gone.
pub fn unpacked(
    instance: &Element,
    read: &mut dyn FnMut(AssetId) -> Option<Component>,
) -> Option<Element> {
    let Kind::Instance { component, set, .. } = &instance.kind else {
        return None;
    };
    let found = read(*component)?;
    let mut group = instance.clone();
    group.kind = Kind::Group;
    group.children = found.elements;
    // What the instance set is what its elements are from now on.
    for (key, value) in set {
        set_field(&mut group.children, key, value);
    }
    Some(group)
}

/// The components in their folder and the folders in it, read when the first one is asked
/// for and again when their files have changed.
pub struct Components {
    folder: Option<PathBuf>,
    /// None: nobody has asked yet.
    files: Option<BTreeMap<PathBuf, File>>,
}

struct File {
    stamp: Option<SystemTime>,
    component: Result<Component, String>,
}

impl Components {
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self {
            folder,
            files: None,
        }
    }

    /// With the folder of the game, found like its other files.
    pub fn located() -> Self {
        Self::new(locate(FOLDER))
    }

    /// Reads what is new or has changed, and forgets what is gone. True if there was
    /// anything of that.
    fn look(&mut self) -> bool {
        let paths = self
            .folder
            .as_deref()
            .map(|folder| files(folder, EXTENSION));
        let paths = paths.and_then(Result::ok).unwrap_or_default();
        let mut before = self.files.take().unwrap_or_default();
        let mut changed = false;
        let mut now = BTreeMap::new();
        for path in paths {
            let stamp = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            let known = before.remove(&path).filter(|file| file.stamp == stamp);
            let file = known.unwrap_or_else(|| {
                changed = true;
                let component = load(&path);
                File { stamp, component }
            });
            now.insert(path, file);
        }
        self.files = Some(now);
        changed || !before.is_empty()
    }

    fn sound(&mut self) -> impl Iterator<Item = &Component> {
        if self.files.is_none() {
            self.look();
        }
        let files = self.files.iter().flat_map(BTreeMap::values);
        files.filter_map(|file| file.component.as_ref().ok())
    }

    pub fn get(&mut self, id: AssetId) -> Option<Component> {
        let found = self.sound().find(|component| component.id == id).cloned();
        found.or_else(|| built_in(id))
    }

    /// The files that cannot be used, and why: also one whose id another file has.
    pub fn problems(&mut self) -> Vec<String> {
        if self.files.is_none() {
            self.look();
        }
        let folder = self.folder.clone().unwrap_or_default();
        let mut claimed = Claimed::default();
        let files = self.files.iter().flatten();
        let problems = files.filter_map(|(path, file)| match &file.component {
            Ok(component) => claimed.claim(component.id, &file_in(&folder, path)).err(),
            Err(problem) => Some(problem.clone()),
        });
        problems.collect()
    }

    /// Looks for changed files. True if there was one: what was made of the components is
    /// to be made again.
    pub fn refresh(&mut self) -> bool {
        self.files.is_some() && self.look()
    }

    /// The screen with the elements of its components in its instances.
    pub fn expand(&mut self, screen: &Screen) -> Screen {
        expand(screen, &mut |id| self.get(id))
    }

    /// See [`missing_in`].
    pub fn missing_in(&mut self, screen: &Screen) -> Vec<String> {
        missing_in(screen, &mut |id| self.get(id).is_some())
    }
}

#[cfg(test)]
mod tests {
    use engine::egui::{pos2, vec2, Rect};

    use super::*;

    #[test]
    fn an_instance_has_its_own_size_and_words() {
        let main = built_in_named("main_button").unwrap();
        let mut respawn = main.instance("respawn");
        respawn.size = [300.0, 50.0];
        respawn.offset = [10.0, 20.0];
        let Kind::Instance { set, .. } = &mut respawn.kind else {
            unreachable!();
        };
        set.insert(key_of("button", "action"), "respawn".into());
        set.insert(key_of("button/label", "text"), "Respawn (R)".into());
        // What does not fit changes nothing.
        set.insert(key_of("button/label", "text_size"), "big".into());
        set.insert(key_of("button/nothing", "text"), "x".into());
        let screen = Screen {
            name: "death".to_owned(),
            elements: vec![respawn],
        };
        let shown = expand(&screen, &mut built_in);
        assert_eq!(shown.problems(), Vec::<String>::new());
        let button = shown.find("respawn/button").unwrap();
        let Kind::Button {
            action,
            image,
            label,
            ..
        } = &button.kind
        else {
            panic!("{:?}", button.kind);
        };
        assert_eq!(
            (action.as_str(), image.as_str()),
            ("respawn", "respawn/button/face")
        );
        let Kind::Text {
            text, text_size, ..
        } = &shown.find(label).unwrap().kind
        else {
            panic!();
        };
        assert_eq!((text.as_str(), *text_size > 1.0), ("Respawn (R)", true));
        // The face fills the instance, whatever size the component has.
        let layout = shown.layout(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0)));
        let whole = Rect::from_min_size(pos2(10.0, 20.0), vec2(300.0, 50.0));
        assert_eq!(layout.rect("respawn/button/face"), Some(whole));
        // Unpacked, it is the same elements, its own.
        let group = unpacked(&screen.elements[0], &mut built_in).unwrap();
        assert!(
            matches!(&group.children[0].kind, Kind::Button { action, .. } if action == "respawn")
        );
    }
    use crate::screen::{Anchor, Attach};
    use crate::style;

    fn frame(name: &str, size: [f32; 2]) -> Element {
        Element::image(name, size, style::PANEL)
    }

    fn title_bar() -> Component {
        let mut close = frame("close", [20.0, 20.0]);
        close.attach = Some(Attach {
            element: "bar".to_owned(),
            point: Anchor::TopRight,
        });
        close.anchor = Anchor::TopRight;
        Component::new(
            "Title Bar",
            [200.0, 30.0],
            vec![frame("bar", [200.0, 30.0]), close],
        )
    }

    #[test]
    fn a_cast_has_the_elements_of_its_component_where_it_stands() {
        let component = title_bar();
        assert_eq!(component.name, "title_bar");
        let mut window = frame("window", [300.0, 200.0]);
        window.offset = [100.0, 50.0];
        let mut instance = component.instance("top");
        instance.offset = [10.0, 5.0];
        window.children.push(instance);
        let screen = Screen {
            name: "test".to_owned(),
            elements: vec![window],
        };
        let [used] = &uses(&screen)[..] else {
            panic!("one instance");
        };
        assert_eq!(
            (used.element.as_str(), used.label.as_str()),
            ("window/top", "title_bar")
        );
        let expanded = expand(&screen, &mut |id| {
            (id == component.id).then(|| component.clone())
        });
        assert_eq!(expanded.problems(), Vec::<String>::new());
        let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 1000.0));
        let layout = expanded.layout(area);
        let bar = layout.rect("window/top/bar").unwrap();
        assert_eq!(bar.min, pos2(110.0, 55.0));
        // What hangs on an element of the component hangs on it in the instance.
        let close = layout.rect("window/top/close").unwrap();
        assert_eq!(close.right_top(), bar.right_top());
        // The screen itself is as it was: an instance is only a name.
        assert!(screen.find("window/top").unwrap().children.is_empty());
    }

    #[test]
    fn a_component_in_itself_or_a_missing_one_shows_nothing() {
        let own = Component::new("own", [10.0, 10.0], Vec::new());
        let around = Component::new("around", [10.0, 10.0], vec![own.instance("again")]);
        let mut within = own.clone();
        within.elements = vec![around.instance("inner")];
        let both = |id: AssetId| [&within, &around].into_iter().find(|c| c.id == id).cloned();
        let screen = Screen {
            name: "test".to_owned(),
            elements: vec![
                own.instance("first"),
                Component::new("gone", [1.0, 1.0], vec![]).instance("x"),
            ],
        };
        let mut read = both;
        let expanded = expand(&screen, &mut read);
        assert!(expanded.find("first/inner/again").is_some());
        assert!(expanded.find("first/inner/again/inner").is_none());
        assert!(expanded.find("x").unwrap().children.is_empty());
        let problems = missing_in(&screen, &mut |id| both(id).is_some());
        assert_eq!(problems.len(), 1);
        assert!(problems[0].starts_with("\"x\": the component \"gone\" ("));
    }

    #[test]
    fn components_are_files_that_are_read_again_when_they_change() {
        let folder = std::env::temp_dir().join(format!("mmo-components-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let component = title_bar();
        let file = path(&folder, &component.name);
        std::fs::write(&file, component.to_text()).unwrap();
        let mut components = Components::new(Some(folder.clone()));
        assert_eq!(components.get(component.id), Some(component.clone()));
        assert!(!components.refresh());

        let mut bigger = component.clone();
        bigger.size = [400.0, 30.0];
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::write(&file, bigger.to_text()).unwrap();
        assert!(components.refresh());
        assert_eq!(components.get(component.id), Some(bigger.clone()));

        let instance = component.instance("top");
        let group = unpacked(&instance, &mut |id| components.get(id)).unwrap();
        assert_eq!(group.kind, Kind::Group);
        assert_eq!(group.children.len(), 2);

        // Another name and another folder change nothing, a copy is told.
        std::fs::create_dir_all(folder.join("bars")).unwrap();
        let moved = folder.join("bars/top.component");
        std::fs::rename(&file, &moved).unwrap();
        assert!(components.refresh());
        assert_eq!(components.get(component.id), Some(bigger));
        assert_eq!(components.problems(), Vec::<String>::new());
        std::fs::copy(&moved, folder.join("copy.component")).unwrap();
        assert!(components.refresh());
        let problems = components.problems();
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("bars/top.component and copy.component"));
        // An old name beside an id is brought up to date.
        let mut screen = vec![instance];
        assert!(refresh_labels(&mut screen, &|_| Some("top".into())));
        assert!(!refresh_labels(&mut screen, &|_| Some("top".into())));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
