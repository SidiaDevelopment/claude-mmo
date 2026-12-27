//! One screen that is open in the editor, with everything about how it is
//! looked at and worked on.

use std::collections::HashSet;

use engine::egui::{self, Pos2, Rect, Ui};
use ids::AssetId;
use interface::screen::{join, Element, Kind, Screen};
use interface::{catalogue, Catalogue};
use interface::{component, Component};

use crate::canvas::{Drag, View};
use crate::edit::Document;
use crate::preview::Preview;
use crate::workspace::{templates, Shared, Want};

/// What the side of the window shows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Element,
    Preview,
}

/// What can be asked for in the menu of an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// The index in [`templates`].
    Add(usize),
    Copy,
    Cut,
    Paste,
    Duplicate,
    Front,
    Forward,
    Backward,
    Back,
    Parent,
    Rename,
    Delete,
    /// Keeps the element as a component and leaves an instance of it.
    MakeComponent,
    /// Puts the elements of its component in the place of an instance.
    Unpack,
    /// Opens the component of an instance.
    OpenComponent,
}

pub struct Editing {
    pub doc: Document,
    pub preview: Preview,
    /// `None`: the screen is fitted into the window.
    pub view: Option<View>,
    /// How big the screen is shown now, 1 being one pixel a point.
    pub zoom_shown: f32,
    pub(crate) drag: Option<Drag>,
    /// The lines of what the dragged element snapped to.
    pub(crate) guides: Vec<[Pos2; 2]>,
    /// The name that is being written: for which element, and the text.
    pub(crate) naming: Option<(String, String)>,
    /// The name field wants the keyboard.
    pub(crate) focus_name: bool,
    /// The text field of the chosen element wants the keyboard.
    pub(crate) focus_text: bool,
    /// Elements whose children the list does not show.
    pub(crate) collapsed: HashSet<String>,
    /// The element that is being dragged in the list.
    pub(crate) list_drag: Option<String>,
    /// Where on the screen the menu was opened.
    pub(crate) menu_at: Option<Pos2>,
    pub(crate) tab: Tab,
    /// For a component: how big its instances are made. A screen has none.
    pub component_size: Option<[f32; 2]>,
    saved_size: Option<[f32; 2]>,
    /// Which component it is; a screen is none.
    component_id: Option<AssetId>,
}

impl Editing {
    pub fn new(screen: Screen) -> Self {
        Self {
            preview: Preview::new(catalogue::of(&screen.name)),
            doc: Document::new(screen),
            view: None,
            zoom_shown: 1.0,
            drag: None,
            guides: Vec::new(),
            naming: None,
            focus_name: false,
            focus_text: false,
            collapsed: HashSet::new(),
            list_drag: None,
            menu_at: None,
            tab: Tab::Element,
            component_size: None,
            saved_size: None,
            component_id: None,
        }
    }

    /// A component to work on, like a screen of its own size.
    pub fn of_component(component: &Component) -> Self {
        let mut editing = Self::new(component.screen());
        editing.component_size = Some(component.size);
        editing.saved_size = Some(component.size);
        editing.component_id = Some(component.id);
        editing
    }

    /// The component as it is now, if this is one.
    pub fn component(&self) -> Option<Component> {
        let size = self.component_size?;
        let screen = &self.doc.screen;
        Some(Component {
            id: self.component_id?,
            ..Component::new(&screen.name, size, screen.elements.clone())
        })
    }

    pub fn changed(&self) -> bool {
        self.doc.changed() || self.component_size != self.saved_size
    }

    pub fn mark_saved(&mut self) {
        self.doc.mark_saved();
        self.saved_size = self.component_size;
    }

    /// The screen with the elements of its components in its instances.
    pub fn shown(&self, shared: &Shared) -> Screen {
        component::expand(&self.doc.screen, &mut |id| {
            shared.components.get(&id).cloned()
        })
    }

    /// Adds an instance of a component, with its middle at `at` on the screen.
    pub fn instance(&mut self, id: AssetId, at: Option<Pos2>, shared: &mut Shared) {
        let Some(component) = shared.components.get(&id).cloned() else {
            shared.note = "This component cannot be used.".to_owned();
            return;
        };
        let name = &component.name;
        let inside = |component: &Component, own| {
            let uses = component::uses(&component.screen());
            component.id == own || uses.iter().any(|u| u.component == own)
        };
        if self.component_id.is_some_and(|own| inside(&component, own)) {
            shared.note = format!("A component cannot be in itself: {name} is or holds this one.");
            return;
        }
        let kind = component.instance(name).kind;
        self.add(name, component.size, kind, at, shared);
    }

    /// Makes a group of the chosen instance that no longer follows its component.
    fn unpack(&mut self, shared: &mut Shared) {
        let Some(chosen) = self.doc.selected.clone() else {
            return;
        };
        let Some(instance) = self.doc.screen.find(&chosen) else {
            return;
        };
        let read = &mut |id| shared.components.get(&id).cloned();
        let Some(mut group) = component::unpacked(instance, read) else {
            shared.note = "Only an instance whose component is there can be unpacked.".to_owned();
            return;
        };
        fn point_into(elements: &mut [Element], instance: &str) {
            for element in elements {
                for pointer in element.pointers_mut() {
                    *pointer = join(instance, pointer);
                }
                point_into(&mut element.children, instance);
            }
        }
        point_into(&mut group.children, &chosen);
        if let Some(element) = self.doc.screen.find_mut(&chosen) {
            *element = group;
            shared.note = format!(
                "Unpacked {}: it no longer follows its component.",
                self.full(&chosen)
            );
        }
    }

    pub fn catalogue(&self) -> &'static Catalogue {
        catalogue::of(&self.doc.screen.name)
    }

    pub fn area(&self, shared: &Shared) -> Rect {
        let size = self.component_size.map_or(shared.shape.size(), Into::into);
        Rect::from_min_size(Pos2::ZERO, size)
    }

    /// The reference as code and other files name the element.
    pub fn full(&self, reference: &str) -> String {
        join(&self.doc.screen.name, reference)
    }

    pub fn copy(&mut self, shared: &mut Shared) {
        let chosen = self.doc.selected.as_deref();
        if let Some(element) = chosen.and_then(|c| self.doc.screen.find(c)) {
            shared.clipboard = Some(element.clone());
            shared.note = format!("Copied {}.", element.name);
        }
    }

    pub fn paste(&mut self, shared: &mut Shared) {
        if let Some(element) = shared.clipboard.clone() {
            let reference = self.doc.paste(element);
            shared.note = format!("Pasted {}.", self.full(&reference));
        }
    }

    /// Adds an element, with its middle at `at` on the screen if given.
    pub fn add(
        &mut self,
        name: &str,
        size: [f32; 2],
        kind: Kind,
        at: Option<Pos2>,
        shared: &mut Shared,
    ) {
        let reference = self.doc.add(name, size, kind);
        if let Some(at) = at {
            let rect = Rect::from_center_size(at.round(), size.into());
            self.doc.set_rect(&reference, rect, self.area(shared));
        }
        self.tab = Tab::Element;
        shared.note = format!("Added {}.", self.full(&reference));
    }

    /// Lets the name of the chosen element be written.
    pub fn start_naming(&mut self) {
        if let Some(chosen) = &self.doc.selected {
            let (_, name) = interface::screen::split(chosen);
            self.naming = Some((chosen.clone(), name.to_owned()));
            self.focus_name = true;
            self.tab = Tab::Element;
        }
    }

    pub fn apply(&mut self, ask: Ask, shared: &mut Shared) {
        match ask {
            Ask::Add(index) => {
                if let Some((_, name, size, kind)) =
                    templates(self.catalogue()).into_iter().nth(index)
                {
                    let at = self.menu_at;
                    self.add(name, size, kind, at, shared);
                }
            }
            Ask::Copy => self.copy(shared),
            Ask::Cut => {
                self.copy(shared);
                self.doc.delete();
            }
            Ask::Paste => self.paste(shared),
            Ask::Duplicate => self.doc.duplicate(),
            Ask::Front => self.doc.send_to_edge(true),
            Ask::Forward => self.doc.shift(false),
            Ask::Backward => self.doc.shift(true),
            Ask::Back => self.doc.send_to_edge(false),
            Ask::Parent => self.doc.select_parent(),
            Ask::Rename => self.start_naming(),
            Ask::Delete => self.doc.delete(),
            Ask::Unpack => self.unpack(shared),
            Ask::MakeComponent => shared.want = self.doc.selected.clone().map(Want::MakeComponent),
            Ask::OpenComponent => {
                let chosen = self.doc.selected.as_deref();
                let chosen = chosen.and_then(|c| self.doc.screen.find(c));
                if let Some(Kind::Instance { component, .. }) = chosen.map(|e| &e.kind) {
                    shared.want = Some(Want::Open(*component));
                }
            }
        }
    }
}

/// The menu of an element, on the screen and in the list. Returns what was
/// asked for.
pub fn menu(
    ui: &mut Ui,
    catalogue: &Catalogue,
    chosen: Option<&Element>,
    can_paste: bool,
) -> Option<Ask> {
    let mut ask = None;
    let mut item = |ui: &mut Ui, enabled: bool, text: &str, keys: &str, what: Ask| {
        let button = egui::Button::new(text).shortcut_text(keys);
        if ui.add_enabled(enabled, button).clicked() {
            ask = Some(what);
            ui.close();
        }
    };
    let any = chosen.is_some();
    ui.menu_button("Add here", |ui| {
        for (index, (label, ..)) in templates(catalogue).into_iter().enumerate() {
            item(ui, true, label, "", Ask::Add(index));
        }
    });
    ui.separator();
    item(ui, any, "Copy", "Ctrl+C", Ask::Copy);
    item(ui, any, "Cut", "Ctrl+X", Ask::Cut);
    item(ui, can_paste, "Paste", "Ctrl+V", Ask::Paste);
    item(ui, any, "Duplicate", "Ctrl+D", Ask::Duplicate);
    ui.separator();
    item(ui, any, "Bring to front", "Ctrl+]", Ask::Front);
    item(ui, any, "Bring forward", "", Ask::Forward);
    item(ui, any, "Send backward", "", Ask::Backward);
    item(ui, any, "Send to back", "Ctrl+[", Ask::Back);
    ui.separator();
    item(ui, any, "Choose what it is in", "", Ask::Parent);
    item(ui, any, "Rename", "F2", Ask::Rename);
    item(ui, any, "Delete", "Del", Ask::Delete);
    ui.separator();
    let instance = chosen.is_some_and(|e| matches!(e.kind, Kind::Instance { .. }));
    if instance {
        item(ui, true, "Open its component", "", Ask::OpenComponent);
        item(
            ui,
            true,
            "Unpack (stop following the component)",
            "",
            Ask::Unpack,
        );
    } else {
        item(ui, any, "Make a component of it", "", Ask::MakeComponent);
    }
    ask
}
