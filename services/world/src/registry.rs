//! Which cores exist, whether they are alive, and which maps, or which area of
//! a map, they host.
//!
//! A core is dead when it has sent nothing for the heartbeat timeout. That is
//! only fair while world could have received something. When world itself did
//! not run (a paused container, a frozen host, a blocked runtime), it knows as
//! little about its cores as after a restart, so it treats them the same way:
//! each gets the full timeout again to be heard from.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use protocol::MapId;
use rpc::core::core_control_client::CoreControlClient;
use rpc::world::CorePeer;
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
    maps: Vec<MapId>,
    /// The only area of its only map that it runs.
    area: Option<u8>,
    last_seen: Instant,
    /// World has stalled since it last heard from this core.
    unheard: bool,
    /// Characters may still be assigned to an earlier life of this core. It
    /// gets no characters until they have been released in the database.
    must_clear: bool,
}

/// What this process knows about a core.
pub enum Presence {
    Live(Box<Core>),
    /// Silent for too long, or being registered again.
    Down,
    /// Not heard of since world started or last stalled, which was only a
    /// moment ago. It may be running, with players, and about to call.
    Unknown,
}

struct State {
    cores: HashMap<String, Entry>,
    /// When world started or its last stall ended.
    awake_since: Instant,
    /// The last time world is known to have been running.
    last_pulse: Instant,
}

type Clock = Box<dyn Fn() -> Instant + Send + Sync>;

pub struct Registry {
    heartbeat_timeout: Duration,
    secret: AttachSecret,
    clock: Clock,
    state: Mutex<State>,
    /// Serializes registrations, which span a database update.
    pub registering: tokio::sync::Mutex<()>,
}

impl Registry {
    pub fn new(heartbeat_timeout: Duration, secret: AttachSecret) -> Self {
        Self::with_clock(heartbeat_timeout, secret, Box::new(Instant::now))
    }

    fn with_clock(heartbeat_timeout: Duration, secret: AttachSecret, clock: Clock) -> Self {
        let now = clock();
        Self {
            heartbeat_timeout,
            secret,
            clock,
            state: Mutex::new(State {
                cores: HashMap::new(),
                awake_since: now,
                last_pulse: now,
            }),
            registering: tokio::sync::Mutex::new(()),
        }
    }

    /// A longer gap between two pulses is a stall. Cores send every 2 s; this
    /// limit is short enough that a gap below it cannot make one look dead.
    fn stall_limit(&self) -> Duration {
        self.heartbeat_timeout / 3
    }

    /// Calls [`Registry::pulse`] for ever, often enough that only a stall
    /// leaves a long gap.
    pub async fn keep_pulse(&self) {
        loop {
            self.pulse();
            tokio::time::sleep(self.stall_limit() / 8).await;
        }
    }

    /// Changes when world has stalled. A call to a core that ran into its time
    /// limit across a stall says nothing about the core.
    pub fn awake_since(&self) -> Instant {
        self.state().0.awake_since
    }

    pub fn pulse(&self) {
        drop(self.state());
    }

    /// The state and the current time. Every access notices a stall first:
    /// after one, a request may be handled before the next regular pulse.
    fn state(&self) -> (MutexGuard<'_, State>, Instant) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let now = (self.clock)();
        let before = state.last_pulse;
        state.last_pulse = now;
        let gap = now.saturating_duration_since(before);
        if gap > self.stall_limit() {
            tracing::warn!(?gap, "world has not been running; waiting for its cores");
            state.awake_since = now;
            for entry in state.cores.values_mut() {
                // Those dead before the stall stay dead.
                entry.unheard |= self.is_recent(entry.last_seen, before);
            }
        }
        (state, now)
    }

    fn is_recent(&self, then: Instant, now: Instant) -> bool {
        now.saturating_duration_since(then) < self.heartbeat_timeout
    }

    fn is_alive(&self, entry: &Entry, now: Instant) -> bool {
        !entry.must_clear && !entry.unheard && self.is_recent(entry.last_seen, now)
    }

    /// First half of a registration. True means the core restarted or had
    /// been declared dead: the caller must release its characters before
    /// calling [`Registry::insert`]. Until then the core counts as down.
    ///
    /// A core this process has never seen is not cleared: usually world
    /// itself restarted and the core's players are still playing. The same
    /// goes for one not heard from since a stall, if it is the same process.
    pub fn must_clear(&self, core_id: &str, boot_id: Uuid) -> bool {
        let (mut state, now) = self.state();
        match state.cores.get_mut(core_id) {
            Some(entry) => {
                let excused = entry.unheard || self.is_alive(entry, now);
                entry.must_clear |= entry.boot_id != boot_id || !excused;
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
        maps: Vec<MapId>,
        area: Option<u8>,
    ) -> anyhow::Result<()> {
        let channel = svc_common::lazy_channel(&grpc_addr)?;
        let client = CoreControlClient::with_interceptor(channel, self.secret.clone());
        let core = Core {
            id: core_id.clone(),
            grpc_addr,
            client,
        };
        let (mut state, now) = self.state();
        let entry = Entry {
            core,
            boot_id,
            maps,
            area,
            last_seen: now,
            unheard: false,
            must_clear: false,
        };
        state.cores.insert(core_id, entry);
        Ok(())
    }

    /// False if the core has to register (again).
    pub fn heartbeat(&self, core_id: &str, boot_id: Uuid) -> bool {
        let (mut state, now) = self.state();
        match state.cores.get_mut(core_id) {
            Some(entry)
                if entry.boot_id == boot_id
                    && !entry.must_clear
                    && (entry.unheard || self.is_alive(entry, now)) =>
            {
                entry.last_seen = now;
                entry.unheard = false;
                true
            }
            _ => false,
        }
    }

    pub fn presence(&self, core_id: &str) -> Presence {
        let (state, now) = self.state();
        let unheard = match state.cores.get(core_id) {
            Some(entry) if self.is_alive(entry, now) => {
                return Presence::Live(Box::new(entry.core.clone()))
            }
            Some(entry) => entry.unheard && !entry.must_clear,
            None => true,
        };
        // Every core sends something within this time, so afterwards an
        // unheard-of core is as dead as a silent one.
        if unheard && self.is_recent(state.awake_since, now) {
            Presence::Unknown
        } else {
            Presence::Down
        }
    }

    /// The live core hosting a map or, if the map is cut into areas, this area of
    /// it. If several do, always the same one. A core without an area hosts all
    /// of its maps.
    pub fn host_of(&self, map: MapId, area: Option<u8>) -> Option<Core> {
        let (state, now) = self.state();
        state
            .cores
            .values()
            .filter(|e| self.is_alive(e, now) && e.maps.contains(&map))
            .filter(|e| e.area.is_none() || e.area == area)
            .min_by_key(|e| (e.area.is_none(), &e.core.id))
            .map(|e| e.core.clone())
    }

    /// Whether any part of the map is hosted by a live core.
    pub fn is_hosted(&self, map: MapId) -> bool {
        let (state, now) = self.state();
        let mut cores = state.cores.values();
        cores.any(|e| self.is_alive(e, now) && e.maps.contains(&map))
    }

    /// The live cores that run the other areas of this core's map.
    pub fn peers_of(&self, core_id: &str) -> Vec<CorePeer> {
        let (state, now) = self.state();
        let Some(me) = state.cores.get(core_id) else {
            return Vec::new();
        };
        if me.area.is_none() {
            return Vec::new();
        }
        let others = state.cores.values().filter(|e| {
            self.is_alive(e, now) && e.core.id != core_id && e.maps == me.maps && e.area != me.area
        });
        others
            .filter_map(|e| {
                Some(CorePeer {
                    area: e.area?.into(),
                    core_id: e.core.id.clone(),
                    boot_id: e.boot_id.to_string(),
                    grpc_addr: e.core.grpc_addr.clone(),
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    const TOWN: MapId = MapId(1);
    const TIMEOUT: Duration = Duration::from_secs(6);

    struct Simulated {
        registry: Registry,
        now: Arc<Mutex<Instant>>,
    }

    impl Simulated {
        fn new() -> Self {
            let now = Arc::new(Mutex::new(Instant::now()));
            let clock = now.clone();
            let secret = AttachSecret::new("test-secret-0123456789").unwrap();
            let clock: Clock = Box::new(move || *clock.lock().unwrap());
            let registry = Registry::with_clock(TIMEOUT, secret, clock);
            Self { registry, now }
        }

        fn register(&self, core: &str, boot: Uuid) {
            self.register_area(core, boot, TOWN, None);
        }

        fn register_area(&self, core: &str, boot: Uuid, map: MapId, area: Option<u8>) {
            let addr = "http://127.0.0.1:1".into();
            self.registry
                .insert(core.into(), boot, addr, vec![map], area)
                .unwrap();
        }

        fn host(&self, map: MapId, area: Option<u8>) -> Option<String> {
            self.registry.host_of(map, area).map(|core| core.id)
        }

        /// Time passes in which world does not run.
        fn stall(&self, seconds: u64) {
            *self.now.lock().unwrap() += Duration::from_secs(seconds);
        }

        /// Time passes normally.
        fn run(&self, seconds: u64) {
            for _ in 0..seconds {
                self.stall(1);
                self.registry.pulse();
            }
        }

        fn presence(&self, core: &str) -> &'static str {
            match self.registry.presence(core) {
                Presence::Live(_) => "live",
                Presence::Down => "down",
                Presence::Unknown => "unknown",
            }
        }
    }

    #[tokio::test]
    async fn a_stall_of_world_does_not_count_as_silence() {
        let (s, boot) = (Simulated::new(), Uuid::new_v4());
        s.register("core-1", boot);
        s.stall(9);
        assert_eq!(s.presence("core-1"), "unknown");
        assert!(s.host(TOWN, None).is_none());
        // The same process may heartbeat or register, even after the grace.
        assert!(!s.registry.must_clear("core-1", boot));
        s.run(7);
        assert_eq!(s.presence("core-1"), "down");
        assert!(!s.registry.must_clear("core-1", boot));
        assert!(s.registry.heartbeat("core-1", boot));
        assert_eq!(s.presence("core-1"), "live");
        // From then on its silence counts again.
        s.run(7);
        assert!(!s.registry.heartbeat("core-1", boot));
        assert!(s.registry.must_clear("core-1", boot));
    }

    #[tokio::test]
    async fn a_core_that_died_during_the_stall_is_cleared() {
        let (s, boot) = (Simulated::new(), Uuid::new_v4());
        s.register("core-1", boot);
        s.stall(9);
        s.registry.pulse();
        s.run(5);
        assert_eq!(s.presence("core-1"), "unknown");
        s.run(1);
        assert_eq!(s.presence("core-1"), "down");
        // A new process under this name does not have the characters.
        let new_boot = Uuid::new_v4();
        assert!(!s.registry.heartbeat("core-1", new_boot));
        assert!(s.registry.must_clear("core-1", new_boot));
        // Until they are released nothing excuses it, not even a stall.
        s.stall(9);
        assert_eq!(s.presence("core-1"), "down");
        assert!(!s.registry.heartbeat("core-1", boot));
    }

    #[tokio::test]
    async fn a_core_dead_before_the_stall_stays_dead() {
        let (s, boot) = (Simulated::new(), Uuid::new_v4());
        s.register("core-1", boot);
        s.run(7);
        s.stall(9);
        assert_eq!(s.presence("core-1"), "down");
        assert!(s.registry.must_clear("core-1", boot));
    }

    #[tokio::test]
    async fn every_area_has_its_own_core() {
        let s = Simulated::new();
        const WORLD: MapId = MapId(3);
        for area in 0..9 {
            s.register_area(&format!("core-a{area}"), Uuid::new_v4(), WORLD, Some(area));
        }
        for area in 0..9 {
            assert_eq!(s.host(WORLD, Some(area)), Some(format!("core-a{area}")));
            let peers = s.registry.peers_of(&format!("core-a{area}"));
            let mut areas: Vec<u32> = peers.iter().map(|p| p.area).collect();
            areas.sort_unstable();
            let others: Vec<u32> = (0..9).filter(|a| *a != u32::from(area)).collect();
            assert_eq!(areas, others);
        }
        assert_eq!(s.host(TOWN, None), None);
        assert!(s.registry.is_hosted(WORLD) && !s.registry.is_hosted(TOWN));
        assert!(s.registry.peers_of("nobody").is_empty());

        // One dies: only its area is without a core, and nobody is sent to it.
        let boots: Vec<(String, Uuid)> = {
            let (state, _) = s.registry.state();
            let cores = state.cores.values();
            cores.map(|e| (e.core.id.clone(), e.boot_id)).collect()
        };
        for _ in 0..7 {
            s.run(1);
            for (core, boot) in boots.iter().filter(|(core, _)| core != "core-a4") {
                assert!(s.registry.heartbeat(core, *boot));
            }
        }
        assert_eq!(s.host(WORLD, Some(4)), None);
        assert_eq!(s.host(WORLD, Some(5)).as_deref(), Some("core-a5"));
        assert_eq!(s.registry.peers_of("core-a5").len(), 7);
    }

    #[tokio::test]
    async fn a_core_without_an_area_hosts_the_whole_map() {
        let s = Simulated::new();
        s.register("core-1", Uuid::new_v4());
        assert_eq!(s.host(TOWN, None).as_deref(), Some("core-1"));
        assert_eq!(s.host(TOWN, Some(4)).as_deref(), Some("core-1"));
        s.register_area("core-a4", Uuid::new_v4(), TOWN, Some(4));
        assert_eq!(s.host(TOWN, Some(4)).as_deref(), Some("core-a4"));
        assert_eq!(s.host(TOWN, Some(5)).as_deref(), Some("core-1"));
    }
}
