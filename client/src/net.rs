//! From user name and password to an open game session, polled once per frame.
//! Never blocks.

use netclient::{
    ConnectError, Event, LoginError, NetClient, Pending, SendError, Session, Ticket, TrustedCa,
};
use protocol::{ClientMsg, MoveInput};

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
}

enum Stage {
    Offline,
    Registering(Credentials, Pending<(), LoginError>),
    LoggingIn(Credentials, Pending<Ticket, LoginError>),
    Connecting(Pending<Session, ConnectError>),
    Online(Session),
}

pub enum NetEvent {
    /// Logging in or connecting failed; the text says why.
    Failed(String),
    Connected,
    Session(Event),
}

pub struct Network {
    // Before `client`: a session must be dropped before the runtime it uses.
    stage: Stage,
    client: NetClient,
    servers: Servers,
}

impl Network {
    pub fn new(ca: TrustedCa, servers: Servers) -> std::io::Result<Self> {
        Ok(Self {
            stage: Stage::Offline,
            client: NetClient::new(ca)?,
            servers,
        })
    }

    pub fn start(&mut self, username: &str, password: &str, mode: Mode) {
        let credentials = Credentials {
            username: username.to_owned(),
            password: password.to_owned(),
            mode,
        };
        self.stage = match mode {
            Mode::Register => self.register(credentials),
            Mode::LogIn | Mode::LogInOrRegister => self.log_in(credentials),
        };
    }

    fn register(&self, c: Credentials) -> Stage {
        let url = &self.servers.login_url;
        let pending = self.client.register(url, &c.username, &c.password);
        Stage::Registering(c, pending)
    }

    fn log_in(&self, c: Credentials) -> Stage {
        let url = &self.servers.login_url;
        let pending = self.client.login(url, &c.username, &c.password);
        Stage::LoggingIn(c, pending)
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
            Stage::Offline | Stage::Online(_) => None,
        }
    }

    pub fn session(&self) -> Option<&Session> {
        match &self.stage {
            Stage::Online(session) => Some(session),
            _ => None,
        }
    }

    pub fn send(&self, msg: &ClientMsg) -> Result<(), SendError> {
        self.session().ok_or(SendError::Closed)?.send(msg)
    }

    /// Movement is allowed to get lost, so errors are only logged; a broken
    /// connection is reported by [`poll`](Self::poll).
    pub fn send_moves(&self, inputs: &[MoveInput]) {
        if let Some(Err(error)) = self.session().map(|s| s.send_moves(inputs)) {
            tracing::debug!(%error, "movement not sent");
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
                let address = self
                    .servers
                    .gateway
                    .as_ref()
                    .unwrap_or(&ticket.gateway_addr);
                self.stage = Stage::Connecting(self.client.connect(address, &ticket.ticket));
                None
            }
            Err(LoginError::InvalidCredentials) if credentials.mode == Mode::LogInOrRegister => {
                self.stage = self.register(credentials);
                None
            }
            Err(error) => {
                tracing::warn!(%error, "login failed");
                self.fail(text::login_error(&error))
            }
        }
    }

    fn fail(&mut self, text: String) -> Option<NetEvent> {
        self.stage = Stage::Offline;
        Some(NetEvent::Failed(text))
    }
}
