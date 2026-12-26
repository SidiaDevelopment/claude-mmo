//! What stands on maps: `maps/components/<key>.component`. A thing of a map is an
//! instance of one.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::text::{is_false, is_one, is_zero, one, Fields, Page};
use super::FARTHEST;

/// Folder of the components below `maps`.
pub const FOLDER: &str = "components";
const VERSION: u64 = 1;
/// So deep may parts be within parts.
pub const MAX_DEPTH: usize = 4;

/// Something that is in the way of feet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "snake_case", deny_unknown_fields)]
pub enum Solid {
    Box {
        /// [x, z], from the origin of the component; on a map for a wall.
        center: [f32; 2],
        half: [f32; 2],
        height: f32,
        /// Degrees; +z turns towards +x.
        #[serde(default, skip_serializing_if = "is_zero")]
        yaw: f32,
        /// Players walk through it, the people of the map go around it: a bush, a crate.
        #[serde(default, skip_serializing_if = "is_false")]
        soft: bool,
    },
    Cylinder {
        center: [f32; 2],
        radius: f32,
        height: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        soft: bool,
    },
}

impl Solid {
    pub fn is_soft(&self) -> bool {
        let (Self::Box { soft, .. } | Self::Cylinder { soft, .. }) = self;
        *soft
    }

    pub fn center(&self) -> [f32; 2] {
        let (Self::Box { center, .. } | Self::Cylinder { center, .. }) = self;
        *center
    }

    pub(crate) fn is_valid(&self) -> bool {
        let size = |v: &f32| *v > 0.0 && *v <= FARTHEST;
        let near = |v: &f32| v.abs() <= FARTHEST;
        match self {
            Self::Box {
                center,
                half,
                height,
                yaw,
                ..
            } => {
                center.iter().all(near)
                    && half.iter().all(size)
                    && size(height)
                    && yaw.abs() <= 360.0
            }
            Self::Cylinder {
                center,
                radius,
                height,
                ..
            } => center.iter().all(near) && size(radius) && size(height),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkKind {
    /// The place before a door.
    Door,
    Seat,
    /// Where somebody stands to do something.
    Work,
}

/// A named place on a component, for the spots and homes of people.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mark {
    pub key: String,
    pub kind: MarkKind,
    /// [x, z]
    pub at: [f32; 2],
    #[serde(default, skip_serializing_if = "is_zero")]
    pub yaw: f32,
    /// More places like it, for others who do the same there: along a bench.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beside: Vec<[f32; 2]>,
}

/// What a thing does besides standing there. The client decides how it looks and sounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Behaviour {
    House,
    /// People are heard in it in the evening.
    Tavern,
    /// Its bell strikes the hours.
    Church,
    Mill,
    /// Turns in the wind around its z axis.
    Sails,
    Fountain,
    /// The market is heard around it.
    Market,
    /// The same, and one sees through it, over the counter and below the cloth.
    MarketStall,
    /// One sees through it: a stall, a rack.
    Stall,
    /// Not drawn while it hides the player.
    Tree,
    /// Floats on the sea, tied to the nearest post of a pier.
    Boat,
    /// Boats are tied to it, and the sea is heard below it.
    Pier,
    /// Waves break at it: with spray, with a little foam, with foam around thin posts.
    Rock,
    Stones,
    Posts,
}

/// Another component at a place of this one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub is: String,
    /// [x, z]
    pub at: [f32; 2],
    #[serde(default, skip_serializing_if = "is_zero")]
    pub yaw: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub lift: f32,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub scale: f32,
}

/// Strength, flutter, and the height of what stands still: how a plant moves in the wind.
pub type Sway = [f32; 3];

#[derive(Debug, Clone, PartialEq)]
pub struct Component {
    pub key: String,
    /// "Timber house"
    pub name: String,
    /// The heading under which lists show it.
    pub category: String,
    /// Path under `assets/`. None: only its parts are seen.
    pub model: Option<Arc<str>>,
    /// Where it belongs: "ground", "wall", "hung", "sill".
    pub mount: String,
    pub sway: Option<Sway>,
    pub solid: Vec<Solid>,
    pub marks: Vec<Mark>,
    pub behaviour: Option<Behaviour>,
    pub parts: Vec<Part>,
}

impl Component {
    /// `file`: its name, `<key>.component`.
    pub fn parse(file: &str, text: &str) -> Result<Self, String> {
        let mut fields = Fields::read(file, text, "component", VERSION)?;
        let kind: String = fields.required("kind")?;
        if kind != "map" {
            return Err(fields.error(format!("it is of kind {kind:?} instead of \"map\"")));
        }
        let component = Self {
            key: fields.required("key")?,
            name: fields.required("name")?,
            category: fields.required("category")?,
            model: fields.optional::<String>("model")?.map(Arc::from),
            mount: fields.optional("mount")?.unwrap_or_else(|| "ground".into()),
            sway: fields.optional("sway")?,
            solid: fields.list("solid", "solid")?,
            marks: fields.list("marks", "mark")?,
            behaviour: fields.optional("behaviour")?,
            parts: fields.list("parts", "part")?,
        };
        let problem = component.problem();
        if let Some(problem) = problem {
            return Err(fields.error(problem));
        }
        if file.strip_suffix(".component") != Some(&component.key) {
            let key = &component.key;
            return Err(fields.error(format!("it must be in a file named {key}.component")));
        }
        fields.finish()?;
        Ok(component)
    }

    /// What is wrong with it alone.
    fn problem(&self) -> Option<String> {
        if !super::is_key(&self.key) {
            return Some("the key must be lowercase letters, digits or _".into());
        }
        if self.name.trim().is_empty() || self.category.trim().is_empty() {
            return Some("needs a name and a category".into());
        }
        if self.model.as_deref().is_some_and(|m| !is_asset(m)) {
            return Some("the model must be a path under assets like models/well.gltf".into());
        }
        if self.model.is_none() && self.parts.is_empty() {
            return Some("needs a model or parts".into());
        }
        if !["ground", "wall", "hung", "sill"].contains(&&*self.mount) {
            return Some(format!(
                "mount is {:?}; it must be ground, wall, hung or sill",
                self.mount
            ));
        }
        if !self
            .sway
            .iter()
            .flatten()
            .all(|v| (0.0..=100.0).contains(v))
        {
            return Some("sway must be three numbers from 0 on".into());
        }
        if !self.solid.iter().all(Solid::is_valid) {
            return Some("a solid needs a place and a size above 0".into());
        }
        let near = |v: &f32| v.abs() <= FARTHEST;
        let mut keys = BTreeSet::new();
        for mark in &self.marks {
            if !super::is_key(&mark.key) || !keys.insert(&mark.key) {
                return Some(format!("mark {:?}: needs a key of its own", mark.key));
            }
            let places = mark.beside.iter().chain([&mark.at]);
            if !places.flatten().chain([&mark.yaw]).all(near) {
                return Some(format!("mark {}: is nowhere", mark.key));
            }
        }
        for part in &self.parts {
            let numbers = [part.at[0], part.at[1], part.yaw, part.lift];
            if !numbers.iter().all(near) || !(0.01..=100.0).contains(&part.scale) {
                return Some(format!("part {}: is nowhere", part.is));
            }
        }
        None
    }

    pub fn to_text(&self) -> String {
        let mut page = Page::new();
        page.field("component", &VERSION);
        page.field("kind", &"map");
        page.field("key", &self.key);
        page.field("name", &self.name);
        page.field("category", &self.category);
        if let Some(model) = &self.model {
            page.field("model", &&**model);
        }
        page.field("mount", &self.mount);
        if let Some(sway) = &self.sway {
            page.field("sway", sway);
        }
        if !self.solid.is_empty() {
            page.list("solid", &self.solid);
        }
        if !self.marks.is_empty() {
            page.list("marks", &self.marks);
        }
        if let Some(behaviour) = &self.behaviour {
            page.field("behaviour", behaviour);
        }
        if !self.parts.is_empty() {
            page.list("parts", &self.parts);
        }
        page.finish()
    }

    pub fn mark(&self, key: &str) -> Option<&Mark> {
        self.marks.iter().find(|mark| mark.key == key)
    }
}

/// A file below `assets/`, and nothing outside of it.
pub(crate) fn is_asset(path: &str) -> bool {
    let plain = |part: &str| {
        let allowed = |c: char| c.is_ascii_alphanumeric() || "_-.".contains(c);
        !part.is_empty() && !part.starts_with('.') && part.chars().all(allowed)
    };
    path.contains('/') && path.split('/').all(plain)
}

/// All components, by key.
#[derive(Debug, Clone, Default)]
pub struct Components(BTreeMap<String, Arc<Component>>);

impl Components {
    /// Reads all `*.component` in a folder. Without the folder there are none.
    pub fn load(folder: &Path) -> Result<Self, String> {
        let mut all = BTreeMap::new();
        for path in super::files(folder, "component")? {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let text = super::read(&path)?;
            let component = Component::parse(&name, &text)?;
            all.insert(component.key.clone(), Arc::new(component));
        }
        Self::new(all.into_values())
    }

    /// Refuses parts that are not there, contain themselves or go too deep.
    pub fn new(components: impl IntoIterator<Item = Arc<Component>>) -> Result<Self, String> {
        let components = components.into_iter().map(|c| (c.key.clone(), c));
        let all = Self(components.collect());
        for component in all.0.values() {
            all.check_parts(component, &mut vec![&component.key])?;
        }
        Ok(all)
    }

    fn check_parts<'a>(
        &'a self,
        component: &'a Component,
        within: &mut Vec<&'a str>,
    ) -> Result<(), String> {
        let first = within.first().copied().unwrap_or_default();
        for part in &component.parts {
            let Some(inner) = self.0.get(&part.is) else {
                return Err(format!(
                    "{}.component: there is no component {:?} for its part",
                    component.key, part.is
                ));
            };
            if within.contains(&&*inner.key) {
                return Err(format!("{first}.component: {} contains itself", inner.key));
            }
            if within.len() > MAX_DEPTH {
                return Err(format!(
                    "{first}.component: parts within parts go deeper than {MAX_DEPTH}"
                ));
            }
            within.push(&inner.key);
            self.check_parts(inner, within)?;
            within.pop();
        }
        Ok(())
    }

    pub fn get(&self, key: &str) -> Option<&Arc<Component>> {
        self.0.get(key)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Arc<Component>> {
        self.0.values()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
