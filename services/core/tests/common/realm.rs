//! Several cores, each with an area of one map, in one process: on the line in memory, with a
//! fake database that refuses whoever does not own a character, the real book of the keeper, a
//! fake world service and a fake gateway whose clients check everything they are told.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use core_service::area::{AreaStart, HandOverAnswer, HandOverCall, HandOverOutcome, HandOverPort};
use core_service::border::{memory_borders, BorderPort};
use core_service::config::Timings;
use core_service::persistence::{Job, JobResult};
use core_service::sim::{Control, FromLink, Outputs, Sim};
use core_service::social::{Parties, PartyChange};
use core_service::store::StoreError;
use core_service::world::{Release, TransferCall};
use gamedata::areas::AreaGrid;
use gamedata::{GameData, MapDef, Spawner};
use keeper_service::write::Owner;
use keeping::{FromKeeper, ToKeeper};
use protocol::{
    EntityId, EntityKind, GameEvent, GameRequest, ItemId, ItemView, MapId, MoveInput, MoveUpdate,
    ServerMsg, Vec3,
};
use rpc::core::{core_to_gateway::Msg, CoreToGateway, DropReason};
use tokio::sync::{mpsc, oneshot};
use tonic::Status;
use uuid::Uuid;

use super::harness::FakeDb;
use super::keeper::FakeKeeper;

const LINK: u64 = 1;
/// Metres per tick of the test data.
pub const STEP: f32 = 6.0 / 20.0;

/// The test data with a map that is cut into nine areas.
pub fn world(side: f32, spawners: Vec<Spawner>) -> GameData {
    let mut data = GameData::load(super::data_dir()).unwrap();
    let map = MapDef {
        id: MapId(3),
        key: "world".into(),
        min: [0.0; 2],
        max: [side; 2],
        spawn: [side * 0.1, side * 0.95],
        spawn_radius: 2.0,
        obstacle: vec![],
        spawner: spawners,
        ..data.maps["meadow"].clone()
    };
    data.maps.insert(map);
    data
}

pub fn spawner(monster: &str, center: [f32; 2]) -> Spawner {
    Spawner {
        monster: super::monster(monster),
        center,
        radius: 0.0,
        count: 1,
    }
}

/// What several cores share: who owns whom, and which lines are cut.
#[derive(Default)]
pub struct Shared {
    /// Area and epoch.
    pub owners: HashMap<Uuid, (u8, i64)>,
    pub cut: HashSet<(u8, u8)>,
    /// Areas whose core is down.
    pub down: HashSet<u8>,
    /// Answers instead of the truth, for the next calls: whether it moves nevertheless.
    pub silent: Vec<bool>,
    /// Bytes on the line, by sender and receiver, and the largest packet.
    pub bytes: HashMap<(u8, u8), u64>,
    pub hand_overs: u32,
    pub tick: u32,
    /// Ticks until world answers.
    pub world_delay: u32,
}

type SharedRef = Arc<Mutex<Shared>>;

struct Line {
    area: u8,
    inner: Box<dyn BorderPort>,
    shared: SharedRef,
    /// On their way, with the tick that they arrive in.
    held: VecDeque<(u32, u8, Vec<u8>)>,
}

/// So many ticks at most a packet takes longer than it has to.
const JITTER: u32 = 2;

impl BorderPort for Line {
    fn send(&mut self, to: u8, payload: Vec<u8>) {
        if self.reachable(to) {
            let mut shared = self.shared.lock().unwrap();
            *shared.bytes.entry((self.area, to)).or_default() += payload.len() as u64;
            drop(shared);
            self.inner.send(to, payload);
        }
    }

    fn drain(&mut self) -> Vec<(u8, Vec<u8>)> {
        let tick = self.shared.lock().unwrap().tick;
        for (from, payload) in self.inner.drain() {
            // Nothing overtakes what was sent before.
            let earliest = self.held.back().map_or(0, |(at, ..)| *at);
            let at = (tick + fastrand::u32(0..=JITTER)).max(earliest);
            self.held.push_back((at, from, payload));
        }
        let mut arrived = Vec::new();
        while let Some((_, from, payload)) = self.held.pop_front_if(|(at, ..)| *at <= tick) {
            arrived.push((from, payload));
        }
        arrived
    }

    fn reachable(&self, area: u8) -> bool {
        let pair = (self.area.min(area), self.area.max(area));
        self.inner.reachable(area) && !self.shared.lock().unwrap().cut.contains(&pair)
    }
}

struct WorldService {
    area: u8,
    shared: SharedRef,
    asked: Vec<(u32, HandOverCall)>,
}

impl HandOverPort for WorldService {
    fn ask(&mut self, call: HandOverCall) {
        let shared = self.shared.lock().unwrap();
        self.asked.push((shared.tick + shared.world_delay, call));
    }

    fn answers(&mut self) -> Vec<HandOverAnswer> {
        let mut shared = self.shared.lock().unwrap();
        let tick = shared.tick;
        let due = self.asked.extract_if(.., |(at, _)| *at <= tick);
        due.map(|(_, call)| {
            let silent = shared.silent.pop();
            let character = call.stay.character;
            let owned = shared.owners.get(&character) == Some(&(self.area, call.epoch));
            let up = !shared.down.contains(&call.to_area);
            let outcome = if !owned {
                HandOverOutcome::NotOwner
            } else if !up || silent == Some(false) {
                HandOverOutcome::StillOwner
            } else {
                let epoch = call.epoch + 1;
                shared.owners.insert(character, (call.to_area, epoch));
                shared.hand_overs += 1;
                let core_grpc_addr = call.to_area.to_string();
                HandOverOutcome::Moved {
                    epoch,
                    core_grpc_addr,
                }
            };
            let outcome = silent.map_or(outcome, |_| HandOverOutcome::Unknown);
            HandOverAnswer { call, outcome }
        })
        .collect()
    }
}

pub struct Node {
    pub sim: Sim,
    jobs: mpsc::UnboundedReceiver<Job>,
    asks: mpsc::UnboundedReceiver<ToKeeper>,
    _releases: mpsc::UnboundedReceiver<Release>,
    _transfers: mpsc::UnboundedReceiver<TransferCall>,
    link: mpsc::Receiver<Result<CoreToGateway, Status>>,
    _closed: oneshot::Receiver<()>,
    /// The time that its ticks took.
    pub spent: Vec<Duration>,
}

/// A client as its player would see it.
pub struct Client {
    pub character: Uuid,
    pub session: String,
    /// Where its gateway sends to.
    pub area: u8,
    /// Where it goes next, at which tick, and the epoch.
    switch: Option<(u32, u8, i64)>,
    pub me: EntityId,
    pub seq: u32,
    pub walks: [f32; 2],
    last_inputs: Vec<MoveInput>,
    pub acked: u32,
    pub position: Vec3,
    /// What it sees.
    pub seen: HashMap<EntityId, (EntityKind, Vec3)>,
    pub events: Vec<GameEvent>,
    pub owners: HashMap<EntityId, u8>,
    pub entered: u32,
    pub spawns: HashMap<EntityId, u32>,
    pub despawns: HashMap<EntityId, u32>,
    pub dropped: Option<DropReason>,
    last_update: u32,
    /// Metres that it can go in a tick.
    step: f32,
    /// Most ticks between two movement updates.
    pub longest_gap: u32,
    pub hand_overs: u32,
    /// What it believes to have: gold, and how much of which item.
    pub gold: u64,
    pub items: HashMap<Uuid, (ItemId, u16)>,
}

pub struct Realm {
    pub data: GameData,
    pub grid: AreaGrid,
    pub nodes: Vec<Option<Node>>,
    ports: Vec<Option<Box<dyn BorderPort>>>,
    pub shared: SharedRef,
    pub db: FakeDb,
    pub now: Instant,
    pub tick: u32,
    pub clients: Vec<Client>,
    /// Ticks that the database takes.
    pub job_delay: u32,
    jobs: Vec<(u32, u8, Job)>,
    pub keeper: FakeKeeper,
    /// Ticks that a message to or from the keeper takes.
    pub keeper_delay: u32,
    /// Nobody can reach it.
    keeper_is_down: bool,
    /// The keeper cannot write.
    pub database_is_down: bool,
    to_keeper: VecDeque<(u32, u8, ToKeeper)>,
    from_keeper: VecDeque<(u32, u8, FromKeeper)>,
    /// Saves that were refused because the core was not the owner.
    pub refused: u32,
    /// Ticks until the gateway goes to the next core after it has been told.
    pub gateway_delay: u32,
    tick_zero: u64,
    /// The longest time that a character was nowhere, in ticks.
    pub nowhere: HashMap<Uuid, u32>,
}

impl Realm {
    /// With the cores of these areas.
    pub fn new(data: GameData, areas: &[u8]) -> Self {
        let grid = AreaGrid::of(&data.maps["world"]).unwrap();
        let mut ports: Vec<_> = memory_borders(grid.count()).into_iter().map(Some).collect();
        for (area, port) in (0u8..).zip(&mut ports) {
            if !areas.contains(&area) {
                *port = None;
            }
        }
        let shared = SharedRef::default();
        let all: HashSet<u8> = (0..grid.count()).collect();
        shared.lock().unwrap().down = all.iter().copied().filter(|a| !areas.contains(a)).collect();
        let mut realm = Self {
            keeper: FakeKeeper::new(&data),
            keeper_delay: 0,
            keeper_is_down: false,
            database_is_down: false,
            to_keeper: VecDeque::new(),
            from_keeper: VecDeque::new(),
            data,
            grid,
            nodes: (0..grid.count()).map(|_| None).collect(),
            ports,
            shared,
            db: FakeDb::default(),
            now: Instant::now(),
            tick: 0,
            clients: Vec::new(),
            job_delay: 0,
            jobs: Vec::new(),
            refused: 0,
            gateway_delay: 1,
            // Later than now, so that all of them begin with tick 0.
            tick_zero: core_service::area::unix_ms() + 3_600_000,
            nowhere: HashMap::new(),
        };
        // As different processes would.
        std::thread::scope(|scope| {
            let starts = areas.iter().map(|area| {
                let port = realm.ports[usize::from(*area)].take().unwrap();
                let (data, shared) = (&realm.data, realm.shared.clone());
                let tick_zero = realm.tick_zero;
                scope.spawn(move || (*area, node(data, *area, port, shared, tick_zero)))
            });
            let starts: Vec<_> = starts.collect();
            for start in starts {
                let (area, node) = start.join().unwrap();
                realm.nodes[usize::from(area)] = Some(node);
            }
        });
        let now = realm.now;
        for node in realm.nodes.iter_mut().flatten() {
            open_link(node, now);
        }
        // Until they know each other.
        realm.run(3);
        realm
    }

    /// The process of a core dies.
    pub fn kill(&mut self, area: u8) {
        self.nodes[usize::from(area)] = None;
        self.shared.lock().unwrap().down.insert(area);
        self.jobs.retain(|(_, of, _)| *of != area);
        // What it has said may still arrive.
        let lost = fastrand::usize(..=self.to_keeper.len());
        let mut n = 0;
        self.to_keeper.retain(|(_, of, _)| {
            n += 1;
            *of != area || n <= lost
        });
        self.from_keeper.retain(|(_, of, _)| *of != area);
    }

    /// The keeper dies, or cannot be reached: what is on its way to it and from it
    /// is lost.
    pub fn stop_keeper(&mut self) {
        self.keeper_is_down = true;
        self.to_keeper.clear();
        self.from_keeper.clear();
    }

    /// Another keeper starts, that knows only what is written.
    pub fn start_keeper(&mut self) {
        self.keeper.restart(self.db.written.iter().copied());
        self.reach_keeper();
    }

    /// There are new lines to the keeper.
    pub fn reach_keeper(&mut self) {
        self.keeper_is_down = false;
        for node in self.nodes.iter_mut().flatten() {
            while node.asks.try_recv().is_ok() {}
            node.sim.handle_control(Control::KeeperBack, self.now);
        }
    }

    /// The core of an area was gone for so long that the keeper has given it up.
    pub fn forget_core(&mut self, area: u8) {
        self.keeper.book.lost(&core_name(area));
    }

    pub fn node(&mut self, area: u8) -> &mut Node {
        self.nodes[usize::from(area)].as_mut().unwrap()
    }

    /// A new character with a client, standing somewhere.
    pub fn enter(&mut self, x: f32, z: f32) -> usize {
        let character = Uuid::new_v4();
        let position = Vec3::new(x, 0.0, z);
        self.db.insert(character, "meadow", position, 100);
        self.db.get(character).map = self.data.maps["world"].id;
        self.join(character)
    }

    /// Lets a character enter that is in the database, on the core of its place.
    pub fn join(&mut self, character: Uuid) -> usize {
        let at = self.db.get(character).position;
        let area = self.grid.index_at(at.x, at.z);
        let mut shared = self.shared.lock().unwrap();
        let epoch = shared
            .owners
            .get(&character)
            .map_or(1, |(_, epoch)| epoch + 1);
        shared.owners.insert(character, (area, epoch));
        drop(shared);
        let now = self.now;
        let (reply, mut answer) = oneshot::channel();
        let admit = Control::Admit {
            character,
            epoch,
            reply,
        };
        self.node(area).sim.handle_control(admit, now);
        self.collect_jobs();
        let begun = self.tick;
        for _ in 0..=self.job_delay.max(2 * self.keeper_delay) {
            self.answer_jobs();
            self.serve_keeper();
            self.tick += 1;
        }
        self.tick = begun;
        answer.try_recv().unwrap().unwrap();
        let session = format!("s{}", self.clients.len());
        let attach = FromLink::Attach {
            link: LINK,
            character,
            epoch,
            session: session.as_str().into(),
        };
        self.node(area).sim.handle_link(attach, now);
        self.clients.push(Client {
            character,
            session,
            area,
            switch: None,
            me: EntityId(0),
            seq: 0,
            walks: [0.0; 2],
            last_inputs: Vec::new(),
            acked: 0,
            position: at,
            seen: HashMap::new(),
            events: Vec::new(),
            owners: HashMap::new(),
            entered: 0,
            spawns: HashMap::new(),
            despawns: HashMap::new(),
            dropped: None,
            last_update: self.tick,
            step: self.data.game.player.move_speed / 20.0,
            longest_gap: 0,
            hand_overs: 0,
            gold: 0,
            items: HashMap::new(),
        });
        self.run(1);
        self.clients.len() - 1
    }

    pub fn party(&mut self, clients: &[usize]) {
        let party = Uuid::new_v4();
        let members = clients.iter().map(|c| (self.clients[*c].character, party));
        let parties: Parties = members.collect();
        let now = self.now;
        for node in self.nodes.iter_mut().flatten() {
            let all = PartyChange::All(parties.clone());
            node.sim.handle_control(Control::Parties(all), now);
        }
    }

    pub fn owner(&self, client: usize) -> (u8, i64) {
        self.shared.lock().unwrap().owners[&self.clients[client].character]
    }

    pub fn game(&mut self, client: usize, request: GameRequest) {
        let Client {
            character,
            session,
            area,
            ..
        } = &self.clients[client];
        let game = FromLink::Game {
            character: *character,
            session: session.as_str().into(),
            request,
        };
        let (area, now) = (*area, self.now);
        self.node(area).sim.handle_link(game, now);
    }

    pub fn link(&mut self, client: usize, message: impl FnOnce(Uuid, Arc<str>) -> FromLink) {
        let of = &self.clients[client];
        let message = message(of.character, of.session.as_str().into());
        let (area, now) = (of.area, self.now);
        self.node(area).sim.handle_link(message, now);
    }

    /// What players are told is what is written.
    pub fn assert_told(&mut self) {
        for client in self.clients.iter().filter(|c| c.dropped.is_none()) {
            let written = &self.db.get(client.character).possessions;
            assert_eq!(client.gold, u64::try_from(written.gold).unwrap());
            let items = written
                .items
                .iter()
                .map(|i| (i.id, (i.template, i.quantity)));
            assert_eq!(client.items, items.collect());
        }
    }

    pub fn walk(&mut self, client: usize, dir: [f32; 2]) {
        self.clients[client].walks = dir;
    }

    pub fn run(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.step();
        }
    }

    /// One tick of everything, the cores in another order every time.
    pub fn step(&mut self) {
        self.now += Duration::from_millis(50);
        self.tick += 1;
        self.shared.lock().unwrap().tick = self.tick;
        self.move_clients();
        let mut order: Vec<usize> = (0..self.nodes.len()).collect();
        fastrand::shuffle(&mut order);
        for area in order {
            let Some(node) = &mut self.nodes[area] else {
                continue;
            };
            let start = Instant::now();
            assert!(node.sim.tick(self.now));
            node.spent.push(start.elapsed());
        }
        self.collect_jobs();
        self.answer_jobs();
        self.serve_keeper();
        self.read_links();
        self.check_places();
    }

    fn move_clients(&mut self) {
        let (tick, now) = (self.tick, self.now);
        for client in &mut self.clients {
            if let Some((at, area, epoch)) = client.switch.filter(|(at, ..)| tick >= *at) {
                let _ = at;
                (client.area, client.switch) = (area, None);
                let attach = FromLink::AttachHandedOver {
                    link: LINK,
                    character: client.character,
                    epoch,
                    session: client.session.as_str().into(),
                };
                if let Some(node) = &mut self.nodes[usize::from(area)] {
                    node.sim.handle_link(attach, now);
                }
            }
            if client.walks == [0.0; 2] {
                continue;
            }
            client.seq += 1;
            client.last_inputs.push(MoveInput {
                seq: client.seq,
                dir: client.walks,
                yaw: client.walks[0].atan2(client.walks[1]),
            });
            // The client sends the last few with every datagram.
            let old = client.last_inputs.len().saturating_sub(3);
            client.last_inputs.drain(..old);
            let inputs = FromLink::Move {
                character: client.character,
                session: client.session.as_str().into(),
                inputs: client.last_inputs.clone(),
            };
            if let Some(node) = &mut self.nodes[usize::from(client.area)] {
                node.sim.handle_link(inputs, now);
            }
        }
    }

    fn collect_jobs(&mut self) {
        let due = self.tick + self.job_delay;
        for (area, node) in (0u8..).zip(&mut self.nodes) {
            let Some(node) = node else {
                continue;
            };
            while let Ok(job) = node.jobs.try_recv() {
                self.jobs.push((due, area, job));
            }
        }
    }

    fn answer_jobs(&mut self) {
        let tick = self.tick;
        let due: Vec<_> = self.jobs.extract_if(.., |(at, ..)| *at <= tick).collect();
        for (_, area, job) in due {
            let owners = self.shared.lock().unwrap().owners.clone();
            let owns = |character: &Uuid, epoch: i64| owners[character] == (area, epoch);
            let result = match job {
                Job::Save { stay, save } if !owns(&save.character, save.epoch) => {
                    self.refused += 1;
                    let result = Err(StoreError::NotOwner);
                    JobResult::Saved { stay, result }
                }
                Job::Owns { stay, epoch } => JobResult::Owns {
                    stay,
                    result: Ok(owns(&stay.character, epoch)),
                },
                job => self.db.execute(job),
            };
            let now = self.now;
            if let Some(node) = &mut self.nodes[usize::from(area)] {
                node.sim.handle_control(Control::Job(result), now);
            }
        }
    }

    /// Brings the keeper what it is told, and the cores what it says.
    fn serve_keeper(&mut self) {
        let tick = self.tick;
        for (area, node) in (0u8..).zip(&mut self.nodes) {
            let Some(node) = node else { continue };
            while let Ok(message) = node.asks.try_recv() {
                if !self.keeper_is_down {
                    let due = tick + self.keeper_delay;
                    self.to_keeper.push_back((due, area, message));
                }
            }
        }
        if self.keeper_is_down {
            return;
        }
        for (character, (area, epoch)) in &self.shared.lock().unwrap().owners {
            let core = core_name(*area);
            let owner = Owner {
                core,
                epoch: *epoch,
            };
            self.db.owners.insert(*character, owner);
        }
        let mut said = Vec::new();
        while let Some((_, area, message)) = self.to_keeper.pop_front_if(|(at, ..)| *at <= tick) {
            said.push((core_name(area), message));
        }
        let fails = self.database_is_down;
        for (core, reply) in self.keeper.serve(&mut self.db, said, self.now, fails) {
            let area = core.parse().unwrap();
            let due = tick + self.keeper_delay;
            self.from_keeper.push_back((due, area, reply));
        }
        while let Some((_, area, reply)) = self.from_keeper.pop_front_if(|(at, ..)| *at <= tick) {
            if let Some(node) = &mut self.nodes[usize::from(area)] {
                node.sim.handle_control(Control::Keeper(reply), self.now);
            }
        }
    }

    fn read_links(&mut self) {
        let tick = self.tick;
        for (area, node) in (0u8..).zip(&mut self.nodes) {
            let Some(node) = node else {
                continue;
            };
            while let Ok(message) = node.link.try_recv() {
                let message = message.unwrap().msg.unwrap();
                let session = match &message {
                    Msg::ToClient(m) => &m.session_id,
                    Msg::Move(m) => &m.session_id,
                    Msg::Dropped(m) => &m.session_id,
                    Msg::Transferred(m) => &m.session_id,
                    Msg::HandedOver(m) => &m.session_id,
                };
                let client = self.clients.iter_mut().find(|c| c.session == *session);
                let client = client.expect("a session of nobody");
                // After it has let go of somebody a core has nothing more to say.
                assert!(client.switch.is_none(), "{message:?} after HandedOver");
                assert_eq!(client.area, area, "{message:?}");
                match message {
                    Msg::ToClient(m) => client.hear(protocol::decode(&m.payload).unwrap()),
                    Msg::Move(m) => client.update(&protocol::decode(&m.payload).unwrap(), tick),
                    Msg::Dropped(d) => client.dropped = Some(d.reason()),
                    Msg::Transferred(t) => panic!("{t:?}"),
                    Msg::HandedOver(h) => {
                        assert_eq!(h.core_grpc_addr, h.area.to_string());
                        let to = h.area as u8;
                        client.switch = Some((tick + self.gateway_delay, to, h.owner_epoch));
                        client.hand_overs += 1;
                    }
                }
            }
        }
    }

    /// Nobody is ever in two places.
    fn check_places(&mut self) {
        for client in self.clients.iter().filter(|c| c.dropped.is_none()) {
            let nodes = self.nodes.iter().flatten();
            let here = nodes.filter(|n| n.sim.inventory(client.character).is_some());
            match here.count() {
                0 => *self.nowhere.entry(client.character).or_default() += 1,
                1 => {
                    self.nowhere.insert(client.character, 0);
                }
                n => panic!("{} is on {n} cores", client.character),
            }
        }
    }
}

impl Client {
    fn hear(&mut self, message: ServerMsg) {
        let event = match message {
            ServerMsg::Game(event) => event,
            ServerMsg::EnteredWorld(world) => {
                self.entered += 1;
                (self.me, self.position) = (world.you, world.position);
                self.gold = world.stats.gold;
                self.items.clear();
                self.has(&world.items);
                return;
            }
            ServerMsg::Owners(owners) => return self.owners.extend(owners),
            other => panic!("{other:?}"),
        };
        match &event {
            GameEvent::Spawn(spawn) => {
                assert_ne!(spawn.id, self.me);
                let one = (spawn.kind.clone(), spawn.position);
                let known = self.seen.insert(spawn.id, one);
                assert!(known.is_none(), "{:?} appears twice", spawn);
                *self.spawns.entry(spawn.id).or_default() += 1;
            }
            GameEvent::Despawn { id } => {
                assert!(self.seen.remove(id).is_some(), "{id:?} was not there");
                self.owners.remove(id);
                *self.despawns.entry(*id).or_default() += 1;
            }
            GameEvent::Stats(stats) => self.gold = stats.gold,
            GameEvent::InventoryChanged { upserts, removed } => {
                self.items.retain(|id, _| !removed.contains(id));
                self.has(upserts);
            }
            GameEvent::Respawned { id, position, .. } if *id == self.me => {
                self.position = *position;
            }
            _ => {}
        }
        self.events.push(event);
    }

    fn has(&mut self, items: &[ItemView]) {
        let items = items.iter().map(|i| (i.id, (i.template, i.quantity)));
        self.items.extend(items);
    }

    fn update(&mut self, update: &MoveUpdate, tick: u32) {
        let gap = tick - self.last_update;
        self.longest_gap = self.longest_gap.max(gap);
        self.last_update = tick;
        for moved in &update.entities {
            let known = self.seen.get_mut(&moved.id);
            known.expect("somebody moves who is not there").1 = moved.position;
        }
        let ack = update.ack.unwrap();
        assert!(ack.input_seq >= self.acked, "inputs begin again");
        let steps = ack.input_seq - self.acked;
        let went = collision::distance(ack.position, self.position);
        assert!(
            went <= steps as f32 * self.step + 0.01,
            "{went} m in {steps} steps"
        );
        self.acked = ack.input_seq;
        self.position = ack.position;
    }

    pub fn count(&self, which: impl Fn(&GameEvent) -> bool) -> usize {
        self.events.iter().filter(|e| which(e)).count()
    }

    /// The only thing of a kind that it sees.
    pub fn sees(&self, which: impl Fn(&EntityKind) -> bool) -> Option<EntityId> {
        let mut seen = self.seen.iter().filter(|(_, (kind, _))| which(kind));
        let found = seen.next().map(|(id, _)| *id);
        assert!(seen.next().is_none(), "there are several");
        found
    }

    pub fn monster(&self) -> Option<EntityId> {
        self.sees(|kind| matches!(kind, EntityKind::Monster { .. }))
    }

    pub fn loot(&self) -> Option<EntityId> {
        self.sees(|kind| matches!(kind, EntityKind::Loot { .. }))
    }
}

fn core_name(area: u8) -> Arc<str> {
    area.to_string().into()
}

fn open_link(node: &mut Node, now: Instant) {
    let (sender, receiver) = mpsc::channel(256 * 1024);
    let (open, closed) = oneshot::channel();
    (node.link, node._closed) = (receiver, closed);
    let opened = FromLink::Opened {
        link: LINK,
        sender,
        open,
    };
    node.sim.handle_link(opened, now);
}

fn node(
    data: &GameData,
    area: u8,
    port: Box<dyn BorderPort>,
    shared: SharedRef,
    tick_zero: u64,
) -> Node {
    let (jobs_out, jobs) = mpsc::unbounded_channel();
    let (releases_out, releases) = mpsc::unbounded_channel();
    let (transfers_out, transfers) = mpsc::unbounded_channel();
    let (keeper_out, asks) = mpsc::unbounded_channel();
    let outputs = Outputs {
        jobs: jobs_out,
        releases: releases_out,
        transfers: transfers_out,
        keeper: keeper_out,
    };
    let border = Line {
        area,
        inner: port,
        shared: shared.clone(),
        held: VecDeque::new(),
    };
    let world = WorldService {
        area,
        shared,
        asked: Vec::new(),
    };
    let start = AreaStart {
        area: Some(area),
        tick_zero_unix_ms: tick_zero,
        border: Some(Box::new(border)),
        hand_overs: Some(Box::new(world)),
    };
    let maps = [data.maps["world"].id];
    // Often enough to be in the way of those who cross a border.
    let timings = Timings {
        save_interval: Duration::from_secs(5),
        ..super::timings()
    };
    let sim = Sim::new(start, data, &maps, timings, outputs).unwrap();
    Node {
        sim,
        jobs,
        asks,
        _releases: releases,
        _transfers: transfers,
        link: mpsc::channel(1).1,
        _closed: oneshot::channel().1,
        spent: Vec::new(),
    }
}
