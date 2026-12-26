//! Random interleavings of entering, transferring, releasing and dying. A
//! database trigger records every version of the character's row, so the
//! invariants are checked for all of history and not only for samples.

use std::time::Duration;

use rpc::world::ReleaseCharacterRequest;
use sqlx::PgPool;

use crate::env::{open_and_enter, Env};
use crate::fake_core::{map_key, FakeCore};

/// xorshift; enough to pick operations, and repeatable from the seed.
struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

const CORES: [(&str, &[&str]); 3] = [
    ("core-1", &["town"]),
    ("core-2", &["meadow"]),
    ("core-3", &["town", "meadow"]),
];
const ROUNDS: u32 = 60;

async fn record_history(pool: &PgPool) {
    let statements = [
        "CREATE TABLE history (seq BIGSERIAL, owner TEXT, epoch BIGINT, map INTEGER, x REAL)",
        "CREATE FUNCTION record() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN \
         INSERT INTO history (owner, epoch, map, x) \
         VALUES (NEW.owner_core, NEW.owner_epoch, NEW.map_id, NEW.pos_x); RETURN NEW; END $$",
        "CREATE TRIGGER record AFTER INSERT OR UPDATE ON characters \
         FOR EACH ROW EXECUTE FUNCTION record()",
    ];
    for statement in statements {
        sqlx::query(statement).execute(pool).await.unwrap();
    }
}

async fn check_history(pool: &PgPool, seed: u64) -> usize {
    let history: Vec<(Option<String>, i64, i32, f32)> =
        sqlx::query_as("SELECT owner, epoch, map, x FROM history ORDER BY seq")
            .fetch_all(pool)
            .await
            .unwrap();
    for (_, _, map, _) in &history {
        assert!([1, 2].contains(map), "seed {seed}: on {map:?}");
    }
    let mut transfers = 0;
    for pair in history.windows(2) {
        let [(owner, epoch, map, _), (new_owner, new_epoch, new_map, _)] = pair else {
            unreachable!()
        };
        assert!(
            new_epoch == epoch || *new_epoch == epoch + 1,
            "seed {seed}: epoch {epoch} -> {new_epoch}"
        );
        if new_epoch == epoch {
            // A save by the owner: it moves neither the owner nor the map.
            assert_eq!((owner, map), (new_owner, new_map), "seed {seed}: {pair:?}");
            assert!(owner.is_some(), "seed {seed}: saved without an owner");
        }
        transfers += usize::from(map != new_map && new_owner.is_some());
    }
    transfers
}

async fn run(pool: PgPool, seed: u64) {
    record_history(&pool).await;
    let mut env = Env::new(pool).await;
    let mut cores: Vec<FakeCore> = Vec::new();
    for (id, maps) in CORES {
        cores.push(env.core(id, maps).await);
    }
    let (account, _, character) = env.player("Alice").await;
    let mut random = Random(seed);
    let (mut entered, mut deaths) = (0, 0);

    for _ in 0..ROUNDS {
        let mut logins = Vec::new();
        let mut transfers = Vec::new();
        for _ in 0..1 + random.below(4) {
            match random.below(20) {
                0..=5 => logins.push(tokio::spawn(open_and_enter(
                    env.client.clone(),
                    account,
                    character,
                ))),
                6..=16 => {
                    // Every core that has a copy tries, also with an old one.
                    let map = ["town", "meadow"][random.below(2) as usize];
                    for core in cores.iter().filter(|c| c.is_loaded(character)) {
                        transfers.push(core.start_transfer(character, map, (3.0, 4.0)));
                    }
                }
                17 => {
                    if let (Some(core_id), owner_epoch) = env.owner(character).await {
                        let release = ReleaseCharacterRequest {
                            core_id,
                            character_id: character.to_string(),
                            owner_epoch,
                        };
                        let _ = env.registry().release_character(release).await;
                    }
                }
                18 => {
                    let i = random.below(CORES.len() as u64) as usize;
                    let port = cores[i].addr.port();
                    cores[i].kill();
                    cores[i] = env.core_on_port(CORES[i].0, CORES[i].1, port).await;
                    deaths += 1;
                }
                _ => {
                    env.world.restart().await;
                    deaths += 1;
                }
            }
            tokio::time::sleep(Duration::from_millis(random.below(12))).await;
        }
        for login in logins {
            entered += u32::from(login.await.unwrap().is_ok());
        }
        for transfer in transfers {
            // An error means that its core was killed.
            let _ = transfer.await;
        }
    }

    // When the storm is over, a normal login works, on exactly one core.
    let reply = env.enter_eventually(account, character).await;
    let row = env.row(character).await;
    assert_eq!(
        (row.owner.as_ref(), row.epoch, &row.map),
        (
            Some(&reply.core_id),
            reply.owner_epoch,
            &map_key(reply.map_id)
        ),
        "seed {seed}"
    );
    let holders: Vec<_> = CORES
        .iter()
        .zip(&cores)
        .filter(|(_, core)| core.holds(character, reply.owner_epoch))
        .map(|((id, _), _)| *id)
        .collect();
    assert_eq!(holders, [reply.core_id.as_str()], "seed {seed}");
    let transferred = check_history(&env.pool, seed).await;
    println!(
        "seed {seed}: {entered} logins, {transferred} transfers, {deaths} deaths, epoch {}",
        row.epoch
    );
    assert!(
        entered > 5 && transferred > 2,
        "seed {seed}: too little happened"
    );
}

macro_rules! seeds {
    ($($name:ident: $seed:expr,)*) => {$(
        #[sqlx::test(migrations = "../../migrations")]
        async fn $name(pool: PgPool) {
            run(pool, $seed).await;
        }
    )*};
}

seeds! {
    seed_a: 0x9E37_79B9_7F4A_7C15,
    seed_b: 0xD1B5_4A32_D192_ED03,
    seed_c: 20_260_728,
    seed_d: 4242,
    seed_e: 0xFFFF_0000_1234_5678,
    // A new one every time; the seed is printed with every failure.
    seed_from_the_clock: std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos() as u64 | 1,
}
