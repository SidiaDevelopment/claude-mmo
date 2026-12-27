//! The real maps, for tests.

use std::path::{Path, PathBuf};

use gamedata::GameData;

use crate::coast::Coast;

pub fn data() -> GameData {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    GameData::load(dir).expect("data/ must load")
}

/// With the maps as they are planned: without what lies beyond a coast.
pub fn lands() -> GameData {
    let mut data = data();
    for map in data.maps.iter_mut() {
        *map = Coast::land(map).into_owned();
    }
    data
}

pub fn assets() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

/// Reads the assets of the game.
pub fn reader() -> assets::Reader {
    assets::Reader::new(&assets::Files::new(assets()))
}
