//! What stands on maps: the `.component` files in `maps/components` and the folders in it.
//! A thing of a map is an instance of one. It names the id of the component; what the
//! component and its file are called is only for people.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;

use ids::asset::{missing, refresh_label, AssetId, Claimed};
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
        /// Its size stays when an instance is stretched: the pieces of a wall that are made to
        /// fit then still meet. Means nothing for a wall of a map.
        #[serde(default, skip_serializing_if = "is_false")]
        rigid: bool,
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
    /// The id of the component, which decides, and its name for whoever reads the file.
    pub is: AssetId,
    #[serde(default)]
    pub name: String,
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
    /// Random, and never another one.
    pub id: AssetId,
    /// For people, in lists and beside each use: "timber_house". Several may have the same.
    pub name: String,
    /// What lists show instead of the name, where that says too little: "Old oak".
    pub title: Option<String>,
    /// The heading under which lists show it.
    pub category: String,
    /// Path under `assets/`. None: only its parts are seen.
    pub model: Option<Arc<str>>,
    /// Where it belongs: "ground", "wall", "hung", "sill".
    pub mount: String,
    pub sway: Option<Sway>,
    pub solid: Vec<Solid>,
    /// The corners [x, z] of the ground that it covers besides its solids: no grass grows
    /// there. None: it covers nothing, or no more than they do.
    pub bare: Option<[[f32; 2]; 2]>,
    pub marks: Vec<Mark>,
    pub behaviour: Option<Behaviour>,
    pub parts: Vec<Part>,
}

impl Component {
    /// `file`: its name, for messages.
    pub fn parse(file: &str, text: &str) -> Result<Self, String> {
        let mut fields = Fields::read(file, text, "component", VERSION)?;
        let id = fields.required("id")?;
        let kind: String = fields.required("kind")?;
        if kind != "map" {
            return Err(fields.error(format!("it is of kind {kind:?} instead of \"map\"")));
        }
        let component = Self {
            id,
            name: fields.required("name")?,
            title: fields.optional("title")?,
            category: fields.required("category")?,
            model: fields.optional::<String>("model")?.map(Arc::from),
            mount: fields.optional("mount")?.unwrap_or_else(|| "ground".into()),
            sway: fields.optional("sway")?,
            solid: fields.list("solid", "solid")?,
            bare: fields.optional("bare")?,
            marks: fields.list("marks", "mark")?,
            behaviour: fields.optional("behaviour")?,
            parts: fields.list("parts", "part")?,
        };
        let problem = component.problem();
        if let Some(problem) = problem {
            return Err(fields.error(problem));
        }
        fields.finish()?;
        Ok(component)
    }

    /// What is wrong with it alone.
    pub fn problem(&self) -> Option<String> {
        if self.name.trim().is_empty() || self.category.trim().is_empty() {
            return Some("needs a name and a category".into());
        }
        if self
            .title
            .as_ref()
            .is_some_and(|title| title.trim().is_empty())
        {
            return Some("the title is empty; leave it out instead".into());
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
        if let Some([low, high]) = &self.bare {
            let in_order = low[0] < high[0] && low[1] < high[1];
            if !in_order || !low.iter().chain(high).all(near) {
                return Some("bare must be two corners, the smaller numbers first".into());
            }
        }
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
                return Some(format!("part {:?}: is nowhere", part.name));
            }
        }
        None
    }

    pub fn to_text(&self) -> String {
        let mut page = Page::new();
        page.field("component", &VERSION);
        page.field("id", &self.id);
        page.field("kind", &"map");
        page.field("name", &self.name);
        if let Some(title) = &self.title {
            page.field("title", title);
        }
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
        if let Some(bare) = &self.bare {
            page.field("bare", bare);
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

    /// What lists call it.
    pub fn shown(&self) -> &str {
        self.title.as_deref().unwrap_or(&self.name)
    }

    pub fn mark(&self, key: &str) -> Option<&Mark> {
        self.marks.iter().find(|mark| mark.key == key)
    }

    /// Brings the names beside the ids of its parts up to date: for whoever writes the
    /// file. Says whether one has changed.
    pub fn refresh_labels(&mut self, components: &Components) -> bool {
        let mut changed = false;
        for part in &mut self.parts {
            changed |= refresh_label(&mut part.name, components.name(part.is));
        }
        changed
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

/// All components, by name and then by file.
#[derive(Debug, Clone, Default)]
pub struct Components {
    all: Vec<Entry>,
    by_id: HashMap<AssetId, usize>,
}

#[derive(Debug, Clone)]
struct Entry {
    /// Within the folder of the components: "trees/oak.component".
    file: String,
    component: Arc<Component>,
}

impl Components {
    /// Reads all `*.component` in a folder and the folders in it. Without the folder there
    /// are none.
    pub fn load(folder: &Path) -> Result<Self, String> {
        let mut all = Vec::new();
        for path in super::files_below(folder, "component")? {
            let file = ids::asset::file_in(folder, &path);
            let component = Component::parse(&file, &super::read(&path)?)?;
            all.push((file, Arc::new(component)));
        }
        Self::new(all)
    }

    /// Each with its file, for messages. Refuses an id that two files have, and parts that
    /// are not there, contain themselves or go too deep.
    pub fn new(
        components: impl IntoIterator<Item = (String, Arc<Component>)>,
    ) -> Result<Self, String> {
        let components = components.into_iter();
        let entries = components.map(|(file, component)| Entry { file, component });
        let mut all: Vec<Entry> = entries.collect();
        all.sort_by(|a, b| (&a.component.name, &a.file).cmp(&(&b.component.name, &b.file)));
        let by_id = all.iter().enumerate();
        let by_id = by_id.map(|(i, entry)| (entry.component.id, i)).collect();
        let all = Self { all, by_id };
        all.claim(&mut Claimed::default())?;
        for entry in &all.all {
            all.check_parts(entry, &mut vec![entry])?;
        }
        Ok(all)
    }

    /// The same with another state of one of them, or with one more. `file`: see
    /// [`Self::file`].
    pub fn with(&self, file: &str, component: Component) -> Result<Self, String> {
        let others = self.all.iter().filter(|e| e.component.id != component.id);
        let others = others.map(|entry| (entry.file.clone(), entry.component.clone()));
        let others: Vec<_> = others.collect();
        Self::new(
            others
                .into_iter()
                .chain([(file.to_owned(), Arc::new(component))]),
        )
    }

    /// Notes their ids as used, so that nothing else can have one of them.
    pub(crate) fn claim(&self, claimed: &mut Claimed) -> Result<(), String> {
        let mut all = self.all.iter();
        all.try_for_each(|entry| claimed.claim(entry.component.id, &entry.file))
    }

    fn entry(&self, id: AssetId) -> Option<&Entry> {
        self.by_id.get(&id).map(|i| &self.all[*i])
    }

    fn check_parts<'a>(
        &'a self,
        entry: &'a Entry,
        within: &mut Vec<&'a Entry>,
    ) -> Result<(), String> {
        let first = within.first().map_or("", |entry| &entry.file);
        for part in &entry.component.parts {
            let Some(inner) = self.entry(part.is) else {
                let missing = missing("component", part.is, &part.name);
                return Err(format!("{}: its part: {missing}", entry.file));
            };
            let name = &inner.component.name;
            let is_it = |outer: &&Entry| outer.component.id == inner.component.id;
            if within.iter().any(is_it) {
                return Err(format!("{first}: {name:?} contains itself"));
            }
            if within.len() > MAX_DEPTH {
                return Err(format!(
                    "{first}: parts within parts go deeper than {MAX_DEPTH}"
                ));
            }
            within.push(inner);
            self.check_parts(inner, within)?;
            within.pop();
        }
        Ok(())
    }

    pub fn get(&self, id: AssetId) -> Option<&Arc<Component>> {
        self.entry(id).map(|entry| &entry.component)
    }

    /// What it is called now.
    pub fn name(&self, id: AssetId) -> Option<&str> {
        self.entry(id).map(|entry| entry.component.name.as_str())
    }

    /// Its file within the folder of the components.
    pub fn file(&self, id: AssetId) -> Option<&str> {
        self.entry(id).map(|entry| entry.file.as_str())
    }

    pub fn iter(&self) -> impl Iterator<Item = &Arc<Component>> {
        self.all.iter().map(|entry| &entry.component)
    }

    pub fn len(&self) -> usize {
        self.all.len()
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }
}
