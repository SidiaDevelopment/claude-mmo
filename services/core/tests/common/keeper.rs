//! The real book of the keeper beside a simulation that the test ticks, writing
//! to the fake database or the real one; and the real keeper for a real core.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Instant;

use gamedata::GameData;
use keeper_service::book::Book;
use keeper_service::service::{self, Grouping};
use keeper_service::write::{Write, WriteError};
use keeping::{FromKeeper, ToKeeper};
use sqlx::PgPool;
use tokio::net::TcpListener;
use uuid::Uuid;

use super::harness::FakeDb;
use super::{data_dir, database_url, Fault, TestStore, CORE_ID, SECRET};

const MOST: usize = 500;

pub fn is_ask(message: &ToKeeper) -> bool {
    matches!(message, ToKeeper::Ask(_))
}

pub struct FakeKeeper {
    pub book: Book,
    data: Arc<GameData>,
    /// Everything that it wanted to write, whatever came of it.
    pub writes: Vec<Write>,
}

impl FakeKeeper {
    pub fn new(data: &GameData) -> Self {
        let data = Arc::new(data.clone());
        Self {
            book: Book::new(data.clone(), []),
            data,
            writes: Vec::new(),
        }
    }

    /// It dies, and another one starts that knows only what was written.
    pub fn restart(&mut self, done: impl IntoIterator<Item = Uuid>) {
        self.book = Book::new(self.data.clone(), done);
    }

    /// Handles this and whatever comes of it. Returns the answers.
    pub fn serve(
        &mut self,
        db: &mut FakeDb,
        said: Vec<(Arc<str>, ToKeeper)>,
        now: Instant,
        fails: bool,
    ) -> Vec<(Arc<str>, FromKeeper)> {
        for (core, message) in said {
            self.book.take(&core, message);
        }
        self.book.sweep(now);
        loop {
            while let Some(writes) = self.book.plan(MOST, now) {
                self.writes.extend(writes.iter().cloned());
                let result = match writes.is_empty() {
                    false if fails => Err(WriteError::Unavailable("test".into())),
                    _ => db.write_all(writes),
                };
                self.book.written(result);
            }
            let lookups = self.book.lookups();
            if lookups.is_empty() {
                return self.book.replies();
            }
            for lookup in lookups {
                let stored = db.stored(lookup.character);
                self.book.looked_up(lookup, Ok(stored));
            }
        }
    }

    /// The same on the real database.
    pub async fn serve_on(
        &mut self,
        store: &TestStore,
        said: Vec<ToKeeper>,
        now: Instant,
    ) -> Vec<FromKeeper> {
        let core: Arc<str> = CORE_ID.into();
        for message in said {
            self.book.take(&core, message);
        }
        self.book.sweep(now);
        let fails = *store.fault.lock().unwrap() == Fault::Fail;
        loop {
            while let Some(writes) = self.book.plan(MOST, now) {
                let result = match writes.is_empty() {
                    true => Ok(()),
                    false if fails => Err(WriteError::Unavailable("injected".into())),
                    false => store.ledger.lock().await.write(&writes).await,
                };
                self.book.written(result);
            }
            let lookups = self.book.lookups();
            if lookups.is_empty() {
                let replies = self.book.replies().into_iter();
                return replies.map(|(_, reply)| reply).collect();
            }
            for lookup in lookups {
                let stored = if fails {
                    Err("injected".into())
                } else {
                    store.reader.look_up(lookup.character).await
                };
                self.book.looked_up(lookup, stored);
            }
        }
    }
}

/// Starts a keeper on a database. Returns its address.
pub async fn start(database_url: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    start_on(listener, database_url).0
}

/// The same. The other end of the sender stops it.
pub fn start_on(
    listener: TcpListener,
    database_url: String,
) -> (String, tokio::task::JoinHandle<anyhow::Result<()>>) {
    let url = format!("http://{}", listener.local_addr().unwrap());
    let config = service::Config {
        database_url,
        secret: SECRET.into(),
        data_dir: data_dir(),
        grouping: Grouping::default(),
    };
    let running = tokio::spawn(service::run(config, listener, std::future::pending()));
    (url, running)
}

/// The keeper of a test's database: one for all its cores.
pub async fn of(pool: &PgPool) -> String {
    static KEEPERS: LazyLock<tokio::sync::Mutex<HashMap<String, String>>> =
        LazyLock::new(Default::default);
    let url = database_url(pool).0;
    let mut keepers = KEEPERS.lock().await;
    if let Some(keeper) = keepers.get(&url) {
        return keeper.clone();
    }
    let keeper = start(url.clone()).await;
    keepers.insert(url, keeper.clone());
    keeper
}
