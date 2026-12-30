//! Starts a complete core and stops it in the right order.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use gamedata::GameData;
use rpc::core::border_link_server::BorderLinkServer;
use rpc::core::core_control_server::CoreControlServer;
use rpc::core::core_link_server::CoreLinkServer;
use rpc::world::RegisterCoreRequest;
use svc_common::{tonic_health, RequireSecret};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot, watch};
use tonic::transport::server::TcpIncoming;
use tonic::transport::Server;
use uuid::Uuid;

use crate::area::AreaStart;
use crate::border_link::{self, Identity, Peers};
use crate::config::{areas_of, Config, Timings};
use crate::grpc::control::ControlService;
use crate::grpc::link::LinkService;
use crate::sim::{runner, Control, Outputs, Sim};
use crate::stats::Stats;
use crate::store::Store;
use crate::world::PeerWatch;
use crate::{keeper, persistence, reload, social, world};

/// Messages from all links waiting for the next tick. When it is full the
/// link tasks wait, which slows the gateways down.
const LINK_COMMANDS: usize = 16 * 1024;

/// After the characters are saved: time to report releases, and time for
/// the last messages to reach the gateways.
const RELEASE_LIMIT: Duration = Duration::from_secs(5);
const CLOSE_LIMIT: Duration = Duration::from_secs(3);

/// Runs a core until `shutdown` resolves and every character is saved.
pub async fn run(
    config: Config,
    timings: Timings,
    store: Arc<dyn Store>,
    listener: TcpListener,
    shutdown: impl Future<Output = ()>,
) -> anyhow::Result<()> {
    let mut data = GameData::load(&config.data_dir).context("loading the game data")?;
    if let Some(seconds) = config.logout_seconds {
        data.game.logout.seconds = seconds;
    }
    let maps = config.map_ids(&data)?;
    let stats = Arc::new(Stats::new(&config.core_id));
    let world = world::connect(&config.world_url, &config.secret)?;
    let social = social::connect(&config.social_url, &config.secret)?;
    let keeper = keeper::connect(&config.keeper_url, &config.secret)?;

    let (control, control_receiver) = mpsc::unbounded_channel();
    let (link_commands, link_receiver) = mpsc::channel(LINK_COMMANDS);
    let (jobs, job_receiver) = mpsc::unbounded_channel();
    let (releases, release_receiver) = mpsc::unbounded_channel();
    let (transfers, transfer_receiver) = mpsc::unbounded_channel();
    let (to_keeper, keeper_receiver) = mpsc::unbounded_channel();

    let boot_id = Uuid::new_v4().to_string();
    let mut shutdown = std::pin::pin!(shutdown);
    let mut lines = None;
    let mut peer_watch = None;
    let start = match (config.area, &maps[..]) {
        (Some(area), [map]) => {
            // The other cores count their ticks from the same moment, so there is
            // no simulation before it is known.
            let tick_zero_unix_ms = tokio::select! {
                clock = world::shared_clock(world.clone()) => clock,
                () = &mut shutdown => return Ok(()),
            };
            let areas = areas_of(&data, *map);
            let (peers, known_peers) = watch::channel(Peers::new());
            let identity = Identity {
                core_id: config.core_id.clone(),
                boot_id: boot_id.clone(),
                map: *map,
                area,
                areas,
            };
            let border = border_link::start(identity, &config.secret, known_peers.clone())?;
            lines = Some((border.lines, border.service));
            peer_watch = Some(PeerWatch {
                peers,
                expected: usize::from(areas) - 1,
            });
            let hand_overs = world::hand_overs(
                world.clone(),
                config.core_id.clone(),
                timings.hand_over_timeout,
                known_peers,
            );
            AreaStart {
                area: Some(area),
                tick_zero_unix_ms,
                border: Some(Box::new(border.port)),
                hand_overs: Some(Box::new(hand_overs)),
            }
        }
        _ => AreaStart::whole_maps(),
    };
    let (lines, border_service) = lines.unzip();

    let sim = Sim::new(
        start,
        &data,
        &maps,
        timings.clone(),
        Outputs {
            jobs,
            releases,
            transfers,
            keeper: to_keeper,
        },
    )?;
    tokio::spawn(persistence::run(
        job_receiver,
        control.clone(),
        store,
        stats.clone(),
    ));
    // Ends with the simulation, after its last messages are out.
    let keeper_line = tokio::spawn(keeper::keep_line(
        keeper,
        config.core_id.clone(),
        keeper_receiver,
        control.clone(),
    ));
    tokio::spawn(world::transfer_characters(
        world.clone(),
        config.core_id.clone(),
        timings.transfer_timeout,
        transfer_receiver,
        control.clone(),
    ));
    let mut sim_finished = runner::start(sim, control_receiver, link_receiver, stats.clone())?;

    let story_watch = config.story_reload.then(|| {
        let watcher = reload::Watcher::new(&config.data_dir, &data);
        tokio::spawn(reload::watch(watcher, control.clone()))
    });

    // Serve before registering: world may send characters right away.
    let (health, health_service) = tonic_health::server::health_reporter();
    let secret = RequireSecret::new(&config.secret);
    let control_service = ControlService {
        sim: control.clone(),
        stats: stats.clone(),
        evict_timeout: timings.evict_timeout,
    };
    let (stop_serving, serving_stopped) = oneshot::channel::<()>();
    let address = listener.local_addr()?;
    let mut server = tokio::spawn(
        Server::builder()
            // Notices gateways that vanished without closing the connection.
            .http2_keepalive_interval(Some(Duration::from_secs(5)))
            .http2_keepalive_timeout(Some(Duration::from_secs(5)))
            .add_service(health_service)
            .add_service(CoreControlServer::with_interceptor(
                control_service,
                secret.clone(),
            ))
            .add_service(CoreLinkServer::with_interceptor(
                LinkService::new(link_commands, config.area, &config.core_id),
                secret.clone(),
            ))
            .add_optional_service(
                border_service.map(|service| BorderLinkServer::with_interceptor(service, secret)),
            )
            .serve_with_incoming_shutdown(
                TcpIncoming::from(listener).with_nodelay(Some(true)),
                async {
                    let _ = serving_stopped.await;
                },
            ),
    );
    let registration = RegisterCoreRequest {
        core_id: config.core_id.clone(),
        boot_id,
        grpc_addr: config.advertise_url.clone(),
        map_ids: maps.iter().map(|map| (*map).into()).collect(),
        area: config.area.map(u32::from),
    };
    let heartbeat = tokio::spawn(world::keep_registered(
        world.clone(),
        registration,
        stats,
        timings.heartbeat_interval,
        peer_watch,
    ));
    let party_watch = tokio::spawn(social::watch_parties(
        social,
        config.core_id.clone(),
        control.clone(),
    ));
    let release_reports = tokio::spawn(world::report_releases(
        world,
        config.core_id.clone(),
        release_receiver,
    ));
    tracing::info!(core = %config.core_id, maps = ?config.maps, area = ?config.area, %address, "core started");

    tokio::select! {
        () = &mut shutdown => {}
        // Neither ends by itself. If one does, exit and let the supervisor
        // restart the process; without them the core is useless.
        _ = &mut sim_finished => anyhow::bail!("the simulation stopped unexpectedly"),
        result = &mut server => {
            let _ = control.send(Control::Shutdown);
            let _ = sim_finished.await;
            anyhow::bail!("the gRPC server stopped unexpectedly: {result:?}");
        }
    }

    tracing::info!("stopping");
    health
        .set_service_status("", tonic_health::ServingStatus::NotServing)
        .await;
    let _ = control.send(Control::Shutdown);
    // Bounded by `shutdown_save_limit`. Heartbeats go on meanwhile, so world
    // does not declare this core dead and take the characters away.
    let result = sim_finished
        .await
        .context("the simulation died while saving the characters");
    if tokio::time::timeout(RELEASE_LIMIT, release_reports)
        .await
        .is_err()
    {
        tracing::warn!("world was not told about all released characters");
    }
    if tokio::time::timeout(CLOSE_LIMIT, keeper_line)
        .await
        .is_err()
    {
        tracing::warn!("the line to the keeper does not end");
    }
    heartbeat.abort();
    party_watch.abort();
    if let Some(watch) = story_watch {
        watch.abort();
    }
    if let Some(lines) = lines {
        lines.close();
    }
    let _ = stop_serving.send(());
    if tokio::time::timeout(CLOSE_LIMIT, &mut server)
        .await
        .is_err()
    {
        server.abort();
    }
    tracing::info!("stopped");
    result
}
