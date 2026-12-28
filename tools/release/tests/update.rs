//! Releases of a small pretend game are made, handed out by a real server on
//! this PC and installed, with everything going wrong that can.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;

use patch::{Download, Install, Problem, Progress, SigningKey};
use release::make::{make, Details, Made, NEXT};
use release::publish;
use release::serve::{Answer, Server};

fn key() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}

/// Bytes that do not compress and are the same in every run.
fn noise(seed: &str, bytes: usize) -> Vec<u8> {
    let mut out = vec![0; bytes];
    let mut hasher = blake3::Hasher::new();
    hasher.update(seed.as_bytes());
    hasher.finalize_xof().fill(&mut out);
    out
}

/// A folder of its own for a test, removed at its end.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let at = std::env::temp_dir().join(format!("mmo-patch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(&at).unwrap();
        Self(at)
    }

    fn at(&self, path: &str) -> PathBuf {
        self.0.join(path)
    }

    /// Packs a pretend game: a program, a text and a bundle of these files.
    fn game(&self, program: &[u8], files: &BTreeMap<String, Vec<u8>>) {
        let game = self.at("game");
        let _ = std::fs::remove_dir_all(&game);
        std::fs::create_dir_all(game.join("bundles")).unwrap();
        std::fs::write(game.join("game.exe"), program).unwrap();
        std::fs::write(game.join("empty.txt"), b"").unwrap();
        let mut bundle = Vec::new();
        bundle::write(&mut bundle, files).unwrap();
        std::fs::write(game.join("bundles/world.bundle"), bundle).unwrap();
    }

    fn release(&self, name: &str) -> Made {
        let details = Details {
            name,
            notes: "",
            run: "game.exe",
            launcher: None,
        };
        make(&self.at("game"), &self.at("store"), &details, &key()).unwrap()
    }

    fn serve(&self) -> Server {
        self.meddle(|_| Answer::AsItIs)
    }

    fn meddle(&self, how: impl Fn(&str) -> Answer + Send + Sync + 'static) -> Server {
        Server::start(&self.at("store"), 0, how).unwrap()
    }

    fn open(&self) -> Install {
        Install::open(&self.at("installed"), key().verifying_key()).unwrap()
    }

    fn update(&self, server: &Server) -> Result<(), Problem> {
        self.bring(server, false)
    }

    fn bring(&self, server: &Server, thorough: bool) -> Result<(), Problem> {
        let from = download(server);
        let sealed = from.newest(NEXT)?;
        self.open()
            .update(&sealed, &from, thorough, &Progress::default())
    }

    /// What is installed is exactly the game, and it can be started.
    fn check(&self) {
        let install = self.open();
        assert_eq!(install.ready(), Some(self.at("installed").join("game.exe")));
        let mut there = all(&self.at("installed"));
        there.remove("installed.release").unwrap();
        there.remove(".lock").unwrap();
        there.remove("settings.json");
        assert!(there == all(&self.at("game")), "other files than the game");
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn download(server: &Server) -> Download {
    Download::new(&server.url()).with_wait(Duration::from_millis(1))
}

fn all(folder: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(next) = folders.pop() {
        for entry in std::fs::read_dir(next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let name = path.strip_prefix(folder).unwrap().to_string_lossy();
                // A lock cannot be read while it is held.
                let bytes = std::fs::read(&path).unwrap_or_default();
                found.insert(name.replace('\\', "/"), bytes);
            }
        }
    }
    found
}

fn pictures() -> BTreeMap<String, Vec<u8>> {
    let picture = |i: usize| (format!("models/{i:02}.png"), noise(&i.to_string(), 200_000));
    let mut files: BTreeMap<_, _> = (0..20).map(picture).collect();
    // Larger than a piece.
    files.insert("models/large.png".into(), noise("large", 2_500_000));
    files
}

#[test]
fn a_change_fetches_only_what_changed() {
    let place = Place::new("small");
    let mut files = pictures();
    place.game(&vec![b'x'; 3_000_000], &files);
    let first = place.release("0.1");
    let server = place.serve();
    place.update(&server).unwrap();
    place.check();
    // The program is all the same and compresses to nearly nothing.
    let sent = server.sent();
    assert!((6_500_000..6_600_000).contains(&sent), "{sent} bytes");

    // The player's own file is left alone.
    std::fs::write(place.at("installed/settings.json"), b"mine").unwrap();
    // A picture near the front grows, so everything behind it moves.
    files.insert("models/01.png".into(), noise("new", 210_000));
    files.remove("models/05.png");
    place.game(&vec![b'x'; 3_000_000], &files);
    std::fs::write(place.at("game/new.txt"), b"new").unwrap();
    std::fs::remove_file(place.at("game/empty.txt")).unwrap();
    let second = place.release("0.2");
    assert_eq!(second.release.number, first.release.number + 1);
    assert!(second.new_bytes < 220_000, "{} to upload", second.new_bytes);
    place.update(&server).unwrap();
    place.check();
    let sent = server.sent();
    assert!((210_000..220_000).contains(&sent), "{sent} bytes");
    let mine = std::fs::read(place.at("installed/settings.json")).unwrap();
    assert_eq!(mine, b"mine");

    // Up to date: nothing is fetched. Nor for a release without a change.
    place.update(&server).unwrap();
    assert_eq!(place.release("0.3").new_bytes, 0);
    place.update(&server).unwrap();
    place.check();
    assert_eq!(server.sent(), 0);
}

#[test]
fn a_bad_connection_is_survived() {
    let place = Place::new("bad-line");
    place.game(&noise("program", 1_500_000), &pictures());
    place.release("0.1");
    // Errors, damaged pieces and broken connections, in turn.
    let count = AtomicU32::new(0);
    let server = place.meddle(move |path| {
        if !path.starts_with("/packs/") {
            return Answer::AsItIs;
        }
        match count.fetch_add(1, Relaxed) % 4 {
            0 => Answer::CutAfter(1_300_000),
            1 => Answer::Status(503),
            2 => Answer::Damaged,
            _ => Answer::AsItIs,
        }
    });
    place.update(&server).unwrap();
    place.check();
}

#[test]
fn what_was_fetched_before_a_break_is_not_fetched_again() {
    let place = Place::new("break");
    place.game(&noise("program", 100), &pictures());
    let whole = place.release("0.1").new_bytes;
    // The line breaks after four million bytes and stays dead.
    let first = Arc::new(AtomicU32::new(0));
    let seen = first.clone();
    let server = place.meddle(move |path| {
        if !path.starts_with("/packs/") || seen.load(Relaxed) > 1 {
            return Answer::AsItIs;
        }
        match seen.swap(1, Relaxed) {
            0 => Answer::CutAfter(4_000_000),
            _ => Answer::Status(500),
        }
    });
    assert!(matches!(place.update(&server), Err(Problem::Server(_))));
    assert_eq!(place.open().ready(), None);
    server.sent();
    first.store(2, Relaxed);
    place.update(&server).unwrap();
    place.check();
    let sent = server.sent();
    assert!(sent < whole - 2_900_000, "{sent} of {whole} bytes again");
}

#[test]
fn an_update_can_be_stopped_and_the_old_game_still_runs() {
    let place = Place::new("stop");
    place.game(b"one", &pictures());
    place.release("0.1");
    let server = place.serve();
    place.update(&server).unwrap();
    place.game(&noise("two", 3_000_000), &pictures());
    place.release("0.2");
    let progress = Progress::default();
    progress.stop();
    let from = download(&server);
    let sealed = from.newest(NEXT).unwrap();
    let mut install = place.open();
    let stopped = install.update(&sealed, &from, false, &progress);
    assert!(matches!(stopped, Err(Problem::Stopped)));
    assert!(install.ready().is_some());
    let program = std::fs::read(place.at("installed/game.exe")).unwrap();
    assert_eq!(program, b"one");
}

#[test]
fn damaged_files_are_repaired_with_little_to_fetch() {
    let place = Place::new("repair");
    place.game(&noise("program", 300_000), &pictures());
    place.release("0.1");
    let server = place.serve();
    place.update(&server).unwrap();
    server.sent();

    let bundle = place.at("installed/bundles/world.bundle");
    let mut bytes = std::fs::read(&bundle).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    std::fs::write(&bundle, &bytes).unwrap();
    // Of the same size: only reading it shows it.
    place.update(&server).unwrap();
    assert_eq!(server.sent(), 0);
    place.bring(&server, true).unwrap();
    place.check();
    let sent = server.sent();
    assert!((1..=1_048_576).contains(&sent), "{sent} bytes");

    // A missing or a shorter file is noticed at once.
    std::fs::remove_file(place.at("installed/game.exe")).unwrap();
    std::fs::write(&bundle, &bytes[..middle]).unwrap();
    assert_eq!(place.open().ready(), None);
    place.update(&server).unwrap();
    place.check();
    server.sent();

    // Without the list the files themselves are looked at.
    std::fs::write(place.at("installed/installed.release"), b"rubbish").unwrap();
    assert_eq!(place.open().ready(), None);
    place.update(&server).unwrap();
    place.check();
    assert_eq!(server.sent(), 0);
}

/// The power goes while the files are put in place: some are, some are not.
#[test]
fn putting_the_files_in_place_goes_on_after_a_power_cut() {
    let place = Place::new("power");
    place.game(b"one", &pictures());
    std::fs::write(place.at("game/old.txt"), b"old").unwrap();
    place.release("0.1");
    let server = place.serve();
    place.update(&server).unwrap();

    let mut files = pictures();
    files.insert("models/00.png".into(), noise("other", 1000));
    place.game(b"two", &files);
    place.release("0.2");
    // A folder where the bundle belongs: the exchange breaks off there, when
    // the program is new already.
    let bundle = place.at("installed/bundles/world.bundle");
    let aside = place.at("aside");
    std::fs::rename(&bundle, &aside).unwrap();
    std::fs::create_dir(&bundle).unwrap();
    std::fs::write(bundle.join("x"), b"").unwrap();
    assert!(matches!(place.update(&server), Err(Problem::File { .. })));
    assert_eq!(
        std::fs::read(place.at("installed/game.exe")).unwrap(),
        b"two"
    );
    std::fs::remove_dir_all(&bundle).unwrap();
    std::fs::rename(&aside, &bundle).unwrap();
    // Every file is there, but not of one release: it must not be started.
    assert_eq!(place.open().ready(), None);

    // Without the server: all that is needed is on the disk.
    place.open().finish(&Progress::default()).unwrap();
    place.check();
}

#[test]
fn other_releases_than_ours_are_refused() {
    let place = Place::new("forged");
    place.game(b"one", &pictures());
    place.release("0.1");
    let old = std::fs::read(place.at("store/next.release")).unwrap();
    let old_number = 1;
    place.game(b"two", &pictures());
    place.release("0.2");
    let server = place.serve();
    place.update(&server).unwrap();

    // The older one, properly signed.
    std::fs::write(place.at("store/next.release"), &old).unwrap();
    let older = place.update(&server).unwrap_err();
    assert!(matches!(older, Problem::Older { offered, installed: 2 } if offered == old_number));
    // One that somebody else has signed.
    let theirs = SigningKey::from_bytes(&[8; 32]);
    let mut release = patch::Release::open(&old, &key().verifying_key()).unwrap();
    release.number = 9;
    let sealed = release.seal(&theirs).unwrap();
    std::fs::write(place.at("store/next.release"), sealed).unwrap();
    assert!(matches!(place.update(&server), Err(Problem::Untrusted(_))));
    place.game(b"two", &pictures());
    place.check();
}

#[test]
fn a_server_that_gives_no_parts_or_nothing_is_named_as_the_cause() {
    let place = Place::new("useless");
    place.game(b"one", &pictures());
    place.release("0.1");
    let whole = place.meddle(|path| match path.starts_with("/packs/") {
        true => Answer::Whole,
        false => Answer::AsItIs,
    });
    assert!(matches!(place.update(&whole), Err(Problem::Server(_))));
    let nothing = place.meddle(|_| Answer::Status(404));
    assert!(matches!(place.update(&nothing), Err(Problem::Server(_))));
    let gone = Download::new("http://127.0.0.1:9");
    assert!(matches!(gone.newest(NEXT), Err(Problem::Offline(_))));
}

#[test]
fn one_launcher_at_a_time() {
    let place = Place::new("lock");
    let _first = place.open();
    let second = Install::open(&place.at("installed"), key().verifying_key());
    assert!(matches!(second, Err(Problem::LauncherRunning)));
}

/// This very test program stands in for a game that runs.
#[cfg(windows)]
#[test]
fn nothing_is_changed_while_the_game_runs() {
    let place = Place::new("running");
    let program = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    place.game(&program, &pictures());
    place.release("0.1");
    let server = place.serve();
    place.update(&server).unwrap();
    let mut game = std::process::Command::new(place.at("installed/game.exe"))
        .args(["--ignored", "--exact", "sleeps"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut files = pictures();
    files.insert("models/00.png".into(), noise("other", 1000));
    place.game(&program, &files);
    place.release("0.2");
    let before = all(&place.at("installed/bundles"));
    let refused = place.update(&server);
    let same = all(&place.at("installed/bundles")) == before;
    game.kill().unwrap();
    game.wait().unwrap();
    assert!(matches!(refused, Err(Problem::GameRunning)), "{refused:?}");
    assert!(same);
    place.update(&server).unwrap();
    place.check();
}

#[test]
#[ignore = "stands in for a running game"]
fn sleeps() {
    std::thread::sleep(Duration::from_secs(60));
}

#[test]
fn players_get_a_release_when_it_is_published() {
    let place = Place::new("publish");
    place.game(b"one", &pictures());
    let made = place.release("0.1");
    let store = place.at("store");
    assert!(publish::read(&store, publish::STABLE, &key())
        .unwrap()
        .is_none());
    let published = publish::publish(&store, &key()).unwrap();
    assert_eq!(
        (published.number, published.channel.as_str()),
        (1, "stable")
    );
    let web = place.at("web");
    assert_eq!(publish::copy(&store, &web, &key()).unwrap(), made.new_bytes);
    // Only what is new goes there the next time.
    place.game(b"two", &pictures());
    let second = place.release("0.2");
    publish::publish(&store, &key()).unwrap();
    let copied = publish::copy(&store, &web, &key()).unwrap();
    assert_eq!(copied, second.new_bytes);
    assert!(copied < 100);

    let server = Server::start(&web, 0, |_| Answer::AsItIs).unwrap();
    let from = download(&server);
    let sealed = from.newest(publish::STABLE).unwrap();
    let mut install = place.open();
    install
        .update(&sealed, &from, false, &Progress::default())
        .unwrap();
    drop(install);
    place.check();
}
