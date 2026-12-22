//! Open invitations, in memory.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use uuid::Uuid;

/// Open invitations one player can have, so that nobody can be buried in them.
const MAX_OPEN: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    Party,
    Guild { id: Uuid, name: String },
}

#[derive(Debug, Clone)]
pub struct Invite {
    pub what: What,
    pub from: Uuid,
    pub from_name: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Offer {
    /// Tell the invited player.
    Notify,
    /// The inviter must not learn why: the same invitation has just been
    /// sent, or the invited player ignores the inviter.
    Quiet,
    /// The invited player has too many open invitations.
    Full,
}

struct Open {
    invite: Invite,
    since: Instant,
}

type Table = HashMap<Uuid, Vec<Open>>;

pub struct Invites {
    lifetime: Duration,
    repeat: Duration,
    /// By invited character.
    open: Mutex<Table>,
}

impl Invites {
    pub fn new(lifetime: Duration, repeat: Duration) -> Self {
        Self {
            lifetime,
            repeat,
            open: Mutex::default(),
        }
    }

    /// The table without the invitations that have expired.
    fn open(&self) -> MutexGuard<'_, Table> {
        let mut table = self.open.lock().unwrap_or_else(|e| e.into_inner());
        table.retain(|_, list| {
            list.retain(|open| open.since.elapsed() < self.lifetime);
            !list.is_empty()
        });
        table
    }

    pub fn offer(&self, to: Uuid, invite: Invite, ignored: bool) -> Offer {
        let mut table = self.open();
        let list = table.get(&to).map_or(&[][..], |list| list);
        // One party and one guild invitation per inviter.
        let same_kind = |open: &Open| {
            open.invite.from == invite.from
                && matches!(open.invite.what, What::Party) == matches!(invite.what, What::Party)
        };
        let earlier = list.iter().find(|open| same_kind(open));
        if earlier.is_some_and(|e| e.invite.what == invite.what && e.since.elapsed() < self.repeat)
        {
            return Offer::Quiet;
        }
        if earlier.is_none() && list.len() >= MAX_OPEN {
            return Offer::Full;
        }
        if ignored {
            return Offer::Quiet;
        }
        let list = table.entry(to).or_default();
        list.retain(|open| !same_kind(open));
        list.push(Open {
            invite,
            since: Instant::now(),
        });
        Offer::Notify
    }

    fn find(&self, to: Uuid, wanted: impl Fn(&Invite) -> bool) -> Option<Invite> {
        let table = self.open();
        let found = table.get(&to)?.iter().find(|open| wanted(&open.invite))?;
        Some(found.invite.clone())
    }

    /// The party invitation from the player called `from` (untrusted).
    pub fn party(&self, to: Uuid, from: &str) -> Option<Invite> {
        self.find(to, |i| {
            i.what == What::Party && i.from_name.eq_ignore_ascii_case(from)
        })
    }

    /// The invitation to the guild called `guild` (untrusted).
    pub fn guild(&self, to: Uuid, guild: &str) -> Option<Invite> {
        self.find(to, |i| match &i.what {
            What::Guild { name, .. } => name.eq_ignore_ascii_case(guild),
            What::Party => false,
        })
    }

    pub fn is_open(&self, to: Uuid, invite: &Invite) -> bool {
        self.find(to, |i| i.from == invite.from && i.what == invite.what)
            .is_some()
    }

    /// Ends an invitation because it was answered.
    pub fn close(&self, to: Uuid, invite: &Invite) {
        self.retain(|target, i| !(target == to && i.from == invite.from && i.what == invite.what));
    }

    /// Withdraws all party invitations by `from`.
    pub fn withdraw_party(&self, from: Uuid) {
        self.retain(|_, i| !(i.from == from && i.what == What::Party));
    }

    /// `to` does not want to hear from `from` any more.
    pub fn drop_between(&self, to: Uuid, from: Uuid) {
        self.retain(|target, i| !(target == to && i.from == from));
    }

    /// `to` went offline: its client no longer shows them.
    pub fn drop_to(&self, to: Uuid) {
        self.open().remove(&to);
    }

    fn retain(&self, keep: impl Fn(Uuid, &Invite) -> bool) {
        for (to, list) in self.open().iter_mut() {
            list.retain(|open| keep(*to, &open.invite));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn party(from: Uuid) -> Invite {
        Invite {
            what: What::Party,
            from,
            from_name: format!("P{from}"),
        }
    }

    fn guild(from: Uuid, name: &str) -> Invite {
        Invite {
            what: What::Guild {
                id: Uuid::new_v4(),
                name: name.into(),
            },
            ..party(from)
        }
    }

    #[test]
    fn repeating_is_quiet_and_places_are_limited() {
        let invites = Invites::new(Duration::from_secs(60), Duration::from_secs(10));
        let (to, from) = (Uuid::new_v4(), Uuid::new_v4());
        assert_eq!(invites.offer(to, party(from), false), Offer::Notify);
        assert_eq!(invites.offer(to, party(from), false), Offer::Quiet);
        // Renaming the guild over and over takes one place, not many.
        for i in 0..20 {
            let offer = invites.offer(to, guild(from, &format!("G{i}")), false);
            assert_eq!(offer, Offer::Notify);
        }
        assert!(invites.guild(to, "g19").is_some() && invites.guild(to, "g18").is_none());
        for _ in 2..MAX_OPEN {
            assert_eq!(
                invites.offer(to, party(Uuid::new_v4()), false),
                Offer::Notify
            );
        }
        let other = Uuid::new_v4();
        assert_eq!(invites.offer(to, party(other), false), Offer::Full);
        assert_eq!(invites.offer(to, party(other), true), Offer::Full);
        invites.drop_between(to, from);
        assert_eq!(invites.offer(to, party(other), true), Offer::Quiet);
        assert!(!invites.is_open(to, &party(other)));
        invites.drop_to(to);
        assert!(invites.open().is_empty());
    }

    #[test]
    fn they_expire_and_can_be_repeated() {
        let invites = Invites::new(Duration::from_millis(80), Duration::from_millis(20));
        let (to, from) = (Uuid::new_v4(), Uuid::new_v4());
        invites.offer(to, party(from), false);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(invites.offer(to, party(from), false), Offer::Notify);
        assert!(invites.is_open(to, &party(from)));
        std::thread::sleep(Duration::from_millis(90));
        assert!(!invites.is_open(to, &party(from)));
    }
}
