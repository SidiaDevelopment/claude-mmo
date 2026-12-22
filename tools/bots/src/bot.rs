//! One headless player: account, session, and its view of the world. Every
//! step has a time limit and fails with a message that says who was waiting
//! for what.

use std::collections::VecDeque;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use gamedata::GameData;
use netclient::{Event, LoginClient, Session, TrustedCa, DEFAULT_TIMEOUT};
use protocol::{
    CharacterSummary, ClientMsg, LeaveReason, MoveInput, ServerMsg, Vec3, MAX_INPUTS_PER_DATAGRAM,
    TICK_HZ,
};
use tokio::time::{timeout_at, Instant};
use uuid::Uuid;

use crate::view::{Me, WorldView};

/// Limit for one answer from the backend.
pub const STEP_LIMIT: Duration = Duration::from_secs(10);

/// Which backend to use, and the game data it runs with.
pub struct Backend {
    pub login_url: String,
    pub ca: TrustedCa,
    /// Overrides the gateway address that login returns.
    pub gateway: Option<String>,
    pub data: GameData,
}

pub struct Bot {
    /// Account name; also used for the character.
    pub name: String,
    pub view: WorldView,
    session: Session,
    /// The newest inputs, repeated in every datagram.
    inputs: VecDeque<MoveInput>,
    next_seq: u32,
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
    /// Registers a fresh account with a random name, logs in and connects.
    pub async fn join(backend: &Backend) -> Result<Self> {
        // A valid name (3..=16 letters or digits, letter first).
        let name = format!("b{:.13}", Uuid::new_v4().simple().to_string());
        let password = Uuid::new_v4().to_string();
        let login = LoginClient::new(&backend.ca, &backend.login_url)?;
        login
            .register(&name, &password)
            .await
            .with_context(|| format!("{name}: register"))?;
        let ticket = login
            .login(&name, &password)
            .await
            .with_context(|| format!("{name}: log in"))?;
        let gateway = backend.gateway.as_ref().unwrap_or(&ticket.gateway_addr);
        let session = netclient::connect(&backend.ca, gateway, &ticket.ticket, DEFAULT_TIMEOUT)
            .await
            .with_context(|| format!("{name}: connect to the gateway at {gateway}"))?;
        Ok(Self {
            name,
            view: WorldView::default(),
            session,
            inputs: VecDeque::new(),
            next_seq: 0,
        })
    }

    pub fn send(&self, msg: &ClientMsg) -> Result<()> {
        self.session
            .send(msg)
            .with_context(|| format!("{}: send a message", self.name))
    }

    pub async fn create_character(&mut self) -> Result<CharacterSummary> {
        self.send(&ClientMsg::CreateCharacter {
            name: self.name.clone(),
        })?;
        self.answer("the new character", |msg| match msg {
            ServerMsg::CharacterCreated { character } => Some(character.clone()),
            _ => None,
        })
        .await
    }

    pub async fn enter_world(&mut self, character: &CharacterSummary) -> Result<()> {
        self.send(&ClientMsg::EnterWorld {
            character_id: character.id,
        })?;
        let next_seq = self
            .answer("entering the world", |msg| match msg {
                ServerMsg::EnteredWorld(entered) => Some(entered.next_input_seq),
                _ => None,
            })
            .await?;
        self.next_seq = next_seq;
        self.inputs.clear();
        Ok(())
    }

    pub async fn leave_world(&mut self) -> Result<()> {
        self.send(&ClientMsg::LeaveWorld)?;
        // Leaving for another reason fails in `next`.
        self.answer("leaving the world", |msg| {
            matches!(msg, ServerMsg::LeftWorld { .. }).then_some(())
        })
        .await
    }

    pub async fn disconnect(self) {
        self.session.close().await;
    }

    /// Walks `steps` ticks along `dir` (length 1) at the normal input rate and
    /// waits until the server has applied every step.
    pub async fn walk(&mut self, dir: [f32; 2], steps: u32) -> Result<Walk> {
        let before = self.me()?.clone();
        let period = Duration::from_secs(1) / TICK_HZ;
        let deadline = Instant::now() + period * steps + STEP_LIMIT;
        let mut ticks = tokio::time::interval(period);
        let last_step = self.next_seq.wrapping_add(steps.saturating_sub(1));
        let mut remaining = steps;
        loop {
            let me = self.me()?;
            if remaining == 0 && me.acked_seq.wrapping_sub(last_step) <= u32::MAX / 2 {
                let position_changes = me.position_changes - before.position_changes;
                return Ok(Walk {
                    from: before.position,
                    to: me.position,
                    position_changes,
                });
            }
            if Instant::now() > deadline {
                bail!(
                    "{}: the server acknowledged movement input {} but not {last_step} in time",
                    self.name,
                    me.acked_seq
                );
            }
            tokio::select! {
                _ = ticks.tick() => {
                    // Afterwards stand still, but keep sending: that repeats
                    // the last steps in case their datagrams were lost.
                    let dir = if remaining > 0 { dir } else { [0.0, 0.0] };
                    remaining = remaining.saturating_sub(1);
                    self.step(dir)?;
                }
                event = self.session.next_event() => {
                    self.digest(event)?;
                }
            }
        }
    }

    /// Sends one tick of movement.
    fn step(&mut self, dir: [f32; 2]) -> Result<()> {
        if self.inputs.len() == MAX_INPUTS_PER_DATAGRAM {
            self.inputs.pop_front();
        }
        self.inputs.push_back(MoveInput {
            seq: self.next_seq,
            dir,
            yaw: dir[0].atan2(dir[1]),
        });
        self.next_seq = self.next_seq.wrapping_add(1);
        self.session
            .send_moves(self.inputs.make_contiguous())
            .with_context(|| format!("{}: send movement", self.name))
    }

    /// Processes events for a while without waiting for anything specific.
    pub async fn idle(&mut self, duration: Duration) -> Result<()> {
        let until = Instant::now() + duration;
        while let Ok(event) = timeout_at(until, self.session.next_event()).await {
            self.digest(event)?;
        }
        Ok(())
    }

    /// Smoothed round-trip time to the gateway.
    pub fn rtt(&self) -> Duration {
        self.session.rtt()
    }

    pub fn me(&self) -> Result<&Me> {
        self.view
            .me
            .as_ref()
            .ok_or_else(|| anyhow!("{}: is not in the world", self.name))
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
    async fn answer<T>(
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

    /// Updates the view. Anything that ends the bot's stay unasked, and any
    /// refused request, is an error.
    fn digest(&mut self, event: Option<Event>) -> Result<Event> {
        let event = event.ok_or_else(|| anyhow!("{}: the session is over", self.name))?;
        self.view.apply(&event);
        match &event {
            Event::Closed(reason) => bail!("{}: {reason}", self.name),
            Event::Msg(ServerMsg::WorldRequestFailed { error }) => {
                bail!("{}: the server refused the request: {error:?}", self.name)
            }
            Event::Msg(ServerMsg::LeftWorld { reason }) if *reason != LeaveReason::Requested => {
                bail!("{}: removed from the world: {reason:?}", self.name)
            }
            _ => Ok(event),
        }
    }
}
