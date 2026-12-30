//! Quests for a party: whoever begins one asks those who are near.

use collision::distance;
use protocol::{EntityId, GameEvent, StoryId, TICK_HZ};
use serde::{Deserialize, Serialize};
use story::Entry;
use uuid::Uuid;

use super::border::Message;
use super::map::MapState;
use super::wire;
use crate::social::Parties;

/// Nobody farther away than this is asked, in metres.
const NEAR: f32 = 30.0;
const OFFER_SECONDS: u8 = 30;
/// Open offers of one player. More than there are players in a party.
const MAX_OFFERS: usize = 8;

/// A quest that a player can join.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub(super) struct Offer {
    #[serde(with = "wire::entry")]
    entry: Entry,
    /// The tick at which it is over.
    until: u32,
}

impl MapState {
    /// Asks the parties of those who have begun a quest that is for all.
    pub(super) fn offer_quests(&mut self, parties: &Parties) {
        let until = self.tick.saturating_add(u32::from(OFFER_SECONDS) * TICK_HZ);
        for (from, entry) in std::mem::take(&mut self.shares) {
            let Some(leader) = self.player(from) else {
                continue;
            };
            let Some(party) = parties.get(&leader.character.id) else {
                continue;
            };
            let (name, at) = (leader.character.name.clone(), leader.character.position);
            let members = self.players.iter().filter(|(id, player)| {
                **id != from
                    && player.is_active()
                    && player.session.is_some()
                    && parties.get(&player.character.id) == Some(party)
                    && distance(at, player.character.position) <= NEAR
            });
            let members: Vec<EntityId> = members.map(|(id, _)| *id).collect();
            // Their own cores know whether they can.
            let abroad = self.ghosts.values().filter_map(|ghost| {
                let character = ghost.character().filter(|_| ghost.is_prey())?;
                let is_member = parties.get(&character) == Some(party);
                (is_member && distance(at, ghost.position) <= NEAR)
                    .then_some((ghost.area, character))
            });
            let abroad: Vec<(u8, Uuid)> = abroad.collect();
            let offer = Offer { entry, until };
            for id in members {
                self.offer_quest(id, offer, &name);
            }
            for (area, character) in abroad {
                let from = name.clone();
                let offer = Message::Offer {
                    character,
                    offer,
                    from,
                };
                self.post(area, offer);
            }
        }
    }

    /// Asks a player whether it joins, if it can.
    fn offer_quest(&mut self, id: EntityId, offer: Offer, from: &str) {
        let entry = offer.entry;
        let can = self.ask_stories(id, |stories, view, _| stories.is_due(entry, view));
        let Some(player) = self.players.get_mut(&id).filter(|_| can == Some(true)) else {
            return;
        };
        let tick = self.tick;
        let offers = &mut player.offers;
        offers.retain(|o| o.until > tick && o.entry.story != entry.story);
        if offers.len() >= MAX_OFFERS {
            return;
        }
        offers.push(offer);
        let event = GameEvent::QuestOffered {
            story: entry.story,
            from: from.to_owned(),
            seconds: OFFER_SECONDS,
        };
        self.send(id, event);
    }

    /// Somebody on another core has begun a quest and asks a member of the party here.
    pub(super) fn offer_from_abroad(&mut self, character: Uuid, offer: Offer, from: String) {
        let mut players = self.players.iter();
        if let Some((id, player)) = players.find(|(_, p)| p.character.id == character) {
            if player.is_active() && player.session.is_some() {
                self.offer_quest(*id, offer, &from);
            }
            return;
        }
        // It has gone on meanwhile.
        let mut ghosts = self.ghosts.values();
        let owner = ghosts.find(|g| g.character() == Some(character));
        if let Some(area) = owner.map(|g| g.area) {
            let offer = Message::Offer {
                character,
                offer,
                from,
            };
            self.post(area, offer);
        }
    }

    /// `AnswerQuest`. Without effect if there is no such offer, or no more.
    pub(super) fn answer_offer(&mut self, id: EntityId, story: StoryId, accept: bool) {
        let tick = self.tick;
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        let offers = &mut player.offers;
        let Some(place) = offers.iter().position(|o| o.entry.story == story) else {
            return;
        };
        let offer = offers.remove(place);
        if !accept || tick >= offer.until {
            return;
        }
        // Much can have happened since it was asked.
        let entry = offer.entry;
        let can = self.ask_stories(id, |stories, view, _| stories.is_due(entry, view));
        if can == Some(true) {
            self.begin_all(id, vec![entry]);
            self.go_on(id);
        } else {
            self.notice(id, "You can no longer begin this quest.");
        }
    }
}
