//! Learning about parties from a (fake) social service over real gRPC.

mod common;

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use core_service::sim::Control;
use core_service::social::{self, Parties, PartyChange};
use protocol::{EntityKind, GameEvent, GameRequest, Vec3};
use rpc::social::party_update::Update;
use rpc::social::social_directory_server::{SocialDirectory, SocialDirectoryServer};
use rpc::social::*;
use sqlx::PgPool;
use svc_common::RequireSecret;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_stream::wrappers::UnboundedReceiverStream;
use tokio_stream::Stream;
use tonic::transport::server::TcpIncoming;
use tonic::transport::Server;
use tonic::{Request, Response, Status};
use uuid::Uuid;

type Updates = mpsc::UnboundedSender<Result<PartyUpdate, Status>>;

/// Hands the sending end of each stream to the test.
struct FakeSocial(mpsc::UnboundedSender<(String, Updates)>);

type Watch<T> = Pin<Box<dyn Stream<Item = Result<T, Status>> + Send>>;

#[tonic::async_trait]
impl SocialDirectory for FakeSocial {
    type WatchPartiesStream = Watch<PartyUpdate>;
    type WatchChatContextsStream = Watch<ChatContextChanged>;
    async fn watch_parties(
        &self,
        r: Request<WatchPartiesRequest>,
    ) -> Result<Response<Self::WatchPartiesStream>, Status> {
        let (sender, receiver) = mpsc::unbounded_channel();
        let _ = self.0.send((r.into_inner().core_id, sender));
        let stream = UnboundedReceiverStream::new(receiver);
        Ok(Response::new(Box::pin(stream)))
    }
    async fn get_chat_context(
        &self,
        _: Request<GetChatContextRequest>,
    ) -> Result<Response<ChatContext>, Status> {
        Err(Status::unimplemented("not here"))
    }
    async fn watch_chat_contexts(
        &self,
        _: Request<WatchChatContextsRequest>,
    ) -> Result<Response<Self::WatchChatContextsStream>, Status> {
        Err(Status::unimplemented("not here"))
    }
}

async fn fake_social() -> (String, mpsc::UnboundedReceiver<(String, Updates)>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (sender, watches) = mpsc::unbounded_channel();
    let service =
        SocialDirectoryServer::with_interceptor(FakeSocial(sender), RequireSecret::new(SECRET));
    tokio::spawn(
        Server::builder()
            .add_service(service)
            .serve_with_incoming(TcpIncoming::from(listener)),
    );
    (url, watches)
}

fn membership(character: &str, party: &str) -> PartyMembership {
    PartyMembership {
        character_id: character.into(),
        party_id: party.into(),
    }
}

fn snapshot(members: Vec<PartyMembership>) -> Result<PartyUpdate, Status> {
    Ok(PartyUpdate {
        update: Some(Update::Snapshot(PartySnapshot { members })),
    })
}

fn change(character: Uuid, party: &str) -> Result<PartyUpdate, Status> {
    let membership = membership(&character.to_string(), party);
    Ok(PartyUpdate {
        update: Some(Update::Membership(membership)),
    })
}

#[tokio::test]
async fn the_table_follows_social_and_survives_its_absence() {
    let (url, mut watches) = fake_social().await;
    let (sim, mut received) = mpsc::unbounded_channel();
    let client = social::connect(&url, SECRET).unwrap();
    tokio::spawn(social::watch_parties(client, "core-x".into(), sim));
    let table = Arc::new(Mutex::new(Parties::new()));
    let copy = table.clone();
    tokio::spawn(async move {
        while let Some(message) = received.recv().await {
            if let Control::Parties(change) = message {
                PartyChange::apply(change, &mut copy.lock().unwrap());
            }
        }
    });
    let settles = async |expected: Parties| {
        eventually("the table", async || *table.lock().unwrap() == expected).await
    };
    let (a, b, c) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let (p, q) = (Uuid::new_v4(), Uuid::new_v4());

    let (core, stream) = watches.recv().await.unwrap();
    assert_eq!(core, "core-x");
    let members = vec![
        membership(&a.to_string(), &p.to_string()),
        membership(&b.to_string(), &p.to_string()),
        membership("nonsense", &p.to_string()),
        membership(&c.to_string(), "nonsense"),
    ];
    stream.send(snapshot(members)).unwrap();
    settles(HashMap::from([(a, p), (b, p)])).await;
    for update in [
        change(b, ""),
        change(c, &q.to_string()),
        Ok(PartyUpdate { update: None }),
    ] {
        stream.send(update).unwrap();
    }
    settles(HashMap::from([(a, p), (c, q)])).await;

    // Social goes away: the last known table stays.
    stream.send(Err(Status::unavailable("restarting"))).unwrap();
    drop(stream);
    let (_, stream) = watches.recv().await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    settles(HashMap::from([(a, p), (c, q)])).await;
    // And a new snapshot replaces all of it.
    let members = vec![membership(&b.to_string(), &q.to_string())];
    stream.send(snapshot(members)).unwrap();
    settles(HashMap::from([(b, q)])).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_party_shares_a_kill_in_a_complete_core(pool: PgPool) {
    let (url, mut watches) = fake_social().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let world_url = format!("http://{}", listener.local_addr().unwrap());
    let world = start_world(listener).await;
    let store = Arc::new(TestStore::new(&pool));
    let core = TestCore::start_as(
        CORE_ID,
        &["arena"],
        store,
        timings(),
        world_url,
        world,
        &url,
    )
    .await;
    let mut gateway = core.gateway().await;
    let mut characters = Vec::new();
    for (name, x) in [("Alice", -58.0), ("Bob", -50.0)] {
        let character = create_character(&pool, name, Vec3::default(), 1).await;
        place_on(&pool, character, "arena", x, 0.0).await;
        core.admit(character, 1).await.unwrap();
        gateway.attach(character, 1, name).await;
        characters.push(character);
    }
    let (_, stream) = watches.recv().await.unwrap();
    let party = Uuid::new_v4().to_string();
    let members = characters
        .iter()
        .map(|c| membership(&c.to_string(), &party));
    stream.send(snapshot(members.collect())).unwrap();
    // Social dies right afterwards; its last word counts.
    tokio::time::sleep(Duration::from_millis(200)).await;
    drop(stream);
    let monster = |e| match e {
        GameEvent::Spawn(s) if matches!(s.kind, EntityKind::Monster { .. }) => Some(s.id),
        _ => None,
    };
    let target = gateway.game("the sack", "Alice", monster).await;
    let attack = GameRequest::StartAttack { target };
    gateway.request(characters[0], "Alice", attack).await;
    let mut gained = HashMap::new();
    while gained.len() < 2 {
        gateway
            .until("experience", |e| match e {
                Event::Message(s, protocol::ServerMsg::Game(GameEvent::XpGained { amount })) => {
                    gained.insert(s, amount);
                    Some(())
                }
                _ => None,
            })
            .await;
    }
    // 20 + 10 % = 22 for two.
    let expected = HashMap::from([("Alice".into(), 11), ("Bob".into(), 11)]);
    assert_eq!(gained, expected);
}
