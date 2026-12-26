//! Other stories while the core runs (for development, see [`crate::reload`]).

use std::sync::Arc;

use protocol::GameEvent;

use super::map::MapState;
use super::{Phase, Sim};
use gamedata::GameData;

impl Sim {
    /// Puts the stories that wait in place of the old ones, between two ticks.
    /// Not while an exchange of a story is being written: what belongs to it
    /// has to be done with the stories that asked for it.
    pub(super) fn swap_stories(&mut self) {
        if self.new_stories.is_none() || self.maps.iter().any(MapState::writes_exchange) {
            return;
        }
        let Some(data) = self.new_stories.take() else {
            return;
        };
        self.data = data.clone();
        for map in &mut self.maps {
            map.change_stories(data.clone());
        }
        // Those who are loaded, but not on a map yet.
        for stay in self.stays.values_mut() {
            if let Phase::Waiting { character, .. } = &mut stay.phase {
                character.stories.reload(&data.stories);
            }
        }
        tracing::info!(stories = data.stories.len(), "the stories were read again");
    }
}

impl MapState {
    fn writes_exchange(&self) -> bool {
        let mut players = self.players.values();
        players.any(|player| player.character.stories.pending.is_some())
    }

    fn change_stories(&mut self, data: Arc<GameData>) {
        self.data = data.clone();
        let players: Vec<_> = self.players.keys().copied().collect();
        for id in players {
            self.end_talk(id, None);
            if let Some(player) = self.players.get_mut(&id) {
                player.character.stories.reload(&data.stories);
            }
            self.dismiss_followers(id);
            self.send(id, GameEvent::StoriesReloaded);
            self.enter_stories(id);
        }
    }
}
