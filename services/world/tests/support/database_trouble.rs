//! Tells when a test failed because PostgreSQL, which other programs use too,
//! had no connection left. The services rightly report only "unavailable",
//! and the pool only "timed out", so without this it looks like their fault.

use std::fmt::Write;
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

use sqlx::{ConnectOptions, Connection};
use tracing::field::{Field, Visit};
use tracing::span;

/// Database errors the services of all tests in this process have logged.
static ERRORS: Mutex<Vec<(Instant, String)>> = Mutex::new(Vec::new());

/// Adds a note about the database to every failure from now on.
pub fn explain_failures() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // Set TEST_LOG=1 to see what the services log during a test. Not
        // LOG_LEVEL: sqlx loads `.env`, which always has that one.
        if std::env::var_os("TEST_LOG").is_some() {
            svc_common::init_tracing();
        } else {
            let _ = tracing::subscriber::set_global_default(Recorder);
        }
        let usual = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            usual(info);
            if let Some(e) = std::thread::spawn(probe).join().ok().flatten() {
                eprintln!("NOTE: PostgreSQL refuses connections right now: {e}");
            }
            let errors = ERRORS.lock().unwrap_or_else(|e| e.into_inner());
            let recent = |at: &Instant| at.elapsed() < Duration::from_secs(90);
            for (at, e) in errors.iter().filter(|(at, _)| recent(at)).rev().take(5) {
                eprintln!("NOTE: {:?} ago, in this or another test: {e}", at.elapsed());
            }
        }));
    });
}

/// Why a new connection is impossible, if it is.
fn probe() -> Option<String> {
    let url = std::env::var("DATABASE_URL").ok()?;
    let options: sqlx::postgres::PgConnectOptions = url.parse().ok()?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    runtime.block_on(async {
        let connecting = tokio::time::timeout(Duration::from_secs(5), options.connect());
        match connecting.await {
            Ok(Ok(connection)) => {
                let _ = connection.close().await;
                None
            }
            Ok(Err(e)) => Some(e.to_string()),
            Err(_) => Some("no answer within 5 s".into()),
        }
    })
}

/// Keeps the errors about the database and drops everything else.
struct Recorder;

impl tracing::Subscriber for Recorder {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.is_event() && *metadata.level() == tracing::Level::ERROR
    }

    fn event(&self, event: &tracing::Event<'_>) {
        let mut text = Text(String::new());
        event.record(&mut text);
        if text.0.contains("database") {
            let mut errors = ERRORS.lock().unwrap_or_else(|e| e.into_inner());
            errors.push((Instant::now(), text.0));
        }
    }

    fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }
    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
    fn enter(&self, _: &span::Id) {}
    fn exit(&self, _: &span::Id) {}
}

struct Text(String);

impl Visit for Text {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let _ = write!(self.0, "{field}={value:?} ");
    }
}
