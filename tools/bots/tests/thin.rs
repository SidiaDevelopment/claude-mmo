//! Runs the real `bots` binary against a fake backend that plays just enough
//! of login, gateway, world and core for `bots thin`. It shows that the
//! scenario passes when it should and, just as important, fails when it
//! should. It says nothing about the real backend.

#[path = "../../../crates/netclient/tests/support/mod.rs"]
mod support;

use std::collections::HashMap;
use std::process::{Output, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use protocol::*;
use support::{certs_dir, FakeGateway, FakeLogin, FakePeer, ServerCert};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use uuid::Uuid;

const SPEED: f32 = 6.0; // data/game.toml

#[derive(Debug, Clone, Copy, PartialEq)]
enum Fault {
    None,
    RefuseLogin,
    RejectTicket,
    HidePlayers,
    IgnoreMovement,
    TooFast,
    HideMovement,
    KickInWorld,
}

#[derive(Default)]
struct World {
    players: HashMap<EntityId, Player>,
    next_id: u32,
    tick: u32,
}

struct Player {
    name: String,
    position: Vec3,
    applied: u32,
    moved: bool,
    out: mpsc::UnboundedSender<ServerMsg>,
    conn: quinn::Connection,
}

fn lock(world: &Mutex<World>) -> MutexGuard<'_, World> {
    world.lock().unwrap()
}

fn spawn_of(id: EntityId, player: &Player) -> ServerMsg {
    let kind = EntityKind::Player {
        name: player.name.clone(),
        hp: 100,
        max_hp: 100,
        dead: false,
        weapon: None,
        level: 1,
    };
    ServerMsg::Game(GameEvent::Spawn(EntitySpawn {
        id,
        position: player.position,
        yaw: 0.0,
        kind,
    }))
}

struct Backend {
    login: FakeLogin,
    gateway: FakeGateway,
}

async fn backend(fault: Fault) -> Backend {
    let world = Arc::new(Mutex::new(World::default()));
    let ticking = Arc::downgrade(&world);
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval(Duration::from_millis(50));
        while let Some(world) = ticking.upgrade() {
            tick(&mut lock(&world), fault);
            drop(world);
            ticks.tick().await;
        }
    });
    let gateway = FakeGateway::start(ServerCert::dev(), move |peer| {
        play(peer, world.clone(), fault)
    })
    .await;
    let address = gateway.address();
    let accounts = Mutex::new(HashMap::new());
    let login = FakeLogin::start(ServerCert::dev(), move |path, body| {
        let field = |name: &str| body[name].as_str().unwrap().to_owned();
        let (name, password) = (field("username"), field("password"));
        assert!(is_valid_name(&name), "{name:?}");
        let mut accounts = accounts.lock().unwrap();
        match path {
            "/v1/register" => {
                assert!(accounts.insert(name, password).is_none());
                (201, "{}".into())
            }
            "/v1/login" if fault != Fault::RefuseLogin && accounts.get(&name) == Some(&password) => {
                let answer = serde_json::json!({ "ticket": name, "gateway_addr": address, "expires_in_secs": 30 });
                (200, answer.to_string())
            }
            _ => (401, r#"{"error":"invalid_credentials"}"#.into()),
        }
    })
    .await;
    Backend { login, gateway }
}

fn tick(world: &mut World, fault: Fault) {
    world.tick += 1;
    let moved: Vec<EntityMove> = world
        .players
        .iter_mut()
        .filter_map(|(id, p)| {
            std::mem::take(&mut p.moved).then_some(EntityMove {
                id: *id,
                position: p.position,
                yaw: 0.0,
            })
        })
        .collect();
    for (id, player) in &world.players {
        let ack = Some(MoveAck {
            input_seq: player.applied,
            position: player.position,
        });
        let hidden = fault == Fault::HideMovement;
        let entities = moved
            .iter()
            .filter(|m| m.id != *id && !hidden)
            .copied()
            .collect();
        let update = ServerDatagram::Move(MoveUpdate {
            tick: world.tick,
            ack,
            entities,
        });
        let _ = player.conn.send_datagram(encode(&update).unwrap().into());
    }
}

/// One client connection.
async fn play(mut peer: FakePeer, world: Arc<Mutex<World>>, fault: Fault) {
    if fault == Fault::RejectTicket {
        peer.read().await;
        peer.write(&ServerMsg::HelloRejected {
            reason: HelloReject::BadTicket,
        })
        .await;
        return peer.close(1, "rejected").await;
    }
    let name = peer.accept_hello().await; // The ticket is the account name.
    let conn = peer.conn.clone();
    let (out, mut outgoing) = mpsc::unbounded_channel::<ServerMsg>();
    let mut me = None;
    // As if a fight was just over: the first attempt to leave is refused.
    let mut in_combat = true;
    let mut leave_at = None;
    loop {
        let countdown = leave_at.unwrap_or_else(tokio::time::Instant::now);
        // `read` keeps partial input inside `peer`, so it may be cancelled.
        let msg = tokio::select! {
            msg = peer.read() => msg,
            Some(msg) = outgoing.recv() => {
                peer.write(&msg).await;
                continue;
            }
            () = tokio::time::sleep_until(countdown), if leave_at.is_some() => {
                leave_at = None;
                leave(&mut lock(&world), me.take());
                peer.write(&ServerMsg::LeftWorld {
                    reason: LeaveReason::Requested,
                })
                .await;
                continue;
            }
            Ok(bytes) = conn.read_datagram() => {
                assert!(bytes.len() <= MAX_CLIENT_DATAGRAM);
                let ClientDatagram::Move(moves) = decode(&bytes).unwrap();
                assert!(moves.inputs.len() <= MAX_INPUTS_PER_DATAGRAM);
                let mut world = lock(&world);
                if let Some(player) = me.and_then(|id| world.players.get_mut(&id)) {
                    apply(player, &moves, fault);
                }
                continue;
            }
        };
        match msg {
            Some(ClientMsg::CreateCharacter { name }) => {
                let character = CharacterSummary {
                    id: Uuid::new_v4(),
                    name,
                    map: "meadow".into(),
                };
                peer.write(&ServerMsg::CharacterCreated { character }).await;
            }
            Some(ClientMsg::EnterWorld { character_id }) => {
                if fault == Fault::KickInWorld {
                    peer.write(&ServerMsg::Kicked {
                        reason: KickReason::ServerShutdown,
                    })
                    .await;
                    return peer.close(0, "shutdown").await;
                }
                let id = enter(
                    &mut lock(&world),
                    &name,
                    character_id,
                    out.clone(),
                    peer.conn.clone(),
                    fault,
                );
                me = Some(id);
            }
            Some(ClientMsg::LeaveWorld) => {
                let told = if std::mem::take(&mut in_combat) {
                    LogoutEvent::InCombat { seconds_left: 1 }
                } else {
                    leave_at =
                        Some(tokio::time::Instant::now() + std::time::Duration::from_secs(1));
                    LogoutEvent::Started { seconds: 1 }
                };
                peer.write(&ServerMsg::Game(GameEvent::Logout(told))).await;
            }
            Some(ClientMsg::Game(GameRequest::StopAttack)) => {}
            Some(other) => panic!("unexpected {other:?}"),
            None => return leave(&mut lock(&world), me.take()),
        }
    }
}

fn enter(
    world: &mut World,
    name: &str,
    character_id: Uuid,
    out: mpsc::UnboundedSender<ServerMsg>,
    conn: quinn::Connection,
    fault: Fault,
) -> EntityId {
    world.next_id += 1;
    let id = EntityId(world.next_id);
    let position = Vec3::new(world.next_id as f32, 0.0, 0.0);
    let entered = EnteredWorld {
        character_id,
        map: "meadow".into(),
        you: id,
        position,
        yaw: 0.0,
        stats: SelfStats {
            hp: 100,
            max_hp: 100,
            mana: 50,
            max_mana: 50,
            attack: 5,
            defense: 0,
            level: 1,
            xp: 0,
            xp_next: 100,
            gold: 0,
        },
        dead: false,
        items: vec![],
        next_input_seq: 1,
        world_time_at_tick_zero: 1.8e9,
    };
    out.send(ServerMsg::EnteredWorld(Box::new(entered)))
        .unwrap();
    let player = Player {
        name: name.into(),
        position,
        applied: 0,
        moved: false,
        out,
        conn,
    };
    if fault != Fault::HidePlayers {
        for (other_id, other) in &world.players {
            player.out.send(spawn_of(*other_id, other)).unwrap();
            let _ = other.out.send(spawn_of(id, &player));
        }
    }
    world.players.insert(id, player);
    id
}

fn leave(world: &mut World, id: Option<EntityId>) {
    let Some(id) = id else { return };
    world.players.remove(&id);
    for other in world.players.values() {
        let _ = other.out.send(ServerMsg::Game(GameEvent::Despawn { id }));
    }
}

fn apply(player: &mut Player, moves: &MoveInputs, fault: Fault) {
    if fault == Fault::IgnoreMovement {
        return;
    }
    let step = SPEED * TICK_DT * if fault == Fault::TooFast { 1.5 } else { 1.0 };
    for input in &moves.inputs {
        if input.seq > player.applied {
            player.applied = input.seq;
            player.position.x += input.dir[0] * step;
            player.position.z += input.dir[1] * step;
            player.moved |= input.dir != [0.0, 0.0];
        }
    }
}

// ---------------------------------------------------------------- tests ---

fn bots() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_bots"));
    command
        .current_dir(certs_dir().join(".."))
        .kill_on_drop(true);
    command
}

async fn thin(backend: &Backend, more: &[&str]) -> (Output, String) {
    let run = bots()
        .args(["thin", "--login-url", &backend.login.url()])
        .args(more)
        .output();
    let output = tokio::time::timeout(Duration::from_secs(50), run)
        .await
        .expect("bots thin hangs")
        .unwrap();
    let text =
        String::from_utf8_lossy(&[&output.stdout[..], &output.stderr[..]].concat()).into_owned();
    println!("{text}");
    (output, text)
}

#[tokio::test(flavor = "multi_thread")]
async fn passes_against_a_working_backend() {
    let backend = backend(Fault::None).await;
    let (output, text) = thin(&backend, &[]).await;
    assert!(output.status.success(), "{text}");
    assert!(
        text.contains("walked 6.00 m of 6.00 m")
            && text.contains("saw it move 6.00 m")
            && text.trim_end().ends_with("OK"),
        "{text}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn passes_through_netsim_with_latency_and_loss() {
    let backend = backend(Fault::None).await;
    let upstream = backend.gateway.addr.to_string();
    let mut netsim = bots()
        .args(["netsim", "--listen", "127.0.0.1:0", "--upstream", &upstream])
        .args([
            "--delay-ms",
            "50",
            "--jitter-ms",
            "10",
            "--loss",
            "0.02",
            "--report-secs",
            "1",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(netsim.stdout.take().unwrap()).lines();
    let first = lines.next_line().await.unwrap().unwrap();
    let relay = first.split_whitespace().nth(1).unwrap().to_owned();

    let (output, text) = thin(&backend, &["--gateway", &relay]).await;
    assert!(output.status.success(), "{text}");
    let rtt = text
        .split("to the gateway ")
        .nth(1)
        .and_then(|rest| rest.split(' ').next());
    let rtt: u32 = rtt.unwrap().parse().unwrap();
    assert!(
        (90..160).contains(&rtt),
        "round trip {rtt} ms instead of about 100"
    );

    let mut last = String::new();
    while let Ok(Ok(Some(line))) =
        tokio::time::timeout(Duration::from_millis(1500), lines.next_line()).await
    {
        println!("{line}");
        last = line;
        if last.starts_with("clients 2 ") {
            break;
        }
    }
    assert!(
        last.starts_with("clients 2 ") && !last.contains("FAILED"),
        "{last:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn fails_with_a_clear_message_when_something_is_wrong() {
    for (fault, message) in [
        (Fault::RefuseLogin, "wrong user name or password"),
        (Fault::RejectTicket, "BadTicket"),
        (Fault::KickInWorld, "ServerShutdown"),
        (Fault::TooFast, "more than the possible"),
        (Fault::HidePlayers, "in vain for the other bot to appear"),
        (Fault::HideMovement, "in vain for the walker's movement"),
        (
            Fault::IgnoreMovement,
            "acknowledged movement input 0 but not 20",
        ),
    ] {
        let backend = backend(fault).await;
        let (output, text) = thin(&backend, &[]).await;
        assert_eq!(output.status.code(), Some(1), "{fault:?}: {text}");
        assert!(
            text.contains("FAILED: ") && text.contains(message),
            "{fault:?}: {text}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn fails_without_a_backend_or_ca() {
    let free = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    for (args, message) in [
        (
            vec!["thin", "--login-url", &format!("https://{free}")],
            "cannot reach the login server",
        ),
        (vec!["thin", "--ca", "missing.pem"], "missing.pem"),
        (
            vec!["netsim", "--loss", "2"],
            "loss must be between 0 and 1",
        ),
    ] {
        let output = bots().args(&args).output().await.unwrap();
        let text = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.code(), Some(1), "{args:?}: {text}");
        assert!(text.contains(message), "{args:?}: {text}");
    }
}
