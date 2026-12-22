//! One task per online character: carries out its requests in order and
//! sends it its social state whenever that may have changed.

use std::sync::Arc;
use std::time::Duration;

use edge_link::Hub;
use protocol::{SocialError, SocialEvent, SocialNotice, SocialRequest};
use tokio::sync::{mpsc, Notify};
use uuid::Uuid;

use crate::desk::Desk;
use crate::failure::Failure;
use crate::groups::{self, Kind, Touched, GUILD, PARTY};
use crate::invites::{Invite, Offer, What};
use crate::lists::{self, List, FRIENDS, IGNORES};
use crate::view::Stored;
use crate::{names, App};

/// Limit for one request, in case the database does not answer at all.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Pause before trying again to send a state that could not be read.
const STATE_RETRY: Duration = Duration::from_secs(1);

pub struct Worker {
    pub id: u64,
    pub character: Uuid,
    pub name: String,
    pub app: Arc<App>,
    pub hub: Hub<Desk>,
    pub stale: Arc<Notify>,
}

type Outcome = Result<(), Failure>;

/// A member as the player named it.
struct Target {
    id: Uuid,
    name: String,
}

impl Worker {
    pub async fn run(self, mut requests: mpsc::Receiver<SocialRequest>) {
        loop {
            tokio::select! {
                // The state after a request goes out before the next request.
                biased;
                () = self.stale.notified() => {
                    self.send_state().await;
                }
                request = requests.recv() => match request {
                    Some(request) => self.carry_out(request).await,
                    None => return,
                },
            }
        }
    }

    async fn send_state(&self) -> bool {
        let load = Stored::load(&self.app.pool, self.character);
        let stored = match tokio::time::timeout(REQUEST_TIMEOUT, load).await {
            Ok(Ok(stored)) => stored,
            result => {
                if let Ok(Err(e)) = result {
                    tracing::warn!(character = %self.character, "cannot read the social state: {e}");
                }
                let stale = self.stale.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(STATE_RETRY).await;
                    stale.notify_one();
                });
                return false;
            }
        };
        self.hub.with(|players, desk| {
            if desk.is_current(self.character, self.id) {
                let state = stored.with_presence(players);
                players.send(self.character, &SocialEvent::State(Box::new(state)));
            }
        });
        true
    }

    async fn carry_out(&self, request: SocialRequest) {
        let mut touched = Touched::default();
        let work = self.dispatch(request, &mut touched);
        let result = tokio::time::timeout(REQUEST_TIMEOUT, work).await;
        let error = match result {
            Ok(Ok(())) => return,
            Ok(Err(Failure::Refused(error))) => error,
            Ok(Err(Failure::Conflict)) | Err(_) => {
                tracing::warn!(character = %self.character, "a request was given up");
                self.publish(&touched);
                SocialError::Unavailable
            }
            Ok(Err(Failure::Database(e))) => {
                tracing::warn!(character = %self.character, "a request failed: {e}");
                // The transaction may have been committed all the same.
                self.publish(&touched);
                SocialError::Unavailable
            }
        };
        self.tell(&[self.character], &SocialEvent::RequestFailed { error });
    }

    async fn dispatch(&self, request: SocialRequest, touched: &mut Touched) -> Outcome {
        match request {
            SocialRequest::Chat { .. } => {
                // The gateway sends these to the chat service.
                tracing::debug!("chat request ignored");
                Ok(())
            }
            SocialRequest::Refresh => {
                if self.send_state().await {
                    Ok(())
                } else {
                    Err(SocialError::Unavailable.into())
                }
            }
            SocialRequest::FriendAdd { name } => self.list_add(&FRIENDS, &name).await,
            SocialRequest::FriendRemove { name } => self.list_remove(&FRIENDS, &name).await,
            SocialRequest::IgnoreAdd { name } => {
                // Chat must look again even if the outcome is unknown.
                touched.movers = vec![self.character];
                self.list_add(&IGNORES, &name).await?;
                self.app.directory.context_changed([self.character]);
                Ok(())
            }
            SocialRequest::IgnoreRemove { name } => {
                // Chat must look again even if the outcome is unknown.
                touched.movers = vec![self.character];
                self.list_remove(&IGNORES, &name).await?;
                self.app.directory.context_changed([self.character]);
                Ok(())
            }
            SocialRequest::PartyInvite { name } => self.party_invite(&name).await,
            SocialRequest::PartyAccept { from } => self.party_accept(&from, touched).await,
            SocialRequest::PartyDecline { from } => {
                let invite = self.app.invites.party(self.character, &from);
                self.decline(invite)
            }
            SocialRequest::PartyLeave => {
                // Nobody can join this player's party through it any more.
                self.app.invites.withdraw_party(self.character);
                self.leave(&PARTY, touched).await
            }
            SocialRequest::PartyKick { name } => self.kick(&PARTY, &name, touched).await,
            SocialRequest::GuildCreate { name } => self.guild_create(&name, touched).await,
            SocialRequest::GuildInvite { name } => self.guild_invite(&name).await,
            SocialRequest::GuildAccept { guild } => self.guild_accept(&guild, touched).await,
            SocialRequest::GuildDecline { guild } => {
                let invite = self.app.invites.guild(self.character, &guild);
                self.decline(invite)
            }
            SocialRequest::GuildLeave => self.leave(&GUILD, touched).await,
            SocialRequest::GuildKick { name } => self.kick(&GUILD, &name, touched).await,
        }
    }

    // ---------------------------------------------------------- helpers ----

    fn tell(&self, characters: &[Uuid], event: &SocialEvent) {
        self.hub
            .with(|players, _| players.send_all(characters.iter().copied(), event));
    }

    fn notify(&self, characters: &[Uuid], notice: SocialNotice) {
        self.tell(characters, &SocialEvent::Notice(notice));
    }

    /// Brings everyone up to date after a change of a group. Chat and the
    /// cores first: when a player sees the new state, chat already knows
    /// that it has to look again.
    fn publish(&self, touched: &Touched) {
        self.app
            .directory
            .context_changed(touched.movers.iter().copied());
        self.app.directory.parties_changed(touched.movers.clone());
        self.hub.with(|_, desk| {
            for character in touched.viewers.iter().chain(&touched.movers) {
                desk.refresh(*character);
            }
        });
    }

    async fn find(&self, name: &str) -> Result<Target, Failure> {
        if name.eq_ignore_ascii_case(&self.name) {
            return Err(SocialError::SelfTarget.into());
        }
        let found = names::find(&self.app.pool, name).await?;
        let (id, name) = found.ok_or(SocialError::NoSuchPlayer)?;
        if id == self.character {
            return Err(SocialError::SelfTarget.into());
        }
        Ok(Target { id, name })
    }

    // ------------------------------------------------------------ lists ----

    async fn list_add(&self, list: &List, name: &str) -> Outcome {
        let target = self.find(name).await?;
        list.add(&self.app.pool, self.character, target.id).await?;
        if std::ptr::eq(list, &IGNORES) {
            self.app.invites.drop_between(self.character, target.id);
        }
        self.hub.with(|_, desk| desk.refresh(self.character));
        Ok(())
    }

    async fn list_remove(&self, list: &List, name: &str) -> Outcome {
        let target = self.find(name).await?;
        list.remove(&self.app.pool, self.character, target.id)
            .await?;
        self.hub.with(|_, desk| desk.refresh(self.character));
        Ok(())
    }

    // ----------------------------------------------------------- groups ----

    async fn party_invite(&self, name: &str) -> Outcome {
        PARTY.may_invite(&self.app.pool, self.character).await?;
        self.invite(&PARTY, name, What::Party).await
    }

    async fn guild_invite(&self, name: &str) -> Outcome {
        let guild = GUILD.may_invite(&self.app.pool, self.character).await?;
        let id = guild.ok_or(SocialError::NotInGuild)?;
        let guild_name = groups::guild_name(&self.app.pool, id).await?;
        let guild_name = guild_name.ok_or(SocialError::NotInGuild)?;
        let what = What::Guild {
            id,
            name: guild_name,
        };
        self.invite(&GUILD, name, what).await
    }

    async fn invite(&self, kind: &Kind, name: &str, what: What) -> Outcome {
        let target = self.find(name).await?;
        let online = |character| self.hub.with(|players, _| players.get(character).is_some());
        if !online(target.id) {
            return Err(SocialError::Offline.into());
        }
        let mut db = self.app.pool.acquire().await?;
        if kind.group_of(&mut db, target.id).await?.is_some() {
            return Err(SocialError::AlreadyInGroup.into());
        }
        drop(db);
        // Being ignored looks to the inviter like not being answered.
        let ignored = lists::is_ignored(&self.app.pool, target.id, self.character).await?;
        let event = match &what {
            What::Party => SocialEvent::PartyInvited {
                from: self.name.clone(),
            },
            What::Guild { name, .. } => SocialEvent::GuildInvited {
                guild: name.clone(),
                from: self.name.clone(),
            },
        };
        let invite = Invite {
            what,
            from: self.character,
            from_name: self.name.clone(),
        };
        match self.app.invites.offer(target.id, invite, ignored) {
            Offer::Notify => self.tell(&[target.id], &event),
            Offer::Quiet => {}
            Offer::Full => return Err(SocialError::ListFull.into()),
        }
        Ok(())
    }

    fn decline(&self, invite: Option<Invite>) -> Outcome {
        let invite = invite.ok_or(SocialError::NoInvite)?;
        self.app.invites.close(self.character, &invite);
        let name = self.name.clone();
        let notice = match invite.what {
            What::Party => SocialNotice::PartyInviteDeclined { name },
            What::Guild { .. } => SocialNotice::GuildInviteDeclined { name },
        };
        self.notify(&[invite.from], notice);
        Ok(())
    }

    async fn party_accept(&self, from: &str, touched: &mut Touched) -> Outcome {
        let invites = &self.app.invites;
        let invite = invites.party(self.character, from);
        let invite = invite.ok_or(SocialError::NoInvite)?;
        let still_open = || invites.is_open(self.character, &invite);
        let members = groups::join_party(
            &self.app.pool,
            invite.from,
            self.character,
            still_open,
            touched,
        )
        .await?;
        invites.close(self.character, &invite);
        let name = self.name.clone();
        self.notify(&members, SocialNotice::PartyJoined { name });
        self.publish(touched);
        Ok(())
    }

    async fn guild_accept(&self, guild: &str, touched: &mut Touched) -> Outcome {
        loop {
            let invite = self.app.invites.guild(self.character, guild);
            let invite = invite.ok_or(SocialError::NoInvite)?;
            let What::Guild { id, .. } = &invite.what else {
                return Err(SocialError::NoInvite.into());
            };
            let pool = &self.app.pool;
            let joined = groups::join_guild(pool, *id, invite.from, self.character, touched).await;
            if let Err(Failure::Refused(SocialError::NoInvite)) = joined {
                // Void. The new leader may have sent another one.
                self.app.invites.close(self.character, &invite);
                continue;
            }
            let members = joined?;
            self.app.invites.close(self.character, &invite);
            let name = self.name.clone();
            self.notify(&members, SocialNotice::GuildJoined { name });
            self.publish(touched);
            return Ok(());
        }
    }

    async fn guild_create(&self, name: &str, touched: &mut Touched) -> Outcome {
        if !protocol::is_valid_guild_name(name) {
            return Err(SocialError::InvalidName.into());
        }
        groups::create_guild(&self.app.pool, self.character, name, touched).await?;
        let name = self.name.clone();
        self.notify(&[self.character], SocialNotice::GuildJoined { name });
        self.publish(touched);
        Ok(())
    }

    async fn leave(&self, kind: &Kind, touched: &mut Touched) -> Outcome {
        let remains = kind.leave(&self.app.pool, self.character, touched).await?;
        let name = self.name.clone();
        let notice = if std::ptr::eq(kind, &PARTY) {
            SocialNotice::PartyLeft { name }
        } else {
            SocialNotice::GuildLeft { name }
        };
        self.gone(kind, notice, &remains, touched);
        Ok(())
    }

    async fn kick(&self, kind: &Kind, name: &str, touched: &mut Touched) -> Outcome {
        let target = self.find(name).await?;
        let pool = &self.app.pool;
        let remains = kind.kick(pool, self.character, target.id, touched).await?;
        let name = target.name;
        let notice = if std::ptr::eq(kind, &PARTY) {
            SocialNotice::PartyKicked { name }
        } else {
            SocialNotice::GuildKicked { name }
        };
        self.gone(kind, notice, &remains, touched);
        Ok(())
    }

    /// Someone has left a group: everyone who was in it is told.
    fn gone(
        &self,
        kind: &Kind,
        notice: SocialNotice,
        remains: &groups::Remains,
        touched: &Touched,
    ) {
        self.notify(&touched.viewers, notice);
        if remains.dissolved && std::ptr::eq(kind, &PARTY) {
            self.notify(&remains.members, SocialNotice::PartyDisbanded);
        }
        self.publish(touched);
    }
}
