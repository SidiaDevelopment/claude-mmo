//! All things of one kind.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Index;

use ids::Id;

/// A data holder: one thing with its number, its text key and its values.
pub trait Thing {
    type Id: Id;

    fn id(&self) -> Self::Id;

    /// For data files, tools and logs. The game itself goes by the id.
    fn key(&self) -> &str;
}

/// The things of one kind, in the order of their ids.
#[derive(Debug, Clone)]
pub struct Registry<T: Thing> {
    /// Ascending by id.
    things: Vec<T>,
    /// Where in `things` an id is.
    index: HashMap<T::Id, usize>,
    keys: HashMap<String, T::Id>,
}

/// As a list of the things.
impl<T: Thing + serde::Serialize> serde::Serialize for Registry<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(&self.things)
    }
}

impl<T: Thing> Default for Registry<T> {
    fn default() -> Self {
        Self {
            things: Vec::new(),
            index: HashMap::new(),
            keys: HashMap::new(),
        }
    }
}

impl<T: Thing> FromIterator<T> for Registry<T> {
    /// Of things with the same id or key, the last one stays; the loader
    /// refuses such data before it gets here.
    fn from_iter<I: IntoIterator<Item = T>>(things: I) -> Self {
        let mut registry = Self::default();
        for thing in things {
            registry.insert(thing);
        }
        registry
    }
}

impl<T: Thing> Registry<T> {
    pub fn get(&self, id: T::Id) -> Option<&T> {
        self.things.get(*self.index.get(&id)?)
    }

    pub fn contains(&self, id: T::Id) -> bool {
        self.index.contains_key(&id)
    }

    /// For what people write: options, scripts, tools and tests.
    pub fn by_key(&self, key: &str) -> Option<&T> {
        self.get(self.id_of(key)?)
    }

    pub fn id_of(&self, key: &str) -> Option<T::Id> {
        self.keys.get(key).copied()
    }

    /// What to call an id in a log line: its key, or the number of one that
    /// is not known here.
    pub fn label(&self, id: T::Id) -> Cow<'_, str> {
        match self.get(id) {
            Some(thing) => Cow::Borrowed(thing.key()),
            None => Cow::Owned(format!("{} {id}", T::Id::KIND)),
        }
    }

    /// Ascending by id.
    pub fn iter(&self) -> std::slice::Iter<'_, T> {
        self.things.iter()
    }

    pub fn len(&self) -> usize {
        self.things.len()
    }

    pub fn is_empty(&self) -> bool {
        self.things.is_empty()
    }

    /// To change values. The id and the key have to stay as they are.
    pub fn get_mut(&mut self, id: T::Id) -> Option<&mut T> {
        self.things.get_mut(*self.index.get(&id)?)
    }

    /// See [`Registry::get_mut`].
    pub fn by_key_mut(&mut self, key: &str) -> Option<&mut T> {
        self.get_mut(self.id_of(key)?)
    }

    /// See [`Registry::get_mut`].
    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, T> {
        self.things.iter_mut()
    }

    /// Takes the place of whatever had the same id or the same key.
    pub fn insert(&mut self, thing: T) {
        self.things
            .retain(|t| t.id() != thing.id() && t.key() != thing.key());
        let place = self.things.partition_point(|t| t.id() < thing.id());
        self.things.insert(place, thing);
        self.index_again();
    }

    pub fn retain(&mut self, keep: impl FnMut(&T) -> bool) {
        self.things.retain(keep);
        self.index_again();
    }

    fn index_again(&mut self) {
        let ids = self.things.iter().map(Thing::id);
        self.index = ids.enumerate().map(|(i, id)| (id, i)).collect();
        let keys = self.things.iter().map(|t| (t.key().to_owned(), t.id()));
        self.keys = keys.collect();
    }
}

impl<'a, T: Thing> IntoIterator for &'a Registry<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// `data.items["wolf_pelt"]`, for tests: panics if there is no such key.
impl<T: Thing> Index<&str> for Registry<T> {
    type Output = T;

    fn index(&self, key: &str) -> &T {
        match self.by_key(key) {
            Some(thing) => thing,
            None => panic!("there is no {} {key:?}", T::Id::KIND),
        }
    }
}

macro_rules! things {
    ($($holder:ty: $id:ty;)+) => {$(
        impl Thing for $holder {
            type Id = $id;

            fn id(&self) -> $id {
                self.id
            }

            fn key(&self) -> &str {
                &self.key
            }
        }
    )+};
}

things! {
    crate::ItemDef: ids::ItemId;
    crate::MonsterDef: ids::MonsterId;
    crate::NpcDef: ids::NpcId;
    crate::SkillDef: ids::SkillId;
    crate::MapDef: ids::MapId;
    crate::ActivityDef: ids::ActivityId;
    crate::Spot: ids::SpotId;
    crate::Person: ids::PersonId;
    // Everybody who lives on a map goes by the id and the key of the map.
    crate::People: ids::MapId;
}
