//! One headless player: account, session, and its view of the world. Every
//! step has a time limit and fails with a message that says who was waiting
//! for what.
//!
//! A bot in the world lives in *frames* of one simulation tick: [`Bot::frame`]
//! sends one movement input and processes everything that arrives until the
//! next one is due.

use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use collision::CollisionWorld;
use netclient::{
    CloseReason, ConnectError, Event, LoginClient, LoginError, Session, DEFAULT_TIMEOUT,
};
use protocol::{
    CharacterSummary, ClientMsg, EntityKind, GameEvent, GameRequest, HelloReject, ItemRequest,
    LeaveReason, ServerMsg, Vec3, WorldError, TICK_HZ,
};
use tokio::time::{timeout_at, Instant};
use uuid::Uuid;

use crate::backend::Backend;
use crate::belongings::Belongings;
use crate::nav::{Motion, Steering};
use crate::view::{Me, WorldView};

/// Limit for one answer from the backend.
pub const STEP_LIMIT: Duration = Duration::from_secs(10);
pub const FRAME: Duration = Duration::from_millis(1000 / TICK_HZ as u64);
/// After a pause longer than this, missed frames are skipped, not made up.
const MAX_LAG: Duration = Duration::from_millis(400);

/// Things a server may legitimately do that end what a bot was doing.
/// Find them in an error with `downcast_ref`.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Interruption {
    #[error("{0}")]
    Closed(CloseReason),
    #[error("removed from the world: {0:?}")]
    LeftWorld(LeaveReason),
    #[error("the server refused the request: {0:?}")]
    Refused(WorldError),
}

#[derive(Debug, Clone)]
pub struct Account {
    pub name: String,
    password: String,
}

impl Account {
    /// Registers a fresh account with a random name.
    pub async fn register(backend: &Backend) -> Result<Self> {
        let account = Self {
            name: random_name(),
            password: Uuid::new_v4().to_string(),
        };
        let login = LoginClient::new(&backend.ca, &backend.login_url)?;
        let registered = login.register(&account.name, &account.password).await;
        registered.with_context(|| format!("{}: register", account.name))?;
        Ok(account)
    }

    pub async fn ticket(&self, backend: &Backend) -> Result<netclient::Ticket, LoginError> {
        LoginClient::new(&backend.ca, &backend.login_url)?
            .login(&self.name, &self.password)
            .await
    }

    /// Logs in and connects. The outer error is a failed login.
    pub async fn connect(&self, backend: &Backend) -> Result<Session> {
        let ticket = self
            .ticket(backend)
            .await
            .with_context(|| format!("{}: log in", self.name))?;
        self.connect_with(backend, &ticket).await
    }

    pub async fn connect_with(
        &self,
        backend: &Backend,
        ticket: &netclient::Ticket,
    ) -> Result<Session> {
        let gateway = backend.gateway.as_ref().unwrap_or(&ticket.gateway_addr);
        netclient::connect(&backend.ca, gateway, &ticket.ticket, DEFAULT_TIMEOUT)
            .await
            .with_context(|| format!("{}: connect to the gateway at {gateway}", self.name))
    }
}

/// A valid name (3..=16 letters or digits, letter first).
pub fn random_name() -> String {
    format!("b{:.13}", Uuid::new_v4().simple().to_string())
}

pub struct Bot {
    /// Account name; also used for the character.
    pub name: String,
    pub account: Account,
    pub view: WorldView,
    pub belongings: Belongings,
    pub character: Option<CharacterSummary>,
    /// Predicted movement; `None` outside the world.
    pub motion: Option<Motion>,
    /// Prediction errors of earlier stays in the world.
    past_errors: Vec<f32>,
    pub steering: Steering,
    pub session: Session,
    backend: &'static Backend,
    /// Events since the last frame, for whoever makes the decisions.
    news: Vec<GameEvent>,
    next_frame: Instant,
    next_req: u32,
}

/// Outcome of [`Bot::walk`], as confirmed by the server.
#[derive(Debug, Clone, Copy)]
pub struct Walk {
    pub from: Vec3,
    pub to: Vec3,
    /// How many acknowledgements moved the character.
    pub position_changes: u32,
}

impl Bot {
    /// Registers a fresh account, logs in and connects.
    pub async fn join(backend: &'static Backend) -> Result<Self> {
        let account = Account::register(backend).await?;
        Self::login(backend, account).await
    }

    /// Logs in to an existing account and connects.
    pub async fn login(backend: &'static Backend, account: Account) -> Result<Self> {
        let session = account.connect(backend).await?;
        Ok(Self::with_session(backend, account, session))
    }

    pub fn with_session(backend: &'static Backend, account: Account, session: Session) -> Self {
        Self {
            name: account.name.clone(),
            account,
            view: WorldView::default(),
            belongings: Belongings::default(),
            character: None,
            motion: None,
            past_errors: Vec::new(),
            steering: Steering::default(),
            session,
            backend,
            news: Vec::new(),
            next_frame: Instant::now(),
            next_req: 1,
        }
    }

    /// Joins, creates a character and enters the world with it.
    pub async fn newcomer(backend: &'static Backend) -> Result<Self> {
        let mut bot = Self::join(backend).await?;
        bot.create_character().await?;
        bot.enter_world().await?;
        Ok(bot)
    }

    pub fn send(&self, msg: &ClientMsg) -> Result<()> {
        self.session
            .send(msg)
            .with_context(|| format!("{}: send a message", self.name))
    }

    /// Sends a request to the game, remembering it until it is answered.
    pub fn request(&mut self, request: GameRequest) -> Result<()> {
        let template = match &request {
            GameRequest::PickUp { drop } => {
                self.view.entities.get(drop).and_then(|e| match &e.kind {
                    EntityKind::Loot { item, .. } => Some(item.as_str()),
                    _ => None,
                })
            }
            _ => None,
        };
        self.belongings.asked(&request, template);
        self.send(&ClientMsg::Game(request))
    }

    pub fn item_request(&mut self, op: ItemRequest) -> Result<u32> {
        let req = self.next_req;
        self.next_req = self.next_req.wrapping_add(1);
        self.request(GameRequest::Item { req, op })?;
        Ok(req)
    }

    // ---------------------------------------------- character selection

    pub async fn create_character(&mut self) -> Result<CharacterSummary> {
        let created = self.create_named(&self.name.clone()).await?;
        self.character = Some(created.clone());
        Ok(created)
    }

    pub async fn create_named(&mut self, name: &str) -> Result<CharacterSummary> {
        self.send(&ClientMsg::CreateCharacter {
            name: name.to_owned(),
        })?;
        self.answer("the new character", |msg| match msg {
            ServerMsg::CharacterCreated { character } => Some(character.clone()),
            _ => None,
        })
        .await
    }

    pub async fn list_characters(&mut self) -> Result<Vec<CharacterSummary>> {
        self.send(&ClientMsg::ListCharacters)?;
        self.answer("the character list", |msg| match msg {
            ServerMsg::Characters { list } => Some(list.clone()),
            _ => None,
        })
        .await
    }

    pub fn character_id(&self) -> Result<Uuid> {
        self.character
            .as_ref()
            .map(|c| c.id)
            .ok_or_else(|| anyhow!("{}: has no character", self.name))
    }

    pub async fn enter_world(&mut self) -> Result<()> {
        self.enter_as(self.character_id()?).await
    }

    pub async fn enter_as(&mut self, character_id: Uuid) -> Result<()> {
        self.send(&ClientMsg::EnterWorld { character_id })?;
        self.answer("entering the world", |msg| {
            matches!(msg, ServerMsg::EnteredWorld(_)).then_some(())
        })
        .await
    }

    pub async fn leave_world(&mut self) -> Result<()> {
        self.send(&ClientMsg::LeaveWorld)?;
        // Leaving for another reason fails in `next`.
        self.answer("leaving the world", |msg| {
            matches!(msg, ServerMsg::LeftWorld { .. }).then_some(())
        })
        .await
    }

    /// Sends a ping and waits for its answer, which proves that the server
    /// has handled everything sent before.
    pub async fn ping(&mut self) -> Result<()> {
        let sent: u32 = rand::random();
        self.send(&ClientMsg::Ping { nonce: sent })?;
        self.answer("the answer to a ping", |msg| {
            matches!(msg, ServerMsg::Pong { nonce } if *nonce == sent).then_some(())
        })
        .await
    }

    pub async fn disconnect(self) {
        self.session.close().await;
    }

    /// Gets back into the world after an interruption, however far out the
    /// bot was thrown. Refusals because something is down are retried until
    /// `limit`; everything else is an error.
    pub async fn recover(&mut self, limit: Duration) -> Result<()> {
        let deadline = Instant::now() + limit;
        loop {
            let error = match self.try_recover().await {
                Ok(()) => return Ok(()),
                Err(error) => error,
            };
            if !is_temporary(&error) {
                return Err(error.context("getting back into the world"));
            }
            if Instant::now() > deadline {
                return Err(
                    error.context(format!("not back in the world after {} s", limit.as_secs()))
                );
            }
            // Logging in is rate limited per account.
            let pause = if matches!(error.downcast_ref(), Some(LoginError::RateLimited)) {
                3000
            } else {
                300
            };
            tokio::time::sleep(Duration::from_millis(pause)).await;
        }
    }

    async fn try_recover(&mut self) -> Result<()> {
        if self.view.me.is_some() {
            return Ok(());
        }
        if self.session.close_reason().is_some() {
            self.session = self.account.connect(self.backend).await?;
        }
        self.enter_world().await
    }

    // ----------------------------------------------------- in the world

    pub fn me(&self) -> Result<&Me> {
        self.view
            .me
            .as_ref()
            .ok_or_else(|| anyhow!("{}: is not in the world", self.name))
    }

    /// Where the bot believes it is.
    pub fn position(&self) -> Result<Vec3> {
        self.motion
            .as_ref()
            .map(|m| m.position)
            .ok_or_else(|| anyhow!("{}: is not in the world", self.name))
    }

    pub fn solids(&self) -> Result<&'static CollisionWorld> {
        let map = &self.me()?.map;
        self.backend
            .solids
            .get(map)
            .with_context(|| format!("map {map:?} is not in the data"))
    }

    pub fn backend(&self) -> &'static Backend {
        self.backend
    }

    /// Lives one tick: sends one movement input, then processes events until
    /// the next is due. Returns the game events that arrived.
    pub async fn frame(&mut self, dir: [f32; 2]) -> Result<Vec<GameEvent>> {
        let solids = self.solids()?;
        let dir = if self.me()?.dead { [0.0, 0.0] } else { dir };
        if let Some(motion) = &mut self.motion {
            let inputs = motion.step(solids, dir, dir[0].atan2(dir[1]));
            self.session
                .send_moves(inputs)
                .with_context(|| format!("{}: send movement", self.name))?;
        }
        let now = Instant::now();
        self.next_frame += FRAME;
        if now.saturating_duration_since(self.next_frame) > MAX_LAG {
            self.next_frame = now;
        }
        let until = self.next_frame;
        while let Ok(event) = timeout_at(until, self.session.next_event()).await {
            self.digest(event)?;
        }
        Ok(std::mem::take(&mut self.news))
    }

    /// One frame of walking towards `goal`.
    pub async fn frame_toward(&mut self, goal: Vec3, near: f32) -> Result<Vec<GameEvent>> {
        let solids = self.solids()?;
        let dir = match &self.motion {
            Some(motion) => self.steering.toward(solids, motion, goal, near),
            None => [0.0, 0.0],
        };
        self.frame(dir).await
    }

    /// Stands still until the server has applied everything sent.
    pub async fn settle(&mut self) -> Result<()> {
        let last = self
            .motion
            .as_ref()
            .map(Motion::last_seq)
            .unwrap_or_default();
        let deadline = Instant::now() + STEP_LIMIT;
        loop {
            let acked = self.me()?.acked_seq;
            if acked.wrapping_sub(last) <= u32::MAX / 2 {
                return Ok(());
            }
            if Instant::now() > deadline {
                bail!(
                    "{}: the server acknowledged movement input {acked} but not {last} in time",
                    self.name
                );
            }
            // Keeps sending: that repeats steps whose datagrams were lost.
            self.frame([0.0, 0.0]).await?;
        }
    }

    /// Walks `steps` ticks along `dir` (length 1) and waits until the server
    /// has applied every step.
    pub async fn walk(&mut self, dir: [f32; 2], steps: u32) -> Result<Walk> {
        let before = self.me()?.clone();
        for _ in 0..steps {
            self.frame(dir).await?;
        }
        self.settle().await?;
        let me = self.me()?;
        let position_changes = me.position_changes - before.position_changes;
        Ok(Walk {
            from: before.position,
            to: me.position,
            position_changes,
        })
    }

    /// Stands still for a while.
    pub async fn idle(&mut self, duration: Duration) -> Result<()> {
        let until = Instant::now() + duration;
        while Instant::now() < until {
            if self.view.me.is_some() {
                self.frame([0.0, 0.0]).await?;
            } else if let Ok(event) = timeout_at(until, self.session.next_event()).await {
                self.digest(event)?;
            }
        }
        Ok(())
    }

    /// Smoothed round-trip time to the gateway.
    pub fn rtt(&self) -> Duration {
        self.session.rtt()
    }

    /// Distances between predicted and acknowledged positions, all stays.
    pub fn prediction_errors(&self) -> Vec<f32> {
        let current = self.motion.iter().flat_map(|m| &m.errors);
        self.past_errors.iter().chain(current).copied().collect()
    }

    /// Takes over what an earlier session of the same character measured.
    pub fn keep_errors(&mut self, errors: Vec<f32>) {
        self.past_errors.extend(errors);
    }

    /// Processes events until `check` finds what it wants in the view (which
    /// may already be the case).
    pub async fn wait_until<T>(
        &mut self,
        what: &str,
        mut check: impl FnMut(&WorldView) -> Option<T>,
    ) -> Result<T> {
        let deadline = Instant::now() + STEP_LIMIT;
        loop {
            if let Some(found) = check(&self.view) {
                return Ok(found);
            }
            self.next(what, deadline).await?;
        }
    }

    /// Processes events until `pick` accepts a message.
    pub async fn answer<T>(
        &mut self,
        what: &str,
        mut pick: impl FnMut(&ServerMsg) -> Option<T>,
    ) -> Result<T> {
        let deadline = Instant::now() + STEP_LIMIT;
        loop {
            if let Event::Msg(msg) = self.next(what, deadline).await? {
                if let Some(found) = pick(&msg) {
                    return Ok(found);
                }
            }
        }
    }

    /// Waits for the session to end and returns why.
    pub async fn wait_closed(&mut self, limit: Duration) -> Result<CloseReason> {
        let deadline = Instant::now() + limit;
        loop {
            match timeout_at(deadline, self.session.next_event()).await {
                Ok(Some(Event::Closed(reason))) => {
                    self.forget_world();
                    return Ok(reason);
                }
                // Already reported earlier.
                Ok(None) => {
                    return self
                        .session
                        .close_reason()
                        .context("closed without a reason")
                }
                Ok(Some(_)) => {}
                Err(_) => bail!(
                    "{}: the session was not closed within {} s",
                    self.name,
                    limit.as_secs()
                ),
            }
        }
    }

    async fn next(&mut self, what: &str, deadline: Instant) -> Result<Event> {
        let event = timeout_at(deadline, self.session.next_event())
            .await
            .map_err(|_| {
                anyhow!(
                    "{}: waited {} s in vain for {what}",
                    self.name,
                    STEP_LIMIT.as_secs()
                )
            })?;
        self.digest(event)
            .with_context(|| format!("while waiting for {what}"))
    }

    fn forget_world(&mut self) {
        self.view.leave();
        if let Some(motion) = self.motion.take() {
            self.past_errors.extend(motion.errors);
        }
    }

    /// Updates everything the bot knows. Whatever ends its stay unasked, and
    /// a refused request, is an `Interruption`.
    fn digest(&mut self, event: Option<Event>) -> Result<Event> {
        let stop = |name: &str, why| Err(anyhow::Error::new(why).context(name.to_owned()));
        let Some(event) = event else {
            let reason = self
                .session
                .close_reason()
                .unwrap_or(CloseReason::StreamEnded);
            return stop(&self.name, Interruption::Closed(reason));
        };
        let msg = match &event {
            Event::Closed(reason) => {
                self.forget_world();
                return stop(&self.name, Interruption::Closed(reason.clone()));
            }
            Event::Move(update) => {
                let ack = self.view.apply_move(update);
                let me = self.view.me.as_ref().filter(|me| !me.dead);
                let solids = me.and_then(|me| self.backend.solids.get(&me.map));
                if let (Some(ack), Some(solids), Some(motion)) = (ack, solids, &mut self.motion) {
                    motion.acknowledge(solids, ack);
                }
                return Ok(event);
            }
            Event::Msg(msg) => msg,
        };
        self.view.apply_msg(msg);
        match msg {
            ServerMsg::EnteredWorld(entered) => {
                self.belongings.enter(&entered.items);
                self.news.clear();
                let player = &self.backend.data.game.player;
                self.motion = Some(Motion::new(
                    entered.position,
                    entered.next_input_seq,
                    player,
                ));
                self.next_frame = Instant::now();
            }
            ServerMsg::LeftWorld { reason } => {
                self.forget_world();
                if *reason != LeaveReason::Requested {
                    return stop(&self.name, Interruption::LeftWorld(reason.clone()));
                }
            }
            ServerMsg::WorldRequestFailed { error } => {
                return stop(&self.name, Interruption::Refused(error.clone()));
            }
            ServerMsg::Game(game) => {
                self.view.counters.items_looted += self.belongings.apply(game);
                if let GameEvent::Respawned { id, position, .. } = game {
                    if let Some(motion) = self
                        .motion
                        .as_mut()
                        .filter(|_| self.view.me.as_ref().is_some_and(|me| me.id == *id))
                    {
                        motion.teleport(*position);
                    }
                }
                self.news.push(game.clone());
            }
            _ => {}
        }
        Ok(event)
    }

    /// How much loot of its own the bot sees.
    pub fn loot_in_view(&self) -> usize {
        let own = |e: &&crate::view::Entity| matches!(e.kind, EntityKind::Loot { yours: true, .. });
        self.view.entities.values().filter(own).count()
    }
}

/// Whether an error is what a client legitimately sees while some service is
/// down, so that trying again makes sense.
pub fn is_temporary(error: &anyhow::Error) -> bool {
    if let Some(interruption) = error.downcast_ref::<Interruption>() {
        return match interruption {
            Interruption::Refused(e) => {
                matches!(e, WorldError::Unavailable | WorldError::AlreadyInWorld)
            }
            Interruption::LeftWorld(_) => true,
            Interruption::Closed(CloseReason::BadServerData(_)) => false,
            Interruption::Closed(CloseReason::Kicked { reason, .. }) => {
                *reason == protocol::KickReason::ServerShutdown
            }
            Interruption::Closed(_) => true,
        };
    }
    if let Some(e) = error.downcast_ref::<LoginError>() {
        // 5xx: the login service runs but cannot reach its database.
        return match e {
            LoginError::Unreachable(_) | LoginError::Timeout | LoginError::RateLimited => true,
            LoginError::UnexpectedAnswer { status, .. } => *status >= 500,
            _ => false,
        };
    }
    matches!(
        error.downcast_ref::<ConnectError>(),
        Some(
            ConnectError::Unreachable(_)
                | ConnectError::Timeout(_)
                | ConnectError::Closed(_)
                | ConnectError::Rejected(HelloReject::Unavailable)
        )
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_outages_are_retried() {
        let error = |e: Interruption| {
            anyhow::Error::new(e)
                .context("bot")
                .context("while waiting")
        };
        assert!(is_temporary(&error(Interruption::Refused(
            WorldError::Unavailable
        ))));
        assert!(is_temporary(&error(Interruption::LeftWorld(
            LeaveReason::CoreUnavailable
        ))));
        assert!(is_temporary(&error(Interruption::Closed(
            CloseReason::TimedOut
        ))));
        assert!(!is_temporary(&error(Interruption::Refused(
            WorldError::NoSuchCharacter
        ))));
        assert!(!is_temporary(&error(Interruption::Closed(
            CloseReason::BadServerData("x".into())
        ))));
        assert!(is_temporary(
            &anyhow::Error::new(LoginError::Timeout).context("bot: log in")
        ));
        assert!(!is_temporary(&anyhow::Error::new(
            LoginError::InvalidCredentials
        )));
        assert!(!is_temporary(&anyhow!("anything else")));
    }

    #[test]
    fn names_are_valid() {
        assert!((0..50).all(|_| protocol::is_valid_name(&random_name())));
    }
}
