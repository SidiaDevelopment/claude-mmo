//! What the simulation of one area of a large map gets from the service, and what it uses of it.
//!
//! How a character crosses a border, seen from the simulation of the source:
//!
//! 1. Wait until no operation on its items and gold is pending, and start no new one.
//! 2. [`HandOverPort::ask`]. The character goes on moving here meanwhile.
//! 3. `Moved { epoch, core_grpc_addr }`: pack its live state and the new epoch, `send` it over
//!    the [`BorderPort`], tell the gateway with `Session::send_handed_over`, and keep the
//!    character only as a copy that the other core owns. No save: this core is fenced out.
//! 4. `Attach` (as [`FromLink::AttachHandedOver`](crate::sim::FromLink)) reaches the
//!    destination a moment later, maybe before the frame of step 3.
//! 5. Whatever still arrives here for the character (moves, requests, a detach) goes over the
//!    border as well.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use protocol::{EntityId, ServerMsg};

use crate::border::BorderPort;
use crate::persistence::StayId;

/// How this core takes part in its map.
pub struct AreaStart {
    /// The area this core runs. None: it runs whole maps.
    pub area: Option<u8>,
    /// Wall-clock time of tick 0, the same on all cores of a map. The number of the current tick
    /// is [`AreaStart::tick_at`], and `world_time_at_tick_zero` is this in seconds.
    pub tick_zero_unix_ms: u64,
    /// The line to the cores of the other areas. None without an area.
    pub border: Option<Box<dyn BorderPort>>,
    /// Asks world to move the ownership of characters. None without an area.
    pub hand_overs: Option<Box<dyn HandOverPort>>,
}

impl AreaStart {
    /// A core that runs whole maps by itself; its ticks begin now.
    pub fn whole_maps() -> Self {
        Self {
            area: None,
            tick_zero_unix_ms: unix_ms(),
            border: None,
            hand_overs: None,
        }
    }

    /// The tick that is due at a wall-clock time. Before tick 0 it is 0.
    pub fn tick_at(&self, unix_ms: u64) -> u32 {
        let since = unix_ms.saturating_sub(self.tick_zero_unix_ms);
        u32::try_from(since * u64::from(protocol::TICK_HZ) / 1000).unwrap_or(u32::MAX)
    }
}

/// The wall clock in milliseconds since 1970.
pub fn unix_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |time| {
        u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
    })
}

/// A character that shall belong to the core of another area.
#[derive(Debug, Clone, PartialEq)]
pub struct HandOverCall {
    pub stay: StayId,
    /// The epoch at which this core owns it.
    pub epoch: i64,
    pub to_area: u8,
    pub x: f32,
    pub z: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HandOverAnswer {
    pub call: HandOverCall,
    pub outcome: HandOverOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandOverOutcome {
    /// The other core owns the character at this epoch.
    Moved { epoch: i64, core_grpc_addr: String },
    /// Nothing has changed: the other core is not there, or the account is busy. Try again later.
    StillOwner,
    /// This core did not own it at that epoch any more: discard it without saving.
    NotOwner,
    /// No answer. Only the database knows; ask it with `Job::Owns`. If this core is not the owner
    /// any more, the character is lost to the other core without its live state: discard it with
    /// `TransferFailed`, and the player enters again.
    Unknown,
}

/// Moves the ownership of characters between areas. Used from the simulation thread only;
/// neither call may block. Every call is answered exactly once, in any order.
pub trait HandOverPort: Send {
    fn ask(&mut self, call: HandOverCall);
    /// The answers since the last call.
    fn answers(&mut self) -> Vec<HandOverAnswer>;
}

/// What a client with the debug view (F6) has been told about who owns what. The simulation keeps
/// one per player for whom [`FromLink::DebugCores`](crate::sim::FromLink) is on, and drops
/// it when that is off or the player goes.
#[derive(Debug, Default)]
pub struct OwnerView {
    told: HashMap<EntityId, u8>,
}

impl OwnerView {
    /// The message for the client, if there is anything new. To be called every tick after the
    /// spawns were sent, with everything the player sees (itself included) and the area that owns
    /// each of it right now.
    pub fn update(&mut self, seen: impl IntoIterator<Item = (EntityId, u8)>) -> Option<ServerMsg> {
        let mut now = HashMap::with_capacity(self.told.len());
        let mut news = Vec::new();
        for (id, owner) in seen {
            if self.told.get(&id) != Some(&owner) {
                news.push((id, owner));
            }
            now.insert(id, owner);
        }
        self.told = now;
        (!news.is_empty()).then_some(ServerMsg::Owners(news))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_cores_count_the_same_ticks() {
        let start = AreaStart {
            tick_zero_unix_ms: 1_700_000_000_000,
            ..AreaStart::whole_maps()
        };
        assert_eq!(start.tick_at(1_600_000_000_000), 0);
        assert_eq!(start.tick_at(1_700_000_000_049), 0);
        assert_eq!(start.tick_at(1_700_000_000_050), 1);
        // A year later the numbers still fit.
        assert_eq!(
            start.tick_at(1_700_000_000_000 + 365 * 86_400_000),
            630_720_000
        );
    }

    #[test]
    fn owners_are_told_once_and_when_they_change() {
        let (a, b) = (EntityId(1 << 28 | 1), EntityId(9 << 28 | 1));
        let mut view = OwnerView::default();
        assert_eq!(
            view.update([(a, 0), (b, 8)]),
            Some(ServerMsg::Owners(vec![(a, 0), (b, 8)]))
        );
        assert_eq!(view.update([(a, 0), (b, 8)]), None);
        assert_eq!(
            view.update([(a, 1), (b, 8)]),
            Some(ServerMsg::Owners(vec![(a, 1)]))
        );
        // Out of view and back: the client has forgotten it.
        assert_eq!(view.update([(b, 8)]), None);
        assert_eq!(
            view.update([(a, 1), (b, 8)]),
            Some(ServerMsg::Owners(vec![(a, 1)]))
        );
    }
}
