//! The real `core` binary as its own process: health check, `stats`, and
//! stopping it with the signal an operator or Docker would send.

mod common;

use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use common::*;
use protocol::{GameEvent, GameRequest, LogoutEvent, Vec3};
use rpc::core::core_control_client::CoreControlClient;
use rpc::core::{AdmitCharacterRequest, DropReason};
use sqlx::PgPool;
use svc_common::AttachSecret;
use tokio::net::TcpListener;
use uuid::Uuid;

/// Gives a process a console of its own (without a window), so that Ctrl+C
/// reaches only that process.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn core(database_url: &str, address: &str, world_url: &str, keeper_url: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_core"));
    command
        .env("CORE_ID", CORE_ID)
        .env("CORE_MAPS", "meadow")
        .env("CORE_GRPC_ADDR", address)
        .env("CORE_ADVERTISE_URL", format!("http://{address}"))
        .env("WORLD_GRPC_URL", world_url)
        .env("KEEPER_GRPC_URL", keeper_url)
        .env("DATABASE_URL", database_url)
        .env("INTERNAL_SECRET", SECRET)
        .env("MMO_DATA_DIR", real_data_dir())
        .env("LOGOUT_SECONDS", "1")
        .env("LOG_LEVEL", "info");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Console functions for the PowerShell helpers below (`unsafe` is forbidden
/// here, so the test cannot call them itself).
#[cfg(windows)]
const CONSOLE: &str = "$ErrorActionPreference = 'Stop'
    $k = Add-Type -PassThru -Name K -Namespace W -MemberDefinition '
        [DllImport(\"kernel32.dll\")] public static extern bool FreeConsole();
        [DllImport(\"kernel32.dll\")] public static extern bool AttachConsole(uint p);
        [DllImport(\"kernel32.dll\")] public static extern bool SetConsoleCtrlHandler(System.IntPtr h, bool a);
        [DllImport(\"kernel32.dll\")] public static extern bool GenerateConsoleCtrlEvent(uint e, uint g);'
    ";

#[cfg(windows)]
fn powershell(script: &str) -> Command {
    let mut command = Command::new("powershell");
    command
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!("{CONSOLE}{script}"));
    command
}

/// Starts the core as a service. On Windows a process inherits whether
/// Ctrl+C is ignored, and Git Bash starts its children that way. The core is
/// therefore started by a helper that switches Ctrl+C on for the core, off
/// for itself, and passes on the core's exit code.
fn start(mut core: Command) -> Child {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut helper = powershell(
            "[void]$k::SetConsoleCtrlHandler([System.IntPtr]::Zero, $false)
             $p = Start-Process -FilePath $env:CORE_BINARY -NoNewWindow -PassThru
             $handle = $p.Handle
             [void]$k::SetConsoleCtrlHandler([System.IntPtr]::Zero, $true)
             $p.WaitForExit()
             exit $p.ExitCode",
        );
        helper.env("CORE_BINARY", core.get_program());
        helper.envs(core.get_envs().filter_map(|(k, v)| Some((k, v?))));
        helper.creation_flags(CREATE_NO_WINDOW);
        core = helper;
    }
    core.stdout(Stdio::piped()).spawn().unwrap()
}

/// SIGTERM, or Ctrl+C on Windows, which has no SIGTERM. Only a process that
/// shares the console can send Ctrl+C, hence the helper.
fn ask_to_stop(process: &Child) {
    let id = process.id();
    #[cfg(windows)]
    let status = powershell(&format!(
        "[void]$k::FreeConsole()
         if (-not $k::AttachConsole({id})) {{ exit 1 }}
         [void]$k::SetConsoleCtrlHandler([System.IntPtr]::Zero, $true)
         if (-not $k::GenerateConsoleCtrlEvent(0, 0)) {{ exit 2 }}"
    ))
    .status();
    #[cfg(not(windows))]
    let status = Command::new("kill")
        .args(["-TERM", &id.to_string()])
        .status();
    assert!(status.unwrap().success(), "could not send the stop signal");
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_binary_serves_and_stops_cleanly(pool: PgPool) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let world_url = format!("http://{}", listener.local_addr().unwrap());
    let world = start_world(listener).await;
    let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = free.local_addr().unwrap();
    drop(free);
    let database = database_url(&pool).0;
    let keeper = keeper::of(&pool).await;
    let command = |args: &[&str]| -> Command {
        let mut command = core(&database, &address.to_string(), &world_url, &keeper);
        command.args(args);
        command
    };
    let run = |args: &[&str]| -> Output { command(args).output().unwrap() };

    assert_eq!(
        run(&["healthcheck"]).status.code(),
        Some(1),
        "nothing is running yet"
    );
    let mut process = start(command(&[]));
    eventually("health", async || {
        run(&["healthcheck"]).status.code() == Some(0)
    })
    .await;
    eventually("registration", async || {
        !world.registrations.lock().unwrap().is_empty()
    })
    .await;

    let start = Vec3::new(20.0, 0.0, -20.0);
    let character = create_character(&pool, "Alice", start, 1).await;
    let channel = svc_common::lazy_channel(&format!("http://{address}")).unwrap();
    let request = |character: Uuid| AdmitCharacterRequest {
        character_id: character.to_string(),
        owner_epoch: 1,
        account_id: String::new(),
    };
    let mut control =
        CoreControlClient::with_interceptor(channel, AttachSecret::new(SECRET).unwrap());
    control.admit_character(request(character)).await.unwrap();
    let mut gateway = Gateway::connect(address).await;
    gateway.attach(character, 1, "Alice").await;
    gateway.entered("Alice").await;
    gateway
        .send_move(character, "Alice", vec![input(1, [1.0, 0.0])])
        .await;
    let position = gateway.ack("Alice", 1).await.ack.unwrap().position;

    let stats = run(&["stats"]);
    let line = String::from_utf8(stats.stdout).unwrap();
    println!("core stats: {line}");
    assert!(stats.status.success() && line.trim_end().lines().count() == 1);
    let stats: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        (&stats["core_id"], &stats["players"]),
        (&CORE_ID.into(), &1.into())
    );
    assert!(
        stats["ticks"].as_u64().unwrap() > 0 && stats["memory_rss_bytes"].as_u64().unwrap() > 0
    );

    // LOGOUT_SECONDS replaces the 10 seconds of the game data.
    let bob = create_character(&pool, "Bob", start, 1).await;
    control.admit_character(request(bob)).await.unwrap();
    gateway.attach(bob, 1, "Bob").await;
    gateway.entered("Bob").await;
    gateway.request(bob, "Bob", GameRequest::Logout).await;
    let answer = |e| match e {
        GameEvent::Logout(event) => Some(event),
        _ => None,
    };
    let answer = gateway.game("the countdown", "Bob", answer).await;
    assert_eq!(answer, LogoutEvent::Started { seconds: 1 });
    assert_eq!(gateway.dropped("Bob").await, DropReason::LoggedOut);
    eventually("release", async || {
        *world.releases.lock().unwrap() == [(bob, 1)]
    })
    .await;

    ask_to_stop(&process);
    assert_eq!(gateway.dropped("Alice").await, DropReason::Shutdown);
    let deadline = Instant::now() + WAIT;
    let status = loop {
        if let Some(status) = process.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            let _ = process.kill();
            panic!("the core did not exit");
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    println!(
        "{}",
        String::from_utf8_lossy(&process.wait_with_output().unwrap().stdout)
    );
    assert!(status.success(), "{status:?}");
    assert_eq!(saved(&pool, character).await, (position, true));
    assert_eq!(*world.releases.lock().unwrap(), [(bob, 1), (character, 1)]);
}

/// The whole back end as an operator starts it: two cores with one map each
/// and the real world service, with the data of the game.
#[sqlx::test(migrations = "../../migrations")]
#[ignore = "needs the world binary beside the core's: cargo build -p world-service"]
async fn two_core_processes_and_a_real_world(pool: PgPool) {
    use rpc::world::world_sessions_client::WorldSessionsClient;
    use rpc::world::{EnterWorldRequest, OpenSessionRequest};

    let mut addresses = Vec::new();
    for _ in 0..3 {
        let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
        addresses.push(free.local_addr().unwrap());
    }
    let database = database_url(&pool).0;
    let world_url = format!("http://{}", addresses[0]);
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_core"))
        .with_file_name(format!("world{}", std::env::consts::EXE_SUFFIX));
    let mut world = Command::new(binary)
        .env("WORLD_GRPC_ADDR", addresses[0].to_string())
        .env("DATABASE_URL", &database)
        .env("INTERNAL_SECRET", SECRET)
        .env("MMO_DATA_DIR", real_data_dir())
        .env("LOG_LEVEL", "info")
        .stdout(Stdio::null())
        .spawn()
        .expect("the world binary");
    let keeper = keeper::of(&pool).await;
    let command = |n: usize| -> Command {
        let mut command = core(&database, &addresses[n].to_string(), &world_url, &keeper);
        command
            .env("CORE_ID", format!("core-{n}"))
            .env("CORE_MAPS", ["", "town", "meadow"][n]);
        command
    };
    let mut cores = [start(command(1)), start(command(2))];
    for n in [1, 2] {
        eventually("health", async || {
            let output = command(n).arg("healthcheck").output().unwrap();
            output.status.code() == Some(0)
        })
        .await;
    }

    // Beside the portal of the town.
    let character = create_character(&pool, "Alice", Vec3::new(0.0, 0.0, -31.0), 1).await;
    sqlx::query("UPDATE characters SET map_id = 1, owner_core = NULL")
        .execute(&pool)
        .await
        .unwrap();
    let account: uuid::Uuid = sqlx::query_scalar("SELECT account_id FROM characters")
        .fetch_one(&pool)
        .await
        .unwrap();
    let channel = svc_common::lazy_channel(&world_url).unwrap();
    let mut sessions =
        WorldSessionsClient::with_interceptor(channel, AttachSecret::new(SECRET).unwrap());
    let session = uuid::Uuid::new_v4().to_string();
    sessions
        .open_session(OpenSessionRequest {
            gateway_id: "gateway-test".into(),
            session_id: session.clone(),
            account_id: account.to_string(),
        })
        .await
        .unwrap();
    let enter = EnterWorldRequest {
        account_id: account.to_string(),
        session_id: session.clone(),
        character_id: character.to_string(),
    };
    let mut place = None;
    eventually("the town to be hosted", async || {
        place = sessions.enter_world(enter.clone()).await.ok();
        place.is_some()
    })
    .await;
    let place = place.unwrap().into_inner();
    assert_eq!(
        (place.core_id.as_str(), map_key_of(place.map_id).as_str()),
        ("core-1", "town")
    );
    let mut town = Gateway::connect(addresses[1]).await;
    town.attach(character, place.owner_epoch, &session).await;
    town.entered(&session).await;
    let steps = (1..=4).map(|seq| input(seq, [0.0, -1.0])).collect();
    town.send_move(character, &session, steps).await;
    let to = town.transferred(&session).await;
    assert_eq!(map_key_of(to.map_id), "meadow");
    let mut meadow = Gateway::connect(addresses[2]).await;
    meadow.attach(character, to.owner_epoch, &session).await;
    let entered = meadow.entered(&session).await;
    assert_eq!(
        (map_key(entered.map).as_str(), entered.position),
        ("meadow", Vec3::new(0.0, 0.0, 8.0))
    );
    let step = vec![input(entered.next_input_seq, [1.0, 0.0])];
    meadow.send_move(character, &session, step).await;
    let ack = meadow.ack(&session, entered.next_input_seq).await;
    let position = ack.ack.unwrap().position;

    for process in &cores {
        ask_to_stop(process);
    }
    assert_eq!(meadow.dropped(&session).await, DropReason::Shutdown);
    for process in &mut cores {
        let deadline = Instant::now() + WAIT;
        let status = loop {
            if let Some(status) = process.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < deadline, "a core did not exit");
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert!(status.success(), "{status:?}");
    }
    let (map, owner): (String, Option<String>) =
        sqlx::query_as("SELECT map_id, owner_core FROM characters")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        (map.as_str(), owner),
        ("meadow", None),
        "saved and released"
    );
    assert_eq!(saved(&pool, character).await, (position, true));
    let _ = world.kill();
    let _ = world.wait();
}
