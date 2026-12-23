//! Components: pieces that are made once and used in many places.
//!
//! A component is a file of its own (`title_bar.component`) that holds elements. A
//! screen, or another component, has an *instance* of it: an element that only names
//! the component and says where it stands. When the component changes, every instance of
//! it changes with it.
//!
//! The words: a **component** is the piece that is kept, an **instance** is one use of
//! it, and to **update** is to bring the instances up to a changed component (the
//! game and the editor do that by themselves when the file is saved).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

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
/// files. A file of the same name takes their place.
const BUILT_IN: &[&str] = &[
    include_str!("../../../assets/ui/components/button.component"),
    include_str!("../../../assets/ui/components/main_button.component"),
    include_str!("../../../assets/ui/components/confirm_button.component"),
    include_str!("../../../assets/ui/components/danger_button.component"),
    include_str!("../../../assets/ui/components/close_button.component"),
];

/// A component the game was built with.
pub fn built_in(name: &str) -> Option<Component> {
    let built = BUILT_IN
        .iter()
        .filter_map(|text| Component::parse(text).ok());
    built.into_iter().find(|component| component.name == name)
}

/// A piece of the interface that is kept in a file of its own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Component {
    /// The version of the format, for files that are read much later.
    pub component: u32,
    pub name: String,
    /// How big an instance is when it is made. The elements are placed in a
    /// rectangle of this size, as on a screen.
    pub size: [f32; 2],
    pub elements: Vec<Element>,
}

impl Component {
    pub fn new(name: &str, size: [f32; 2], elements: Vec<Element>) -> Self {
        Self {
            component: VERSION,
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
            component: self.name.clone(),
            set: BTreeMap::new(),
        };
        Element::new(name, self.size, kind)
    }
}

/// The file of a component in `folder`.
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

/// The names of all components in a folder, sorted.
pub fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == EXTENSION))
        .filter_map(|path| Some(path.file_stem()?.to_string_lossy().into_owned()))
        .collect();
    names.sort();
    names
}

/// Gives every instance in the screen the elements of its component, so that it can
/// be laid out and drawn like any other screen. `read` finds a component by name.
/// What points at an element inside a component is made to point at it inside
/// the instance.
pub fn expand(screen: &Screen, read: &mut dyn FnMut(&str) -> Option<Component>) -> Screen {
    fn walk(
        elements: &mut [Element],
        parent: &str,
        within: &mut Vec<String>,
        read: &mut dyn FnMut(&str) -> Option<Component>,
    ) {
        for element in elements {
            let reference = join(parent, &element.name);
            let Kind::Instance { component, set } = &element.kind else {
                walk(&mut element.children, &reference, within, read);
                continue;
            };
            // Whatever a file may say: what is in an instance comes from its component.
            element.children.clear();
            if within.len() >= DEPTH || within.contains(component) {
                continue;
            }
            let Some(found) = read(component) else {
                continue;
            };
            let mut inside = found.elements;
            point_into(&mut inside, &reference);
            within.push(component.clone());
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

/// The names of the components a screen has instances of, without those in them.
pub fn used(screen: &Screen) -> Vec<String> {
    fn walk(elements: &[Element], names: &mut Vec<String>) {
        for element in elements {
            if let Kind::Instance { component, .. } = &element.kind {
                if !names.contains(component) {
                    names.push(component.clone());
                }
            }
            walk(&element.children, names);
        }
    }
    let mut names = Vec::new();
    walk(&screen.elements, &mut names);
    names
}

/// Puts the elements of its component in the place of an instance: a group that no
/// longer follows the component. `None`: `instance` is not an instance, or its component is
/// gone.
pub fn unpacked(
    instance: &Element,
    read: &mut dyn FnMut(&str) -> Option<Component>,
) -> Option<Element> {
    let Kind::Instance { component, set } = &instance.kind else {
        return None;
    };
    let found = read(component)?;
    let mut group = instance.clone();
    group.kind = Kind::Group;
    group.children = found.elements;
    // What the instance set is what its elements are from now on.
    for (key, value) in set {
        set_field(&mut group.children, key, value);
    }
    Some(group)
}

/// The components in their folder, read when they are first asked for and again
/// when their file has changed.
pub struct Components {
    folder: Option<PathBuf>,
    read: HashMap<String, (Option<Component>, Option<SystemTime>)>,
}

impl Components {
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self {
            folder,
            read: HashMap::new(),
        }
    }

    /// With the folder of the game, found like its other files.
    pub fn located() -> Self {
        Self::new(locate(FOLDER))
    }

    fn stamp(&self, name: &str) -> Option<SystemTime> {
        let file = path(self.folder.as_ref()?, name);
        std::fs::metadata(file).and_then(|m| m.modified()).ok()
    }

    pub fn get(&mut self, name: &str) -> Option<Component> {
        if !self.read.contains_key(name) {
            let stamp = self.stamp(name);
            let folder = self.folder.as_ref();
            let component = folder
                .and_then(|folder| load(&path(folder, name)).ok())
                .or_else(|| built_in(name));
            self.read.insert(name.to_owned(), (component, stamp));
        }
        self.read
            .get(name)
            .and_then(|(component, _)| component.clone())
    }

    /// Forgets the components whose files have changed since they were read.
    /// True if there was one: what was made of them is to be made again.
    pub fn refresh(&mut self) -> bool {
        let names: Vec<String> = self.read.keys().cloned().collect();
        let mut changed = false;
        for name in names {
            let stamp = self.stamp(&name);
            if self.read.get(&name).is_some_and(|(_, read)| *read != stamp) {
                self.read.remove(&name);
                changed = true;
            }
        }
        changed
    }

    /// The screen with the elements of its components in its instances.
    pub fn expand(&mut self, screen: &Screen) -> Screen {
        expand(screen, &mut |name| self.get(name))
    }
}

#[cfg(test)]
mod tests {
    use engine::egui::{pos2, vec2, Rect};

    use super::*;

    #[test]
    fn an_instance_has_its_own_size_and_words() {
        let main = built_in("main_button").unwrap();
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
        assert_eq!(used(&screen), ["title_bar"]);
        let expanded = expand(&screen, &mut |name| (name == "title_bar").then(title_bar));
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
        let both = |name: &str| match name {
            "own" => Some(Component::new(
                "own",
                [10.0, 10.0],
                vec![around.instance("inner")],
            )),
            "around" => Some(around.clone()),
            _ => None,
        };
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
    }

    #[test]
    fn molds_are_files_that_are_read_again_when_they_change() {
        let folder = std::env::temp_dir().join(format!("mmo-components-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let component = title_bar();
        let file = path(&folder, &component.name);
        std::fs::write(&file, component.to_text()).unwrap();
        assert_eq!(names(&folder), ["title_bar"]);
        let mut components = Components::new(Some(folder.clone()));
        assert_eq!(components.get("title_bar"), Some(component.clone()));
        assert!(!components.refresh());

        let mut bigger = component.clone();
        bigger.size = [400.0, 30.0];
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::write(&file, bigger.to_text()).unwrap();
        assert!(components.refresh());
        assert_eq!(components.get("title_bar"), Some(bigger));

        let instance = component.instance("top");
        let group = unpacked(&instance, &mut |name| components.get(name)).unwrap();
        assert_eq!(group.kind, Kind::Group);
        assert_eq!(group.children.len(), 2);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
