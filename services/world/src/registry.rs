//! Which cores exist, whether they are alive, and which maps they host.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rpc::core::core_control_client::CoreControlClient;
use svc_common::AttachSecret;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::Channel;
use uuid::Uuid;

/// A core as seen by callers: how to reach it.
#[derive(Clone)]
pub struct Core {
    pub id: String,
    pub grpc_addr: String,
    pub client: CoreControlClient<InterceptedService<Channel, AttachSecret>>,
}

struct Entry {
    core: Core,
    boot_id: Uuid,
    maps: Vec<String>,
    last_seen: Instant,
    /// Characters may still be assigned to an earlier life of this core. It
    /// gets no characters until they have been released in the database.
    must_clear: bool,
}

/// What this process knows about a core.
pub enum Presence {
    Live(Box<Core>),
    /// Silent for too long, or being registered again.
    Down,
    /// Not heard of since world started, which was only a moment ago. It may
    /// be running, with players, and about to register.
    Unknown,
}

pub struct Registry {
    started: Instant,
    heartbeat_timeout: Duration,
    secret: AttachSecret,
    cores: Mutex<HashMap<String, Entry>>,
    /// Serializes registrations, which span a database update.
    pub registering: tokio::sync::Mutex<()>,
}

impl Registry {
    pub fn new(heartbeat_timeout: Duration, secret: AttachSecret) -> Self {
        Self {
            started: Instant::now(),
            heartbeat_timeout,
            secret,
            cores: Mutex::new(HashMap::new()),
            registering: tokio::sync::Mutex::new(()),
        }
    }

    fn cores(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        self.cores.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn is_alive(&self, entry: &Entry) -> bool {
        !entry.must_clear && entry.last_seen.elapsed() < self.heartbeat_timeout
    }

    /// First half of a registration. True means the core restarted or had
    /// been declared dead: the caller must release its characters before
    /// calling [`Registry::insert`]. Until then the core counts as down.
    ///
    /// A core this process has never seen is not cleared: usually world
    /// itself restarted and the core's players are still playing.
    pub fn must_clear(&self, core_id: &str, boot_id: Uuid) -> bool {
        match self.cores().get_mut(core_id) {
            Some(entry) => {
                entry.must_clear |= entry.boot_id != boot_id || !self.is_alive(entry);
                entry.must_clear
            }
            None => false,
        }
    }

    pub fn insert(
        &self,
        core_id: String,
        boot_id: Uuid,
        grpc_addr: String,
        maps: Vec<String>,
    ) -> anyhow::Result<()> {
        let channel = svc_common::lazy_channel(&grpc_addr)?;
        let client = CoreControlClient::with_interceptor(channel, self.secret.clone());
        let core = Core {
            id: core_id.clone(),
            grpc_addr,
            client,
        };
        let entry = Entry {
            core,
            boot_id,
            maps,
            last_seen: Instant::now(),
            must_clear: false,
        };
        self.cores().insert(core_id, entry);
        Ok(())
    }

    /// False if the core has to register (again).
    pub fn heartbeat(&self, core_id: &str, boot_id: Uuid) -> bool {
        match self.cores().get_mut(core_id) {
            Some(entry) if entry.boot_id == boot_id && self.is_alive(entry) => {
                entry.last_seen = Instant::now();
                true
            }
            _ => false,
        }
    }

    pub fn presence(&self, core_id: &str) -> Presence {
        match self.cores().get(core_id) {
            Some(entry) if self.is_alive(entry) => Presence::Live(Box::new(entry.core.clone())),
            // Every core sends something within this time, so afterwards an
            // unheard-of core is as dead as a silent one.
            None if self.started.elapsed() < self.heartbeat_timeout => Presence::Unknown,
            _ => Presence::Down,
        }
    }

    /// The live core hosting a map. If several do, always the same one.
    pub fn host_of(&self, map: &str) -> Option<Core> {
        self.cores()
            .values()
            .filter(|e| self.is_alive(e) && e.maps.iter().any(|m| m == map))
            .min_by(|a, b| a.core.id.cmp(&b.core.id))
            .map(|e| e.core.clone())
    }
}
