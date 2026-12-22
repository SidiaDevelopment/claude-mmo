//! Client side of the network: login over HTTPS and the QUIC game session.
//! Shared by the game client and the bots. Contains no game logic.
//!
//! # Async use (bots)
//!
//! ```no_run
//! # async fn demo() -> Result<(), Box<dyn std::error::Error>> {
//! use netclient::{connect, Event, LoginClient, TrustedCa, DEFAULT_TIMEOUT};
//!
//! let ca = TrustedCa::from_file("certs/ca.pem")?;
//! let login = LoginClient::new(&ca, "https://localhost:8443")?;
//! login.register("Alice", "correct horse").await?;
//! let ticket = login.login("Alice", "correct horse").await?;
//! let mut session = connect(&ca, &ticket.gateway_addr, &ticket.ticket, DEFAULT_TIMEOUT).await?;
//! session.send(&protocol::ClientMsg::ListCharacters)?;
//! while let Some(event) = session.next_event().await {
//!     match event {
//!         Event::Msg(msg) => println!("{msg:?}"),
//!         Event::Move(update) => println!("tick {}", update.tick),
//!         Event::Social(event) => println!("{event:?}"),
//!         Event::Closed(reason) => println!("closed: {reason}"),
//!     }
//! }
//! # Ok(()) }
//! ```
//!
//! # Use from a render loop
//!
//! [`NetClient`] owns a Tokio runtime on its own thread. Requests return a
//! [`Pending`] that is polled once per frame; the resulting [`Session`] is the
//! same type as above, used through its non-blocking methods
//! ([`Session::send`], [`Session::send_moves`], [`Session::send_social`],
//! [`Session::try_event`]).
//!
//! # Talking to another machine
//!
//! The host part of the address you pass is both what is connected to and the
//! name the server's certificate must be valid for. To play against another
//! computer, use its name or IP in the login URL (`https://192.168.1.20:8443`),
//! and on that computer (1) create the certificate for that same name or IP
//! (`devcert --force 192.168.1.20`), (2) set `PUBLIC_GATEWAY_ADDR` to it, and
//! (3) copy its `certs/ca.pem` to the client. There is deliberately no way to
//! switch certificate verification off or to use the system's trusted
//! certificates.

mod address;
mod login;
mod session;
mod social;
mod threaded;
mod tls;

pub use address::BadAddress;
pub use login::{LoginClient, LoginError, Ticket};
pub use session::{connect, quic_config, CloseReason, ConnectError, Event, SendError, Session};
pub use threaded::{NetClient, Pending};
pub use tls::{CaError, TrustedCa};

/// Limit for one login request, or for connecting to the gateway including
/// the answer to `Hello`.
pub const DEFAULT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
