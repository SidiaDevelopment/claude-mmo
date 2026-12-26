//! Names for what the server says by number. This client's data may be older than the
//! server's: a number that it does not have gets a placeholder and one line in the log.

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex, PoisonError};

use gamedata::ids::Id;
use gamedata::{GameData, Registry, Thing};
use protocol::{ItemId, MapId};

/// The thing with this number. Without it the caller shows a placeholder.
pub fn known<T: Thing>(registry: &Registry<T>, id: T::Id) -> Option<&T> {
    static MISSING: LazyLock<Mutex<HashSet<(&str, u16)>>> = LazyLock::new(Mutex::default);
    let found = registry.get(id);
    if found.is_none() {
        let kind = T::Id::KIND;
        let mut missing = MISSING.lock().unwrap_or_else(PoisonError::into_inner);
        if missing.insert((kind, id.number())) {
            tracing::warn!("the server speaks of {kind} {id}, which is not in this client's data");
        }
    }
    found
}

pub fn item_name(data: &GameData, item: ItemId) -> &str {
    known(&data.items, item).map_or("Unknown item", |d| &d.name)
}

/// "Wolf Pelt x3", or only the name for a single one.
pub fn stack_name(data: &GameData, item: ItemId, quantity: u32) -> String {
    let name = item_name(data, item);
    if quantity > 1 {
        format!("{name} x{quantity}")
    } else {
        name.to_owned()
    }
}

pub fn map_name(data: &GameData, map: MapId) -> &str {
    known(&data.maps, map).map_or("Unknown place", |m| &m.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing::data;

    #[test]
    fn unknown_numbers_have_a_placeholder() {
        let data = data();
        assert_eq!(item_name(&data, data.items["wolf_pelt"].id), "Wolf Pelt");
        assert_eq!(item_name(&data, ItemId(0)), "Unknown item");
        assert_eq!(stack_name(&data, ItemId(60_000), 3), "Unknown item x3");
        assert_eq!(map_name(&data, MapId(u16::MAX)), "Unknown place");
    }
}
