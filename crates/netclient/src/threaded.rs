//! For callers that must never wait, such as a render loop: a Tokio runtime
//! on its own thread, and requests whose result is polled.

use std::future::Future;
use std::time::{Duration, Instant};

use tokio::runtime::Runtime;
use tokio::sync::{oneshot, watch};
use tokio::task::AbortHandle;

use crate::session::{connect_with_shutdown, ConnectError, Session};
use crate::{LoginClient, LoginError, Ticket, TrustedCa, DEFAULT_TIMEOUT};

/// How long dropping a [`NetClient`] may wait for open sessions to tell the
/// server goodbye.
const GOODBYE: Duration = Duration::from_millis(250);

/// Owns the network thread. Keep it for as long as any [`Session`] or
/// [`Pending`] made by it is in use. No method blocks; only dropping it may
/// take up to 250 ms, and only while a session is still open or
/// connecting.
pub struct NetClient {
    ca: TrustedCa,
    /// `None` only while being dropped.
    runtime: Option<Runtime>,
    /// Set to true to close all sessions; each open session holds a receiver.
    shutdown: watch::Sender<bool>,
}

impl NetClient {
    pub fn new(ca: TrustedCa) -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("netclient")
            .enable_all()
            .build()?;
        Ok(Self {
            ca,
            runtime: Some(runtime),
            shutdown: watch::Sender::new(false),
        })
    }

    /// `login_url` is `https://host[:port]`.
    pub fn register(
        &self,
        login_url: &str,
        username: &str,
        password: &str,
    ) -> Pending<(), LoginError> {
        let client = LoginClient::new(&self.ca, login_url);
        let (username, password) = (username.to_owned(), password.to_owned());
        self.start(async move { client?.register(&username, &password).await })
    }

    pub fn login(
        &self,
        login_url: &str,
        username: &str,
        password: &str,
    ) -> Pending<Ticket, LoginError> {
        let client = LoginClient::new(&self.ca, login_url);
        let (username, password) = (username.to_owned(), password.to_owned());
        self.start(async move { client?.login(&username, &password).await })
    }

    /// Logs in and asks for a key to stay logged in with.
    pub fn login_to_stay(
        &self,
        login_url: &str,
        username: &str,
        password: &str,
    ) -> Pending<Ticket, LoginError> {
        let client = LoginClient::new(&self.ca, login_url);
        let (username, password) = (username.to_owned(), password.to_owned());
        self.start(async move { client?.login_to_stay(&username, &password).await })
    }

    pub fn login_with_key(&self, login_url: &str, key: &str) -> Pending<Ticket, LoginError> {
        let client = LoginClient::new(&self.ca, login_url);
        let key = key.to_owned();
        self.start(async move { client?.login_with_key(&key).await })
    }

    /// Revokes a login key in the background. If that fails the key ends by
    /// itself some time after its last use.
    pub fn revoke_key(&self, login_url: &str, key: &str) {
        let client = LoginClient::new(&self.ca, login_url);
        let key = key.to_owned();
        if let Some(runtime) = &self.runtime {
            runtime.spawn(async move {
                let result = match client {
                    Ok(client) => client.revoke_key(&key).await,
                    Err(error) => Err(error),
                };
                if let Err(error) = result {
                    tracing::warn!(%error, "the login key was not revoked");
                }
            });
        }
    }

    /// Connects to the gateway and presents the ticket (see [`crate::connect`]).
    pub fn connect(&self, gateway_addr: &str, ticket: &str) -> Pending<Session, ConnectError> {
        let (ca, shutdown) = (self.ca.clone(), self.shutdown.subscribe());
        let (gateway_addr, ticket) = (gateway_addr.to_owned(), ticket.to_owned());
        self.start(async move {
            connect_with_shutdown(&ca, &gateway_addr, &ticket, DEFAULT_TIMEOUT, Some(shutdown))
                .await
        })
    }

    fn start<T, E>(
        &self,
        work: impl Future<Output = Result<T, E>> + Send + 'static,
    ) -> Pending<T, E>
    where
        T: Send + 'static,
        E: Send + 'static,
    {
        let (tx, result) = oneshot::channel();
        let task = self.runtime.as_ref().map(|runtime| {
            let task = runtime.spawn(async move {
                // Nobody is interested any more if this fails.
                let _ = tx.send(work.await);
            });
            task.abort_handle()
        });
        Pending {
            result: Some(result),
            task,
        }
    }
}

impl Drop for NetClient {
    fn drop(&mut self) {
        self.shutdown.send_replace(true);
        let start = Instant::now();
        while self.shutdown.receiver_count() > 0 && start.elapsed() < GOODBYE {
            std::thread::sleep(Duration::from_millis(5));
        }
        if let Some(runtime) = self.runtime.take() {
            // The plain drop would wait for a name lookup in progress.
            runtime.shutdown_background();
        }
    }
}

/// A request in progress on the network thread. Dropping it cancels the
/// request (a request already sent may still take effect on the server).
#[must_use = "dropping it cancels the request"]
pub struct Pending<T, E> {
    result: Option<oneshot::Receiver<Result<T, E>>>,
    task: Option<AbortHandle>,
}

impl<T, E: Interrupted> Pending<T, E> {
    /// Never blocks. `None` while in progress; the result once; then `None`.
    pub fn poll(&mut self) -> Option<Result<T, E>> {
        let outcome = match self.result.as_mut()?.try_recv() {
            Ok(outcome) => outcome,
            Err(oneshot::error::TryRecvError::Empty) => return None,
            Err(oneshot::error::TryRecvError::Closed) => Err(E::interrupted()),
        };
        self.result = None;
        Some(outcome)
    }
}

impl<T, E> Drop for Pending<T, E> {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

/// Lets [`Pending::poll`] report that the network thread is gone.
pub trait Interrupted {
    fn interrupted() -> Self;
}

impl Interrupted for LoginError {
    fn interrupted() -> Self {
        Self::Interrupted
    }
}

impl Interrupted for ConnectError {
    fn interrupted() -> Self {
        Self::Interrupted
    }
}
