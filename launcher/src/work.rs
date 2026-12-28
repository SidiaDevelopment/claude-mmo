//! What the launcher does, on a thread of its own, and how far it is. The
//! window only shows it.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use patch::release::Hash;
use patch::{Download, Install, Problem, Progress, Release, VerifyingKey};

use crate::itself;

/// In the folder of the game.
const LOG: &str = "game.log";

pub struct Settings {
    pub folder: PathBuf,
    pub address: Option<String>,
    /// The public key of the releases, as text.
    pub key: Option<String>,
    pub channel: String,
    pub replaced: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Looking,
    /// Nothing is installed yet: the player is asked first.
    Offer {
        bytes: u64,
    },
    /// How far is in [`Worker::progress`].
    Updating,
    /// The game can be started. The hint is empty if all is well.
    Ready {
        hint: String,
    },
    Failed {
        why: String,
        /// What is installed is complete.
        playable: bool,
    },
    /// A new launcher was started; this one is to end.
    Replaced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    /// Look for a release, and bring an installed game to it.
    Check,
    /// The same, also if nothing is installed.
    Update,
    /// Reads every file and fetches what is damaged.
    Repair,
}

#[derive(Debug, Clone, Default)]
pub struct About {
    /// Names of releases; empty if there is none.
    pub installed: String,
    pub newest: String,
    pub notes: String,
}

struct Inner {
    settings: Settings,
    state: Mutex<State>,
    about: Mutex<About>,
    progress: Mutex<Arc<Progress>>,
}

#[derive(Clone)]
pub struct Worker(Arc<Inner>);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Why a task ended early.
enum End {
    Problem(Problem),
    /// The player has to say yes first, or a new launcher took over.
    State(State),
}

impl From<Problem> for End {
    fn from(problem: Problem) -> Self {
        Self::Problem(problem)
    }
}

impl Worker {
    pub fn new(settings: Settings) -> Self {
        Self(Arc::new(Inner {
            settings,
            state: Mutex::new(State::Looking),
            about: Mutex::default(),
            progress: Mutex::default(),
        }))
    }

    pub fn state(&self) -> State {
        lock(&self.0.state).clone()
    }

    pub fn about(&self) -> About {
        lock(&self.0.about).clone()
    }

    pub fn progress(&self) -> Arc<Progress> {
        lock(&self.0.progress).clone()
    }

    pub fn folder(&self) -> &std::path::Path {
        &self.0.settings.folder
    }

    #[cfg(test)]
    pub fn pretend(&self, newest: &str, notes: &str) {
        let mut about = lock(&self.0.about);
        newest.clone_into(&mut about.newest);
        notes.clone_into(&mut about.notes);
    }

    /// Starts a task on a thread of its own. `changed` is called whenever
    /// there is something new to show.
    pub fn start(&self, task: Task, changed: impl Fn() + Send + 'static) {
        self.set(State::Looking);
        let worker = self.clone();
        std::thread::spawn(move || worker.run(task, changed));
    }

    pub fn run(&self, task: Task, changed: impl Fn()) {
        *lock(&self.0.progress) = Arc::default();
        self.set(State::Looking);
        let state = match self.work(task, &changed) {
            Ok(hint) => State::Ready { hint },
            Err(End::State(state)) => state,
            Err(End::Problem(problem)) => self.failed(problem),
        };
        self.set(state);
        changed();
    }

    fn set(&self, state: State) {
        *lock(&self.0.state) = state;
    }

    fn key(&self) -> Result<VerifyingKey, Problem> {
        let wrong = || Problem::Untrusted("this launcher was built without a key".into());
        let key: Hash = self
            .0
            .settings
            .key
            .as_ref()
            .ok_or_else(wrong)?
            .parse()
            .map_err(|_| wrong())?;
        VerifyingKey::from_bytes(&key.0).map_err(|_| wrong())
    }

    fn open(&self) -> Result<Install, Problem> {
        let install = Install::open(&self.0.settings.folder, self.key()?)?;
        self.show(&install);
        Ok(install)
    }

    fn show(&self, install: &Install) {
        let mut about = lock(&self.0.about);
        about.installed = install
            .installed()
            .map_or_else(String::new, |installed| installed.name.clone());
        if about.notes.is_empty() {
            if let Some(installed) = install.installed() {
                about.notes.clone_from(&installed.notes);
            }
        }
    }

    fn failed(&self, problem: Problem) -> State {
        let playable = self.open().is_ok_and(|install| install.ready().is_some());
        // No connection is no reason not to play what is there.
        if playable && matches!(problem, Problem::Offline(_)) {
            let hint = "The download server cannot be reached. Starting what is installed.".into();
            return State::Ready { hint };
        }
        let why = problem.to_string();
        State::Failed { why, playable }
    }

    fn work(&self, task: Task, changed: &impl Fn()) -> Result<String, End> {
        let settings = &self.0.settings;
        let progress = self.progress();
        let mut install = self.open()?;
        // An update that was interrupted while its files were put in place
        // needs no server.
        install.finish(&progress)?;
        self.show(&install);
        changed();

        let address = settings.address.as_ref();
        let address = address.ok_or_else(|| Problem::Offline("no address is built in".into()))?;
        let from = Download::new(address);
        let sealed = from.newest(&settings.channel)?;
        let release = Release::open(&sealed, &self.key()?)?;
        if release.channel != settings.channel {
            let what = format!("it is for \"{}\"", release.channel);
            return Err(Problem::Untrusted(what).into());
        }
        {
            let mut about = lock(&self.0.about);
            about.newest.clone_from(&release.name);
            about.notes.clone_from(&release.notes);
        }
        changed();

        // The launcher first: the game may need a newer one.
        let mut hint = String::new();
        if let Some(new) = itself::newer(&release).filter(|_| !settings.replaced) {
            self.set(State::Updating);
            changed();
            // The new one works in the same folder.
            drop(install);
            match itself::replace(&release, new, &from, &progress) {
                Ok(()) => return Err(End::State(State::Replaced)),
                // The old one still does what is needed.
                Err(why) => hint = format!("The launcher could not renew itself: {why}"),
            }
            install = self.open()?;
        }

        if task != Task::Repair && install.is_at(&release) {
            return Ok(hint);
        }
        if task == Task::Check && install.installed().is_none() {
            let bytes = release.size();
            return Err(End::State(State::Offer { bytes }));
        }
        self.set(State::Updating);
        changed();
        install.update(&sealed, &from, task == Task::Repair, &progress)?;
        self.show(&install);
        Ok(hint)
    }

    /// Starts the game, if it is still as complete as it was.
    pub fn play(&self) -> Result<Child, String> {
        let install = self.open().map_err(|e| e.to_string())?;
        let program = install.ready();
        let program = program.ok_or("The game is not complete. Press \"Repair\".")?;
        // Absolute: the program is looked for from the new working directory.
        let program = std::path::absolute(program).map_err(|e| e.to_string())?;
        let mut game = Command::new(program);
        game.current_dir(install.folder())
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        // What it has to say, for when it does not start.
        let log = std::fs::File::create(install.folder().join(LOG));
        game.stderr(log.map_or_else(|_| Stdio::null(), Stdio::from));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // The game has a window of its own and needs no console beside it.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            game.creation_flags(CREATE_NO_WINDOW);
        }
        game.spawn()
            .map_err(|e| format!("The game could not be started: {e}"))
    }

    /// The last thing the game said.
    pub fn last_words(&self) -> String {
        let log = std::fs::read(self.folder().join(LOG)).unwrap_or_default();
        let log = String::from_utf8_lossy(&log);
        let last = log.lines().rfind(|line| !line.trim().is_empty());
        last.unwrap_or("it does not say why").trim().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use patch::SigningKey;
    use release::make::{make, Details};
    use release::serve::{Answer, Server};
    use release::{keys, publish};

    /// From nothing to a game that is played, then without a server.
    #[test]
    fn a_player_installs_updates_and_plays_without_a_connection() {
        let at = std::env::temp_dir().join(format!("mmo-launcher-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        let (game, store) = (at.join("game"), at.join("store"));
        std::fs::create_dir_all(&game).unwrap();
        let key = SigningKey::from_bytes(&[7; 32]);
        let release = |program: &[u8], name: &str| {
            std::fs::write(game.join("game.exe"), program).unwrap();
            let details = Details {
                name,
                notes: "News.",
                run: "game.exe",
                launcher: None,
            };
            make(&game, &store, &details, &key).unwrap();
            publish::publish(&store, &key).unwrap();
        };
        release(b"one", "0.1");
        let server = Server::start(&store, 0, |_| Answer::AsItIs).unwrap();
        let worker = |address: String, channel: &str| {
            Worker::new(Settings {
                folder: at.join("installed"),
                address: Some(address),
                key: Some(keys::public(&key)),
                channel: channel.into(),
                replaced: false,
            })
        };
        let online = worker(server.url(), "stable");
        online.run(Task::Check, || {});
        assert_eq!(online.state(), State::Offer { bytes: 3 });
        assert_eq!(online.about().notes, "News.");
        assert!(online.play().is_err());
        let ready = State::Ready {
            hint: String::new(),
        };
        online.run(Task::Update, || {});
        assert_eq!(online.state(), ready);
        assert_eq!(online.about().installed, "0.1");
        // Once it is installed, nobody is asked any more.
        release(b"two", "0.2");
        online.run(Task::Check, || {});
        assert_eq!(online.state(), ready);
        assert_eq!(online.about().installed, "0.2");

        let offline = worker("http://127.0.0.1:9".into(), "stable");
        offline.run(Task::Check, || {});
        assert!(matches!(offline.state(), State::Ready { hint } if !hint.is_empty()));
        // A release of one channel put in the place of another.
        std::fs::copy(store.join("next.release"), store.join("stable.release")).unwrap();
        online.run(Task::Check, || {});
        assert!(matches!(
            online.state(),
            State::Failed { playable: true, .. }
        ));
        std::fs::remove_dir_all(at).unwrap();
    }

    #[test]
    fn a_launcher_without_a_key_trusts_nobody() {
        let worker = Worker::new(Settings {
            folder: std::env::temp_dir().join("mmo-launcher-never-made"),
            address: Some("http://127.0.0.1:9".into()),
            key: None,
            channel: "stable".into(),
            replaced: false,
        });
        worker.run(Task::Check, || {});
        let State::Failed { why, playable } = worker.state() else {
            panic!("{:?}", worker.state());
        };
        assert!(why.contains("without a key") && !playable);
        assert!(!worker.folder().exists());
    }
}
