//! The real core as a process of its own, to be killed without warning.

use std::net::SocketAddr;
use std::process::{Child, Command, Stdio};

use rpc::core::core_control_client::CoreControlClient;
use rpc::core::AdmitCharacterRequest;
use sqlx::PgPool;
use svc_common::AttachSecret;
use tokio::net::TcpListener;
use uuid::Uuid;

use super::{data_dir, database_url, eventually, Gateway, SECRET};

/// A core process; killed without warning by `kill` or when dropped.
pub struct Process {
    id: String,
    child: Child,
    pub address: SocketAddr,
}

impl Process {
    pub async fn start(pool: &PgPool, id: &str, maps: &str, world_url: &str) -> Self {
        let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = free.local_addr().unwrap();
        drop(free);
        let keeper = super::keeper::of(pool).await;
        let child = Command::new(env!("CARGO_BIN_EXE_core"))
            .env("CORE_ID", id)
            .env("CORE_MAPS", maps)
            .env("CORE_GRPC_ADDR", address.to_string())
            .env("CORE_ADVERTISE_URL", format!("http://{address}"))
            .env("WORLD_GRPC_URL", world_url)
            .env("SOCIAL_GRPC_URL", "http://127.0.0.1:9")
            .env("KEEPER_GRPC_URL", keeper)
            .env("DATABASE_URL", database_url(pool).0)
            .env("INTERNAL_SECRET", SECRET)
            .env("MMO_DATA_DIR", data_dir())
            .env("LOG_LEVEL", "warn")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let process = Self {
            id: id.into(),
            child,
            address,
        };
        eventually("the core to listen", async || {
            tokio::net::TcpStream::connect(address).await.is_ok()
        })
        .await;
        process
    }

    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// What world and a gateway do to let a character in.
    pub async fn enter(&self, pool: &PgPool, character: Uuid, session: &str) -> Gateway {
        // Waits for transactions of a dead core that are still ending.
        let epoch: i64 = sqlx::query_scalar(
            "UPDATE characters SET owner_core = $2, owner_epoch = owner_epoch + 1 WHERE id = $1 RETURNING owner_epoch",
        )
        .bind(character)
        .bind(&self.id)
        .fetch_one(pool)
        .await
        .unwrap();
        let channel = svc_common::lazy_channel(&format!("http://{}", self.address)).unwrap();
        CoreControlClient::with_interceptor(channel, AttachSecret::new(SECRET).unwrap())
            .admit_character(AdmitCharacterRequest {
                character_id: character.to_string(),
                owner_epoch: epoch,
                account_id: String::new(),
            })
            .await
            .unwrap();
        let gateway = Gateway::connect(self.address).await;
        gateway.attach(character, epoch, session).await;
        gateway
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.kill();
    }
}
