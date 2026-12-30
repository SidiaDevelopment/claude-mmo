//! From user name and password to an open game session, polled once per frame.
//! Never blocks.

use std::sync::Arc;
use std::time::Duration;

use gamedata::GameData;
use netclient::{
    ConnectError, Event, LoginError, NetClient, Pending, SendError, Session, Ticket, TrustedCa,
};
use protocol::{ClientMsg, MoveInput, SocialRequest};

use crate::performance::{Traffic, Volume};
use crate::showcase::FakeServer;
use crate::text;

#[derive(Debug, Clone)]
pub struct Servers {
    pub login_url: String,
    /// Used instead of the address that login returns.
    pub gateway: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    LogIn,
    /// Creates the account, then logs in.
    Register,
    /// For scripts: creates the account if logging in fails.
    LogInOrRegister,
}

struct Credentials {
    username: String,
    password: String,
    mode: Mode,
    /// Asks for a key to stay logged in with.
    stay: bool,
}

enum Stage {
    Offline,
    Registering(Credentials, Pending<(), LoginError>),
    /// Without credentials: with a key.
    LoggingIn(Option<Credentials>, Pending<Ticket, LoginError>),
    Connecting(Pending<Session, ConnectError>),
    Online(Session),
    OpeningShowcase,
    /// No network at all: a pretend server inside the program.
    Showcase(Box<FakeServer>),
}

pub enum NetEvent {
    /// Logging in or connecting failed; the text says why.
    Failed(String),
    /// The password was right; the connection comes next. The key is there if
    /// it was asked for.
    LoggedIn {
        username: String,
        key: Option<String>,
    },
    /// The key to stay logged in with is not valid any more. The
    /// text is for the player.
    KeyRefused(String),
    Connected,
    Session(Event),
}

pub struct Network {
    // Before `client`: a session must be dropped before the runtime it uses.
    stage: Stage,
    /// `None` in the showcase.
    real: Option<(NetClient, Servers)>,
    /// Set for `--showcase`: logging in starts a pretend server instead.
    showcase: Option<Arc<GameData>>,
}

impl Network {
    pub fn new(ca: TrustedCa, servers: Servers) -> std::io::Result<Self> {
        Ok(Self {
            stage: Stage::Offline,
            real: Some((NetClient::new(ca)?, servers)),
            showcase: None,
        })
    }

    pub fn showcase(data: Arc<GameData>) -> Self {
        Self {
            stage: Stage::Offline,
            real: None,
            showcase: Some(data),
        }
    }

    pub fn start(&mut self, username: &str, password: &str, mode: Mode, stay: bool) {
        if self.showcase.is_some() {
            self.stage = Stage::OpeningShowcase;
            return;
        }
        let credentials = Credentials {
            username: username.to_owned(),
            password: password.to_owned(),
            mode,
            stay,
        };
        self.stage = match mode {
            Mode::Register => self.register(credentials),
            Mode::LogIn | Mode::LogInOrRegister => self.log_in(credentials),
        };
    }

    /// Logs in with a key from an earlier [`NetEvent::LoggedIn`].
    pub fn start_with_key(&mut self, key: &str) {
        if let Some((client, servers)) = &self.real {
            let pending = client.login_with_key(&servers.login_url, key);
            self.stage = Stage::LoggingIn(None, pending);
        }
    }

    /// The server forgets the key. Does not disturb what is going on.
    pub fn revoke_key(&self, key: &str) {
        if let Some((client, servers)) = &self.real {
            client.revoke_key(&servers.login_url, key);
        }
    }

    fn register(&self, c: Credentials) -> Stage {
        let Some((client, servers)) = &self.real else {
            return Stage::Offline;
        };
        let pending = client.register(&servers.login_url, &c.username, &c.password);
        Stage::Registering(c, pending)
    }

    fn log_in(&self, c: Credentials) -> Stage {
        let Some((client, servers)) = &self.real else {
            return Stage::Offline;
        };
        let pending = if c.stay {
            client.login_to_stay(&servers.login_url, &c.username, &c.password)
        } else {
            client.login(&servers.login_url, &c.username, &c.password)
        };
        Stage::LoggingIn(Some(c), pending)
    }

    /// Cancels whatever is going on, or logs out.
    pub fn disconnect(&mut self) {
        self.stage = Stage::Offline;
    }

    /// What is being waited for, if anything.
    pub fn progress(&self) -> Option<&'static str> {
        match &self.stage {
            Stage::Registering(..) => Some("Creating the account..."),
            Stage::LoggingIn(..) => Some("Logging in..."),
            Stage::Connecting(_) => Some("Connecting to the game server..."),
            Stage::Offline | Stage::OpeningShowcase | Stage::Online(..) | Stage::Showcase(_) => {
                None
            }
        }
    }

    /// Round trip to the server.
    pub fn ping(&self) -> Option<Duration> {
        match &self.stage {
            Stage::Online(session) => Some(session.rtt()),
            _ => None,
        }
    }

    /// What went through the connection so far. `None` if there is none.
    pub fn traffic(&self) -> Option<Traffic> {
        let Stage::Online(session) = &self.stage else {
            return None;
        };
        let stats = session.stats();
        Some(Traffic {
            ping: session.rtt(),
            sent: Volume {
                datagrams: stats.udp_tx.datagrams,
                bytes: stats.udp_tx.bytes,
            },
            received: Volume {
                datagrams: stats.udp_rx.datagrams,
                bytes: stats.udp_rx.bytes,
            },
            packets_sent: stats.path.sent_packets,
            packets_lost: stats.path.lost_packets,
        })
    }

    pub fn send(&mut self, msg: &ClientMsg) -> Result<(), SendError> {
        match &mut self.stage {
            Stage::Online(session) => session.send(msg),
            Stage::Showcase(server) => {
                server.send(msg);
                Ok(())
            }
            _ => Err(SendError::Closed),
        }
    }

    pub fn send_social(&mut self, request: &SocialRequest) -> Result<(), SendError> {
        match &mut self.stage {
            Stage::Online(session) => session.send_social(request),
            Stage::Showcase(server) => {
                server.send_social(request);
                Ok(())
            }
            _ => Err(SendError::Closed),
        }
    }

    /// Movement is allowed to get lost, so errors are only logged; a broken
    /// connection is reported by [`poll`](Self::poll).
    pub fn send_moves(&mut self, inputs: &[MoveInput]) {
        match &mut self.stage {
            Stage::Online(session) => {
                if let Err(error) = session.send_moves(inputs) {
                    tracing::debug!(%error, "movement not sent");
                }
            }
            Stage::Showcase(server) => server.send_moves(inputs),
            _ => {}
        }
    }

    /// Call at the server's tick rate; only the pretend server needs it.
    pub fn tick(&mut self) {
        if let Stage::Showcase(server) = &mut self.stage {
            server.step();
        }
    }

    pub fn is_showcase(&self) -> bool {
        self.showcase.is_some()
    }

    /// Directs the pretend server. False if there is none or it does not know
    /// the cue.
    pub fn cue(&mut self, name: &str) -> bool {
        match &mut self.stage {
            Stage::Showcase(server) => server.cue(name),
            _ => false,
        }
    }

    /// The next thing that happened, if any. Call until `None`.
    pub fn poll(&mut self) -> Option<NetEvent> {
        match &mut self.stage {
            Stage::Offline => None,
            Stage::Registering(_, pending) => {
                let result = pending.poll()?;
                self.registered(result)
            }
            Stage::LoggingIn(_, pending) => {
                let result = pending.poll()?;
                self.logged_in(result)
            }
            Stage::Connecting(pending) => match pending.poll()? {
                Ok(session) => {
                    self.stage = Stage::Online(session);
                    Some(NetEvent::Connected)
                }
                Err(error) => {
                    tracing::warn!(%error, "connecting failed");
                    self.fail(text::connect_error(&error))
                }
            },
            Stage::Online(session) => {
                let event = session.try_event()?;
                if let Event::Closed(reason) = &event {
                    tracing::info!(%reason, "session closed");
                    self.stage = Stage::Offline;
                }
                Some(NetEvent::Session(event))
            }
            Stage::OpeningShowcase => {
                let data = self.showcase.clone()?;
                match FakeServer::new(data) {
                    Ok(server) => {
                        self.stage = Stage::Showcase(Box::new(server));
                        Some(NetEvent::Connected)
                    }
                    Err(error) => self.fail(error),
                }
            }
            Stage::Showcase(server) => match server.poll() {
                Some(event) => Some(NetEvent::Session(event)),
                None => server
                    .poll_social()
                    .map(Event::Social)
                    .map(NetEvent::Session),
            },
        }
    }

    fn registered(&mut self, result: Result<(), LoginError>) -> Option<NetEvent> {
        let Stage::Registering(credentials, _) = std::mem::replace(&mut self.stage, Stage::Offline)
        else {
            return None;
        };
        match result {
            Ok(()) => {
                self.stage = self.log_in(credentials);
                None
            }
            // A script's account exists after all: its password is wrong.
            Err(LoginError::UsernameTaken) if credentials.mode == Mode::LogInOrRegister => {
                self.fail(text::login_error(&LoginError::InvalidCredentials))
            }
            Err(error) => {
                tracing::warn!(%error, "registering failed");
                self.fail(text::login_error(&error))
            }
        }
    }

    fn logged_in(&mut self, result: Result<Ticket, LoginError>) -> Option<NetEvent> {
        let Stage::LoggingIn(credentials, _) = std::mem::replace(&mut self.stage, Stage::Offline)
        else {
            return None;
        };
        match result {
            Ok(ticket) => {
                let (client, servers) = self.real.as_ref()?;
                let address = servers.gateway.as_ref().unwrap_or(&ticket.gateway_addr);
                self.stage = Stage::Connecting(client.connect(address, &ticket.ticket));
                credentials.map(|c| NetEvent::LoggedIn {
                    username: c.username,
                    key: ticket.key,
                })
            }
            Err(error) => {
                if let (LoginError::InvalidCredentials, Some(c)) = (&error, credentials) {
                    if c.mode == Mode::LogInOrRegister {
                        self.stage = self.register(c);
                        return None;
                    }
                }
                tracing::warn!(%error, "login failed");
                let why = text::login_error(&error);
                match error {
                    LoginError::InvalidKey => Some(NetEvent::KeyRefused(why)),
                    _ => self.fail(why),
                }
            }
        }
    }

    fn fail(&mut self, text: String) -> Option<NetEvent> {
        self.stage = Stage::Offline;
        Some(NetEvent::Failed(text))
    }
}
