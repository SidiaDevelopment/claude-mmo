//! Reacts to what the gateways report: keeps one worker per online
//! character and hands it the character's requests.

use std::collections::HashMap;
use std::sync::Arc;

use edge_link::{Arrival, Handler, Hub, Player, Players};
use protocol::{SocialError, SocialEvent, SocialRequest};
use tokio::sync::{mpsc, Notify};
use uuid::Uuid;

use crate::announcer::{Announcement, Presence};
use crate::worker::Worker;
use crate::App;

/// Requests of one character waiting for the one being carried out.
const QUEUE: usize = 32;

struct Seat {
    id: u64,
    requests: mpsc::Sender<SocialRequest>,
    stale: Arc<Notify>,
}

pub struct Desk {
    app: Arc<App>,
    announcements: mpsc::UnboundedSender<Announcement>,
    seats: HashMap<Uuid, Seat>,
    last_id: u64,
}

impl Desk {
    pub fn new(app: Arc<App>, announcements: mpsc::UnboundedSender<Announcement>) -> Self {
        Self {
            app,
            announcements,
            seats: HashMap::new(),
            last_id: 0,
        }
    }

    /// The character's state may have changed: send it, if it is online.
    /// Several calls in quick succession may produce a single state.
    pub fn refresh(&self, character: Uuid) {
        if let Some(seat) = self.seats.get(&character) {
            seat.stale.notify_one();
        }
    }

    pub fn refresh_all(&self) {
        for seat in self.seats.values() {
            seat.stale.notify_one();
        }
    }

    /// False for the worker of an earlier visit that is still finishing.
    pub fn is_current(&self, character: Uuid, worker: u64) -> bool {
        self.seats.get(&character).is_some_and(|s| s.id == worker)
    }

    fn announce(&self, player: &Player, presence: Presence) {
        // Fails only while the service stops.
        let _ = self.announcements.send(Announcement {
            character: player.character,
            name: player.name.clone(),
            presence,
        });
    }
}

impl Handler for Desk {
    const NOT_IN_WORLD: SocialEvent = SocialEvent::RequestFailed {
        error: SocialError::NotInWorld,
    };

    fn online(&mut self, hub: &Hub<Self>, players: &Players, character: Uuid, arrival: Arrival) {
        let Some(player) = players.get(character) else {
            return;
        };
        if !self.seats.contains_key(&character) {
            let (requests, queue) = mpsc::channel(QUEUE);
            let stale = Arc::new(Notify::new());
            self.last_id += 1;
            let worker = Worker {
                id: self.last_id,
                character,
                name: player.name.clone(),
                app: self.app.clone(),
                hub: hub.clone(),
                stale: stale.clone(),
            };
            tokio::spawn(worker.run(queue));
            let seat = Seat {
                id: self.last_id,
                requests,
                stale,
            };
            self.seats.insert(character, seat);
        }
        self.refresh(character);
        match arrival {
            Arrival::Entered => self.announce(player, Presence::Online),
            Arrival::NewSession | Arrival::Moved => self.announce(player, Presence::Moved),
            Arrival::Again => {}
        }
    }

    fn offline(&mut self, _: &Players, player: Player) {
        // The worker finishes what is in its queue and ends.
        self.seats.remove(&player.character);
        self.app.invites.drop_to(player.character);
        self.announce(&player, Presence::Offline);
    }

    fn request(&mut self, players: &Players, character: Uuid, request: SocialRequest) {
        let accepted = self
            .seats
            .get(&character)
            .is_some_and(|seat| seat.requests.try_send(request).is_ok());
        if !accepted {
            let error = SocialError::Unavailable;
            players.send(character, &SocialEvent::RequestFailed { error });
        }
    }
}
