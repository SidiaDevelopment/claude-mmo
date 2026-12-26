//! The table of online characters and gateway links. Pure bookkeeping.

use protocol::MapId;
use std::collections::HashMap;

use protocol::SocialEvent;
use rpc::edge::{edge_to_gateway, EdgeToGateway, Online, ToClient};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tonic::Status;
use uuid::Uuid;

pub(crate) type LinkId = u64;

/// A character that is in the world.
#[derive(Debug, Clone)]
pub struct Player {
    pub character: Uuid,
    pub session: Uuid,
    pub name: String,
    pub map: MapId,
    gateway: String,
    /// The link that announced the session. Not the gateway's current one
    /// while the gateway is reconnecting.
    link: LinkId,
}

/// Why a character was announced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrival {
    /// It was offline before.
    Entered,
    /// It was online through another session, which is forgotten now.
    NewSession,
    /// Same session, other map.
    Moved,
    /// Nothing changed; the gateway has reconnected. Events sent meanwhile
    /// may have been lost.
    Again,
}

#[derive(Debug)]
pub(crate) enum Change {
    Online(Uuid, Arrival),
    Offline(Player),
}

struct Link {
    gateway: String,
    tx: mpsc::Sender<Result<EdgeToGateway, Status>>,
    stop: CancellationToken,
}

struct Gateway {
    link: Option<LinkId>,
    /// Changes whenever `link` does.
    epoch: u64,
}

#[derive(Default)]
pub struct Players {
    by_character: HashMap<Uuid, Player>,
    by_session: HashMap<Uuid, Uuid>,
    /// Lower-case name -> character.
    by_name: HashMap<String, Uuid>,
    links: HashMap<LinkId, Link>,
    gateways: HashMap<String, Gateway>,
    /// Source of link ids and epochs; never repeats a value.
    counter: u64,
}

impl Players {
    pub fn get(&self, character: Uuid) -> Option<&Player> {
        self.by_character.get(&character)
    }

    pub fn by_name(&self, name: &str) -> Option<&Player> {
        self.get(*self.by_name.get(&name.to_ascii_lowercase())?)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Player> {
        self.by_character.values()
    }

    /// Sends an event to a character. Does nothing if it is offline.
    pub fn send(&self, character: Uuid, event: &SocialEvent) {
        if let Some(payload) = encode(event) {
            self.send_encoded(character, payload);
        }
    }

    /// Sends one event to many characters, encoding it once.
    pub fn send_all(&self, characters: impl IntoIterator<Item = Uuid>, event: &SocialEvent) {
        if let Some(payload) = encode(event) {
            for character in characters {
                self.send_encoded(character, payload.clone());
            }
        }
    }

    fn send_encoded(&self, character: Uuid, payload: Vec<u8>) {
        if let Some(player) = self.get(character) {
            self.deliver(player.link, player.session.to_string(), payload);
        }
    }

    pub(crate) fn answer(&self, link: LinkId, session_id: String, event: &SocialEvent) {
        if let Some(payload) = encode(event) {
            self.deliver(link, session_id, payload);
        }
    }

    fn deliver(&self, link: LinkId, session_id: String, payload: Vec<u8>) {
        // No link: the gateway is reconnecting, the event is lost.
        let Some(link) = self.links.get(&link) else {
            return;
        };
        let message = EdgeToGateway {
            msg: Some(edge_to_gateway::Msg::ToClient(ToClient {
                session_id,
                payload,
            })),
        };
        if let Err(mpsc::error::TrySendError::Full(_)) = link.tx.try_send(Ok(message)) {
            if !link.stop.is_cancelled() {
                tracing::warn!(gateway = link.gateway, "gateway does not read; link closed");
                link.stop.cancel();
            }
        }
    }

    fn next(&mut self) -> u64 {
        self.counter += 1;
        self.counter
    }

    /// Registers a link, ending an older one of the same gateway. Returns
    /// the epoch to pass to [`Players::sweep`] after the grace period.
    pub(crate) fn link_opened(
        &mut self,
        gateway: String,
        tx: mpsc::Sender<Result<EdgeToGateway, Status>>,
        stop: CancellationToken,
    ) -> (LinkId, u64) {
        let (link, epoch) = (self.next(), self.next());
        let new = Gateway {
            link: Some(link),
            epoch,
        };
        if let Some(old) = self.gateways.insert(gateway.clone(), new) {
            if let Some(old) = old.link.and_then(|id| self.links.remove(&id)) {
                old.stop.cancel();
            }
        }
        self.links.insert(link, Link { gateway, tx, stop });
        (link, epoch)
    }

    /// Forgets a link. `Some(epoch)` if it was the gateway's current one.
    pub(crate) fn link_closed(&mut self, link: LinkId) -> Option<u64> {
        let gateway = self.links.remove(&link)?.gateway;
        let epoch = self.next();
        self.gateways.insert(gateway, Gateway { link: None, epoch });
        Some(epoch)
    }

    /// Removes the characters whose sessions the gateway has not announced
    /// on its current link. Does nothing if the epoch is no longer current.
    pub(crate) fn sweep(&mut self, gateway: &str, epoch: u64) -> Vec<Player> {
        let Some(current) = self.gateways.get(gateway).filter(|g| g.epoch == epoch) else {
            return Vec::new();
        };
        let link = current.link;
        let lost: Vec<Uuid> = self
            .iter()
            .filter(|p| p.gateway == gateway && Some(p.link) != link)
            .map(|p| p.character)
            .collect();
        if link.is_none() {
            self.gateways.remove(gateway);
        }
        lost.into_iter().filter_map(|c| self.remove(c)).collect()
    }

    pub(crate) fn online(&mut self, link: LinkId, online: Online) -> Vec<Change> {
        let mut changes = Vec::new();
        let Some(gateway) = self.links.get(&link).map(|l| l.gateway.clone()) else {
            return changes;
        };
        let (Ok(session), Ok(character), Ok(map)) = (
            online.session_id.parse::<Uuid>(),
            online.character_id.parse::<Uuid>(),
            MapId::try_from(online.map_id),
        ) else {
            tracing::warn!(gateway, "Online with an invalid id ignored");
            return changes;
        };
        // The session has switched to another character.
        if let Some(old) = self.by_session.get(&session).copied() {
            if old != character {
                changes.extend(self.remove(old).map(Change::Offline));
            }
        }
        let arrival = match self.by_character.get(&character) {
            None => Arrival::Entered,
            Some(old) if old.session != session => Arrival::NewSession,
            Some(old) if old.map != map => Arrival::Moved,
            Some(_) => Arrival::Again,
        };
        self.remove(character);
        self.by_session.insert(session, character);
        self.by_name
            .insert(online.character_name.to_ascii_lowercase(), character);
        let player = Player {
            character,
            session,
            name: online.character_name,
            map,
            gateway,
            link,
        };
        self.by_character.insert(character, player);
        changes.push(Change::Online(character, arrival));
        changes
    }

    /// The gateway may say this about sessions of an earlier link of its own.
    pub(crate) fn offline(&mut self, link: LinkId, session_id: &str) -> Option<Player> {
        let gateway = &self.links.get(&link)?.gateway;
        let character = *self.by_session.get(&session_id.parse::<Uuid>().ok()?)?;
        if self.get(character)?.gateway != *gateway {
            return None;
        }
        self.remove(character)
    }

    /// The character behind a session announced on this link.
    pub(crate) fn sender(&self, link: LinkId, session_id: &str) -> Option<Uuid> {
        let character = *self.by_session.get(&session_id.parse::<Uuid>().ok()?)?;
        (self.get(character)?.link == link).then_some(character)
    }

    fn remove(&mut self, character: Uuid) -> Option<Player> {
        let player = self.by_character.remove(&character)?;
        self.by_session.remove(&player.session);
        let name = player.name.to_ascii_lowercase();
        if self.by_name.get(&name) == Some(&character) {
            self.by_name.remove(&name);
        }
        Some(player)
    }
}

fn encode(event: &SocialEvent) -> Option<Vec<u8>> {
    protocol::encode(event)
        .inspect_err(|e| tracing::error!("cannot encode an event: {e}"))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOWN: MapId = MapId(1);
    const MEADOW: MapId = MapId(2);

    fn announce(session: Uuid, character: Uuid, name: &str, map: MapId) -> Online {
        Online {
            session_id: session.to_string(),
            account_id: String::new(),
            character_id: character.to_string(),
            character_name: name.into(),
            map_id: map.into(),
        }
    }

    fn open(players: &mut Players, gateway: &str) -> (LinkId, u64, CancellationToken) {
        let stop = CancellationToken::new();
        let (link, epoch) = players.link_opened(gateway.into(), mpsc::channel(4).0, stop.clone());
        (link, epoch, stop)
    }

    fn arrival(changes: &[Change]) -> Arrival {
        match changes.last() {
            Some(Change::Online(_, arrival)) => *arrival,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn arrivals_and_replaced_sessions() {
        let mut p = Players::default();
        let (link, ..) = open(&mut p, "g1");
        let (other, ..) = open(&mut p, "g2");
        let (s1, s2, alice, bob) = (
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
        );
        let changes = p.online(link, announce(s1, alice, "Alice", TOWN));
        assert_eq!(arrival(&changes), Arrival::Entered);
        let changes = p.online(link, announce(s1, alice, "Alice", TOWN));
        assert_eq!(arrival(&changes), Arrival::Again);
        let changes = p.online(link, announce(s1, alice, "Alice", MEADOW));
        assert_eq!(arrival(&changes), Arrival::Moved);
        assert_eq!(p.by_name("aLICE").unwrap().map, MEADOW);

        // A newer session, on another gateway, replaces the older one, whose
        // Offline arrives late and must not matter.
        let changes = p.online(other, announce(s2, alice, "Alice", TOWN));
        assert_eq!(arrival(&changes), Arrival::NewSession);
        assert_eq!(p.sender(link, &s1.to_string()), None);
        assert_eq!(p.sender(link, &s2.to_string()), None, "not on this link");
        assert_eq!(p.sender(other, &s2.to_string()), Some(alice));
        assert!(p.offline(link, &s1.to_string()).is_none());
        assert!(p.offline(link, &s2.to_string()).is_none());

        // The same session with another character.
        let changes = p.online(other, announce(s2, bob, "Bob", TOWN));
        assert!(matches!(&changes[..],
            [Change::Offline(a), Change::Online(b, Arrival::Entered)]
                if a.character == alice && *b == bob));
        assert!(p.by_name("alice").is_none());
        assert_eq!(p.offline(other, &s2.to_string()).unwrap().character, bob);
        assert_eq!(p.iter().count(), 0);
        assert!(p.by_session.is_empty() && p.by_name.is_empty());
    }

    #[test]
    fn invalid_ids_are_ignored() {
        let mut p = Players::default();
        let (link, ..) = open(&mut p, "g1");
        let mut online = announce(Uuid::new_v4(), Uuid::new_v4(), "Alice", TOWN);
        online.session_id = "x".repeat(5000);
        assert!(p.online(link, online).is_empty());
        assert!(p.offline(link, "").is_none());
        assert!(p.sender(link, "\0").is_none());
        assert!(p.sender(99, &Uuid::new_v4().to_string()).is_none());
    }

    #[test]
    fn sweeps_only_what_was_not_announced_again() {
        let mut p = Players::default();
        let (link, first, _) = open(&mut p, "g1");
        let ids: Vec<Uuid> = (0..3).map(|_| Uuid::new_v4()).collect();
        for (i, id) in ids.iter().enumerate() {
            p.online(link, announce(*id, *id, &format!("N{i}"), TOWN));
        }
        assert!(p.sweep("g1", first).is_empty());

        let lost = p.link_closed(link).unwrap();
        assert!(p.link_closed(link).is_none());
        let (again, epoch, _) = open(&mut p, "g1");
        assert!(p.sweep("g1", lost).is_empty(), "reconnected in time");
        p.online(again, announce(ids[0], ids[0], "N0", TOWN));
        // Said about a session of the earlier link.
        assert!(p.offline(again, &ids[1].to_string()).is_some());
        let gone = p.sweep("g1", epoch);
        assert_eq!(
            gone.iter().map(|g| g.character).collect::<Vec<_>>(),
            [ids[2]]
        );

        let epoch = p.link_closed(again).unwrap();
        assert_eq!(p.sweep("g1", epoch).len(), 1, "never came back");
        assert!(p.gateways.is_empty() && p.links.is_empty());
    }

    #[test]
    fn a_newer_link_ends_the_older_and_a_full_one_is_closed() {
        let mut p = Players::default();
        let (old, _, old_stop) = open(&mut p, "g1");
        let stop = CancellationToken::new();
        let (tx, _rx) = mpsc::channel(1);
        let (link, _) = p.link_opened("g1".into(), tx, stop.clone());
        assert!(old_stop.is_cancelled());
        assert!(p.link_closed(old).is_none(), "not current any more");
        let id = Uuid::new_v4();
        p.online(link, announce(id, id, "Alice", TOWN));
        p.send(id, &SocialEvent::PartyInvited { from: "Bob".into() });
        assert!(!stop.is_cancelled());
        p.send(id, &SocialEvent::PartyInvited { from: "Bob".into() });
        assert!(stop.is_cancelled());
    }
}
