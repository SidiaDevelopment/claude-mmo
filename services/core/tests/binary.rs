//! The real `core` binary as its own process: health check, `stats`, and
//! stopping it with the signal an operator or Docker would send.

mod common;

use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use common::*;
use protocol::Vec3;
use rpc::core::core_control_client::CoreControlClient;
use rpc::core::{AdmitCharacterRequest, DropReason};
use sqlx::PgPool;
use svc_common::AttachSecret;
use tokio::net::TcpListener;

/// Gives a process a console of its own (without a window), so that Ctrl+C
/// reaches only that process.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// `DATABASE_URL` with the name of this test's own database.
fn database_url(pool: &PgPool) -> String {
    let url = std::env::var("DATABASE_URL").unwrap();
    let database = pool.connect_options().get_database().unwrap().to_owned();
    let (server, _) = url.rsplit_once('/').unwrap();
    format!("{server}/{database}")
}

fn core(database_url: &str, address: &str, world_url: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_core"));
    command
        .env("CORE_ID", CORE_ID)
        .env("CORE_MAPS", "meadow")
        .env("CORE_GRPC_ADDR", address)
        .env("CORE_ADVERTISE_URL", format!("http://{address}"))
        .env("WORLD_GRPC_URL", world_url)
        .env("DATABASE_URL", database_url)
        .env("INTERNAL_SECRET", SECRET)
        .env("MMO_DATA_DIR", data_dir())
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
    let database = database_url(&pool);
    let command = |args: &[&str]| -> Command {
        let mut command = core(&database, &address.to_string(), &world_url);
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
    let request = AdmitCharacterRequest {
        character_id: character.to_string(),
        owner_epoch: 1,
        account_id: String::new(),
    };
    CoreControlClient::with_interceptor(channel, AttachSecret::new(SECRET).unwrap())
        .admit_character(request)
        .await
        .unwrap();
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
    assert_eq!(*world.releases.lock().unwrap(), [(character, 1)]);
}
