//! One large map whose areas are run by a core each: who gets a character, how
//! its ownership crosses a border, and the clock they share.

use std::path::{Path, PathBuf};

use gamedata::areas::AreaGrid;
use gamedata::GameData;
use rpc::world::{
    GetClockRequest, HandOverCharacterReply, HandOverCharacterRequest, HeartbeatRequest,
    RegisterCoreRequest,
};
use sqlx::PgPool;
use tonic::{Code, Status};
use uuid::Uuid;

use crate::env::{owned_by, wait_until, Env};
use crate::fake_core::{map_id, Behaviour, FakeCore};

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Empties a list at the top of a map file.
fn without_list(map: &str, name: &str) -> String {
    let (before, list) = map.split_once(&format!("\n  \"{name}\": [")).unwrap();
    let (_, after) = list.split_once("\n  ]").unwrap();
    format!("{before}\n  \"{name}\": []{after}")
}

/// Game data that has the large map. While data/ has none, the meadow takes its
/// place: where the areas lie follows from the size of the map.
fn data() -> PathBuf {
    static FOLDER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let folder = FOLDER.get_or_init(|| {
        let original = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        if original.join("maps/world.map").exists() {
            return original;
        }
        let folder = std::env::temp_dir().join(format!("mmo-world-test-{}", std::process::id()));
        copy(&original, &folder);
        let maps = folder.join("maps");
        let text = std::fs::read_to_string(maps.join("meadow.map")).unwrap();
        let text = text.replacen("\"id\": 2,", "\"id\": 3,", 1).replacen(
            "\"key\": \"meadow\"",
            "\"key\": \"world\"",
            1,
        );
        // Their ids may exist only once in all maps.
        let text = without_list(&without_list(&text, "areas"), "objects");
        std::fs::write(maps.join("world.map"), text).unwrap();
        std::fs::copy(
            maps.join("meadow.height.png"),
            maps.join("world.height.png"),
        )
        .unwrap();
        folder
    });
    folder.clone()
}

struct Large {
    env: Env,
    grid: AreaGrid,
    spawn: [f32; 2],
}

impl Large {
    async fn new(pool: PgPool) -> Self {
        let game = GameData::load(data()).unwrap();
        let map = &game.maps["world"];
        let (grid, spawn) = (AreaGrid::of(map).unwrap(), map.spawn);
        let env = Env::with_data(pool, data()).await;
        Self { env, grid, spawn }
    }

    fn spawn_area(&self) -> u8 {
        self.grid.index_at(self.spawn[0], self.spawn[1])
    }

    fn middle(&self, area: u8) -> [f32; 2] {
        let (min, max) = self.grid.rect(area);
        [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0]
    }

    async fn put(&self, character: Uuid, map: &str, [x, z]: [f32; 2]) {
        sqlx::query("UPDATE characters SET map_id = $2, pos_x = $3, pos_z = $4 WHERE id = $1")
            .bind(character)
            .bind(map_id(map) as i32)
            .bind(x)
            .bind(z)
            .execute(&self.env.pool)
            .await
            .unwrap();
    }

    async fn hand_over(
        &self,
        character: Uuid,
        (from, to): (&str, &str),
        epoch: i64,
        [x, z]: [f32; 2],
    ) -> Result<HandOverCharacterReply, Status> {
        let request = HandOverCharacterRequest {
            from_core_id: from.into(),
            to_core_id: to.into(),
            character_id: character.to_string(),
            owner_epoch: epoch,
            x,
            z,
        };
        let mut registry = self.env.registry();
        let reply = registry.hand_over_character(request).await;
        reply.map(|reply| reply.into_inner())
    }
}

fn violations(cores: &[&FakeCore]) -> Vec<String> {
    cores.iter().flat_map(|core| core.violations()).collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_saved_place_decides_about_the_core(pool: PgPool) {
    let l = Large::new(pool).await;
    let (first, last) = (l.env.area_core(0).await, l.env.area_core(8).await);
    let (account, session, character) = l.env.player("Alice").await;
    for area in [0, 8, 0] {
        l.put(character, "world", l.middle(area)).await;
        let reply = l.env.enter(account, session, character).await.unwrap();
        assert_eq!(reply.core_id, format!("core-a{area}"));
        // Entering does not move it. (A fake core that gives it up moves it by a metre.)
        let ([x, z], at) = (l.middle(area), l.env.row(character).await.at);
        assert!((at.0 - x).abs() <= 1.01 && at.1 == z, "{at:?}");
    }
    // Nobody runs this area. The character is not sent anywhere else.
    l.put(character, "world", l.middle(4)).await;
    let refused = l.env.enter(account, session, character).await;
    assert_eq!(refused.unwrap_err().code(), Code::Unavailable);
    assert_eq!(l.env.row(character).await.map, "world");
    assert_eq!(violations(&[&first, &last]), Vec::<String>::new());
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_map_that_nobody_runs_leads_to_the_spawn_of_the_large_one(pool: PgPool) {
    let l = Large::new(pool).await;
    let (account, session, character) = l.env.player("Alice").await;
    l.put(character, "meadow", [5.0, 6.0]).await;
    // Without the large map either, nothing changes.
    let refused = l.env.enter(account, session, character).await;
    assert_eq!(refused.unwrap_err().code(), Code::Unavailable);
    assert_eq!(l.env.row(character).await.at, (5.0, 6.0));

    let spawn = l.env.area_core(l.spawn_area()).await;
    let reply = l.env.enter(account, session, character).await.unwrap();
    assert_eq!(reply.map_id, map_id("world"));
    let row = l.env.row(character).await;
    assert_eq!(row.map, "world");
    assert_eq!(row.at, (l.spawn[0], l.spawn[1]));
    assert!(spawn.holds(character, reply.owner_epoch));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_hand_over_moves_the_ownership_and_nothing_else(pool: PgPool) {
    let l = Large::new(pool).await;
    let (a, b) = (l.env.area_core(0).await, l.env.area_core(1).await);
    let (account, session, character) = l.env.player("Alice").await;
    l.put(character, "world", l.middle(0)).await;
    l.env.enter(account, session, character).await.unwrap();
    let there = l.middle(1);

    let reply = l
        .hand_over(character, ("core-a0", "core-a1"), 1, there)
        .await
        .unwrap();
    assert!(reply.moved);
    assert_eq!(reply.owner_epoch, 2);
    assert_eq!(reply.core_grpc_addr, format!("http://{}", b.addr));
    let row = l.env.row(character).await;
    assert_eq!((row.owner, row.epoch), owned_by("core-a1", 2));
    assert_eq!((row.map.as_str(), row.at), ("world", (there[0], there[1])));
    // The state is not loaded from the database.
    assert!(!b.was_asked_to_admit(character, 2));

    // The old owner, an old epoch, a stranger: all are refused.
    for (from, to, epoch) in [
        ("core-a0", "core-a1", 1),
        ("core-a0", "core-a1", 2),
        ("core-a1", "core-a0", 1),
        ("core-a1", "core-a0", 3),
        ("nobody", "core-a0", 2),
    ] {
        let reply = l.hand_over(character, (from, to), epoch, l.middle(0)).await;
        let reply = reply.unwrap();
        assert!(!reply.moved && !reply.still_owner, "{from} {epoch}");
    }
    // A core that is not there: the owner keeps it.
    for to in ["core-a7", ""] {
        let reply = l.hand_over(character, ("core-a1", to), 2, there).await;
        let reply = reply.unwrap();
        assert!(!reply.moved && reply.still_owner);
    }
    let nonsense = l
        .hand_over(character, ("core-a1", "core-a0"), 2, [f32::NAN, 0.0])
        .await;
    assert_eq!(nonsense.unwrap_err().code(), Code::InvalidArgument);
    let row = l.env.row(character).await;
    assert_eq!((row.owner, row.epoch), owned_by("core-a1", 2));

    let back = l
        .hand_over(character, ("core-a1", "core-a0"), 2, l.middle(0))
        .await;
    assert_eq!(back.unwrap().owner_epoch, 3);
    drop(a);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_busy_account_does_not_hold_the_caller_up(pool: PgPool) {
    let l = Large::new(pool).await;
    let (a, _b) = (l.env.area_core(0).await, l.env.area_core(1).await);
    let (account, session, character) = l.env.player("Alice").await;
    l.put(character, "world", l.middle(0)).await;
    l.env.enter(account, session, character).await.unwrap();
    // Somebody logs in again, and the core does not answer the eviction.
    a.set_evict(Behaviour::Hang);
    let calls = a.evict_calls();
    let client = l.env.client.clone();
    let second = tokio::spawn(crate::env::open_and_enter(client, account, character));
    wait_until("the eviction has begun", async || a.evict_calls() > calls).await;
    let reply = l
        .hand_over(character, ("core-a0", "core-a1"), 1, l.middle(1))
        .await
        .unwrap();
    assert!(!reply.moved && reply.still_owner);
    second.abort();
}

#[sqlx::test(migrations = "../../migrations")]
async fn cores_hear_of_each_other_and_share_one_clock(pool: PgPool) {
    let mut l = Large::new(pool).await;
    let a = l.env.area_core(0).await;
    let b = l.env.area_core(5).await;
    let peers = |core: &FakeCore, id: &str| {
        let request = HeartbeatRequest {
            core_id: id.into(),
            boot_id: core.boot_id.to_string(),
            players: 0,
        };
        let mut registry = l.env.registry();
        async move {
            registry
                .heartbeat(request)
                .await
                .unwrap()
                .into_inner()
                .peers
        }
    };
    let seen = peers(&a, "core-a0").await;
    assert_eq!(seen.len(), 1);
    assert_eq!((seen[0].area, seen[0].core_id.as_str()), (5, "core-a5"));
    assert_eq!(seen[0].grpc_addr, format!("http://{}", b.addr));
    assert_eq!(seen[0].boot_id, b.boot_id.to_string());
    assert_eq!(peers(&b, "core-a5").await[0].area, 0);

    // Areas that do not exist.
    for (map, area) in [("world", 9), ("world", 300), ("town", 0)] {
        let request = RegisterCoreRequest {
            core_id: "wrong".into(),
            boot_id: Uuid::new_v4().to_string(),
            grpc_addr: "http://127.0.0.1:1".into(),
            map_ids: vec![map_id(map)],
            area: Some(area),
        };
        let refused = l.env.registry().register_core(request).await;
        assert_eq!(refused.unwrap_err().code(), Code::InvalidArgument);
    }

    let clock = async |env: &Env| {
        let reply = env.registry().get_clock(GetClockRequest {}).await;
        reply.unwrap().into_inner().tick_zero_unix_ms
    };
    let zero = clock(&l.env).await;
    assert!(zero > 1_700_000_000_000);
    assert_eq!(clock(&l.env).await, zero);
    l.env.world.restart().await;
    assert_eq!(clock(&l.env).await, zero, "world was restarted");
}
