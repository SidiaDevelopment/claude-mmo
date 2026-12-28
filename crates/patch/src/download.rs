//! The download server: any server that hands out files over HTTP and
//! answers requests for a part of one. On it are `<channel>.release` and
//! `packs/<hash>`; a pack never changes once it is there.

use std::collections::VecDeque;
use std::io::Read;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ureq::tls::{RootCerts, TlsConfig};
use ureq::Agent;

use crate::release::{Hash, Piece, MOST_SEALED};
use crate::{Problem, Progress, Result};

/// This many requests at a time: small pieces far apart are not fetched one
/// after the other.
const AT_ONCE: usize = 6;
/// Neighbours in a pack are fetched together, up to this many bytes.
const TOGETHER: u64 = 8 * 1024 * 1024;
/// A request is given up after this many failures without a single new piece.
const TRIES: u32 = 5;

pub struct Download {
    agent: Agent,
    address: String,
    /// How long to wait after the first failure; then twice as long each time.
    wait: Duration,
}

/// Pieces that lie one after the other in one pack.
struct Run {
    pack: Hash,
    pieces: VecDeque<Piece>,
}

enum Failed {
    /// Trying again may help.
    Again(Problem),
    Finally(Problem),
}

impl Download {
    pub fn new(address: &str) -> Self {
        // The same provider as everywhere in this project; see `netclient`.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = TlsConfig::builder()
            .root_certs(RootCerts::WebPki)
            .unversioned_rustls_crypto_provider(provider)
            .build();
        let config = Agent::config_builder()
            .tls_config(tls)
            .user_agent("mmo-launcher")
            .timeout_resolve(Some(Duration::from_secs(10)))
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(20)))
            // Not for the whole answer: a slow line may take its time.
            .timeout_per_read(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .build();
        Self {
            agent: config.into(),
            address: address.trim_end_matches('/').to_owned(),
            wait: Duration::from_millis(500),
        }
    }

    /// Waits this long after a first failure. For tests.
    #[must_use]
    pub fn with_wait(mut self, wait: Duration) -> Self {
        self.wait = wait;
        self
    }

    /// The signed list of the newest release of a channel.
    pub fn newest(&self, channel: &str) -> Result<Vec<u8>> {
        let offline = |e: &dyn std::fmt::Display| Problem::Offline(e.to_string());
        let mut answer = self
            .agent
            .get(format!("{}/{channel}.release", self.address))
            .header("Cache-Control", "no-cache")
            .call()
            .map_err(|e| offline(&e))?;
        if answer.status() != 200 {
            return Err(Problem::Server(format!(
                "{} for {channel}.release",
                answer.status()
            )));
        }
        let mut sealed = Vec::new();
        answer
            .body_mut()
            .as_reader()
            .take(MOST_SEALED)
            .read_to_end(&mut sealed)
            .map_err(|e| offline(&e))?;
        Ok(sealed)
    }

    /// Fetches pieces, several at a time and in any order, and hands each to
    /// `keep` once it is what the list says.
    pub(crate) fn fetch(
        &self,
        packs: &[Hash],
        pieces: Vec<Piece>,
        progress: &Progress,
        keep: &(dyn Fn(&Piece, &[u8]) -> Result<()> + Sync),
    ) -> Result<()> {
        let runs = Mutex::new(runs(packs, pieces));
        let problem: Mutex<Option<Problem>> = Mutex::new(None);
        let failed = || {
            let problem = problem.lock().unwrap_or_else(PoisonError::into_inner);
            problem.is_some()
        };
        std::thread::scope(|threads| {
            for _ in 0..AT_ONCE {
                threads.spawn(|| loop {
                    let next = runs
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .pop_front();
                    let Some(run) = next.filter(|_| !failed()) else {
                        return;
                    };
                    if let Err(new) = self.fetch_run(run, progress, keep, &failed) {
                        let mut problem = problem.lock().unwrap_or_else(PoisonError::into_inner);
                        problem.get_or_insert(new);
                    }
                });
            }
        });
        let problem = problem.into_inner().unwrap_or_else(PoisonError::into_inner);
        problem.map_or(Ok(()), Err)
    }

    fn fetch_run(
        &self,
        mut run: Run,
        progress: &Progress,
        keep: &(dyn Fn(&Piece, &[u8]) -> Result<()> + Sync),
        failed: &dyn Fn() -> bool,
    ) -> Result<()> {
        let mut tries = 0;
        while !run.pieces.is_empty() {
            let before = run.pieces.len();
            match self.request(&mut run, progress, keep) {
                Ok(()) => {}
                Err(Failed::Finally(problem)) => return Err(problem),
                Err(Failed::Again(problem)) => {
                    tries = if run.pieces.len() < before {
                        1
                    } else {
                        tries + 1
                    };
                    if tries >= TRIES || failed() {
                        return Err(problem);
                    }
                    // In small steps, so that "stop" is heard.
                    let mut left = self.wait * 2u32.pow(tries - 1);
                    while !left.is_zero() {
                        progress.go_on()?;
                        let step = left.min(Duration::from_millis(100));
                        std::thread::sleep(step);
                        left -= step;
                    }
                }
            }
        }
        Ok(())
    }

    /// One request for all that is left of a run. Pieces that were kept are
    /// taken out of it, also if the rest fails.
    fn request(
        &self,
        run: &mut Run,
        progress: &Progress,
        keep: &(dyn Fn(&Piece, &[u8]) -> Result<()> + Sync),
    ) -> std::result::Result<(), Failed> {
        progress.go_on().map_err(Failed::Finally)?;
        let Some(first) = run.pieces.front() else {
            return Ok(());
        };
        let from = first.at;
        let bytes: u64 = run.pieces.iter().map(|p| u64::from(p.stored())).sum();
        let offline = |e: &dyn std::fmt::Display| Failed::Again(Problem::Offline(e.to_string()));
        let mut answer = self
            .agent
            .get(format!("{}/packs/{}", self.address, run.pack))
            .header("Range", format!("bytes={from}-{}", from + bytes - 1))
            // A pack is as small as it gets; nobody is to change it on the way.
            .header("Accept-Encoding", "identity")
            .call()
            .map_err(|e| offline(&e))?;
        let status = answer.status().as_u16();
        let range = answer.headers().get("Content-Range");
        let begins = range.and_then(|r| r.to_str().ok()).unwrap_or_default();
        let as_asked = begins.starts_with(&format!("bytes {from}-"));
        match status {
            206 if as_asked => {}
            200 | 206 => {
                let what = "it does not hand out parts of a file".to_owned();
                return Err(Failed::Finally(Problem::Server(what)));
            }
            408 | 429 | 500.. => {
                return Err(Failed::Again(Problem::Server(format!("status {status}"))));
            }
            _ => {
                let what = format!("status {status} for {}", run.pack);
                return Err(Failed::Finally(Problem::Server(what)));
            }
        }
        let mut body = answer.body_mut().as_reader();
        while let Some(piece) = run.pieces.front() {
            let mut stored = vec![0; piece.stored() as usize];
            let mut had = 0;
            for part in stored.chunks_mut(64 * 1024) {
                let read = progress
                    .go_on()
                    .map_err(Failed::Finally)
                    .and_then(|()| body.read_exact(part).map_err(|e| offline(&e)));
                if let Err(failed) = read {
                    progress.take_back(had);
                    return Err(failed);
                }
                had += part.len() as u64;
                progress.add(part.len() as u64);
            }
            let Some(good) = piece.unpack(stored) else {
                progress.take_back(had);
                let what = "a piece arrived damaged".to_owned();
                return Err(Failed::Again(Problem::Server(what)));
            };
            keep(piece, &good).map_err(Failed::Finally)?;
            run.pieces.pop_front();
        }
        Ok(())
    }
}

/// Puts pieces that follow each other in a pack into one request.
fn runs(packs: &[Hash], mut pieces: Vec<Piece>) -> VecDeque<Run> {
    pieces.sort_by_key(|piece| (piece.pack, piece.at));
    let mut runs: VecDeque<Run> = VecDeque::new();
    let mut end = (u32::MAX, 0, 0);
    for piece in pieces {
        let stored = u64::from(piece.stored());
        let (pack, at, bytes) = end;
        let pack_hash = packs[piece.pack as usize];
        match runs.back_mut() {
            Some(run) if (pack, at) == (piece.pack, piece.at) && bytes + stored <= TOGETHER => {
                end = (pack, at + stored, bytes + stored);
                run.pieces.push_back(piece);
            }
            _ => {
                end = (piece.pack, piece.at + stored, stored);
                runs.push_back(Run {
                    pack: pack_hash,
                    pieces: VecDeque::from([piece]),
                });
            }
        }
    }
    runs
}
