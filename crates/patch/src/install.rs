//! The folder the game is installed in.
//!
//! An update never leaves half a game behind. New files are put together in
//! `.update`, beside the old ones. When all are complete and on the disk,
//! the list of the new release is written there as well; from that moment
//! on the update counts, and all that is left is to move files into place
//! ([`Install::finish`]). Whatever interrupts that, the next start goes on
//! with it before the game may run.

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ed25519_dalek::VerifyingKey;

use crate::release::{FileEntry, Hash, Piece};
use crate::{About, Download, Phase, Problem, Progress, Release, Result};

/// The signed list of what is installed.
pub const INSTALLED: &str = "installed.release";
const UPDATE: &str = ".update";
/// In [`UPDATE`]: the signed list of what is ready to be put in place.
const READY: &str = "ready.release";
const LOCK: &str = ".lock";

pub struct Install {
    folder: PathBuf,
    key: VerifyingKey,
    installed: Option<Release>,
    /// Held as long as this exists: one launcher at a time.
    _lock: File,
}

/// Where the bytes of a piece can be read on this disk.
struct Place {
    path: PathBuf,
    at: u64,
}

impl Install {
    /// Opens the folder, or makes it. Nothing is changed yet, not even an
    /// update that was interrupted.
    pub fn open(folder: &Path, key: VerifyingKey) -> Result<Self> {
        std::fs::create_dir_all(folder).about("make", folder)?;
        let at = folder.join(LOCK);
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&at)
            .about("open", &at)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Err(Problem::LauncherRunning),
            Err(std::fs::TryLockError::Error(e)) => return Err(e).about("lock", &at),
        }
        // A list that cannot be read is as good as none: the files are then
        // looked at themselves.
        let installed = std::fs::read(folder.join(INSTALLED)).ok();
        let installed = installed.and_then(|sealed| Release::open(&sealed, &key).ok());
        Ok(Self {
            folder: folder.to_owned(),
            key,
            installed,
            _lock: lock,
        })
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn installed(&self) -> Option<&Release> {
        self.installed.as_ref()
    }

    /// The program to start, if the game is complete: nothing is half done
    /// and every file is there in its right size.
    pub fn ready(&self) -> Option<PathBuf> {
        let installed = self.installed.as_ref()?;
        let whole = |file: &FileEntry| self.has_size(file);
        let good = !self.update_folder().join(READY).exists() && installed.files.iter().all(whole);
        good.then(|| self.path(&installed.run))
    }

    fn path(&self, path: &str) -> PathBuf {
        // Checked when the list was read: no way out of the folder.
        self.folder.join(path)
    }

    fn update_folder(&self) -> PathBuf {
        self.folder.join(UPDATE)
    }

    /// Where a new file is put together. It has the name of its contents, so
    /// what another release left there is never taken for it.
    fn part(&self, file: &FileEntry) -> PathBuf {
        let path = Hash::of(file.path.as_bytes()).to_string();
        self.update_folder()
            .join(format!("{}-{}", &path[..16], file.hash))
    }

    fn has_size(&self, file: &FileEntry) -> bool {
        let data = std::fs::metadata(self.path(&file.path));
        data.is_ok_and(|data| data.is_file() && data.len() == file.size)
    }

    /// Whether the release is installed and complete.
    pub fn is_at(&self, release: &Release) -> bool {
        let installed = self.installed.as_ref();
        installed.is_some_and(|i| i.number == release.number) && self.ready().is_some()
    }

    /// Brings the folder to a release. `thorough` reads every file that is
    /// there instead of going by the list of what is installed: "repair".
    pub fn update(
        &mut self,
        sealed: &[u8],
        from: &Download,
        thorough: bool,
        progress: &Progress,
    ) -> Result<()> {
        let release = Release::open(sealed, &self.key)?;
        self.finish(progress)?;
        if let Some(installed) = &self.installed {
            if release.number < installed.number {
                return Err(Problem::Older {
                    offered: release.number,
                    installed: installed.number,
                });
            }
        }
        let changed = self.changed(&release, thorough, progress)?;
        // Asked before anything is fetched, and again before files are moved.
        if !changed.is_empty() {
            self.not_running(&release)?;
        }
        self.clear_other_parts(&changed)?;
        self.enough_space(&changed)?;
        let missing = self.prepare(&release, &changed, progress)?;
        self.download(&release, missing, from, progress)?;

        progress.begin(Phase::Finishing, 0);
        for file in &changed {
            self.seal_part(file)?;
        }
        progress.go_on()?;
        let update = self.update_folder();
        std::fs::create_dir_all(&update).about("make", &update)?;
        write_whole(&update.join(READY), sealed)?;
        self.finish(progress)
    }

    /// The files that are not yet as the release has them.
    fn changed<'a>(
        &self,
        release: &'a Release,
        thorough: bool,
        progress: &Progress,
    ) -> Result<Vec<&'a FileEntry>> {
        // Without a list only the files themselves can say.
        let thorough = thorough || self.installed.is_none();
        progress.begin(Phase::Checking, if thorough { release.size() } else { 0 });
        let mut changed = Vec::new();
        for file in &release.files {
            let same = if thorough {
                self.has_size(file)
                    && hash_file(&self.path(&file.path), progress)? == Some(file.hash)
            } else {
                let old = self.installed.as_ref().and_then(|i| i.file(&file.path));
                old.is_some_and(|old| old.hash == file.hash) && self.has_size(file)
            };
            if !same {
                changed.push(file);
            }
        }
        Ok(changed)
    }

    /// The program of a running game cannot be written to.
    fn not_running(&self, next: &Release) -> Result<()> {
        let old = self.installed.iter().map(|release| &release.run);
        for run in old.chain([&next.run]) {
            let path = self.path(run);
            match OpenOptions::new().write(true).open(&path) {
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) if is_open(&e) => return Err(Problem::GameRunning),
                Err(e) => return Err(e).about("write to", &path),
            }
        }
        Ok(())
    }

    /// Removes what an update to another release has left.
    fn clear_other_parts(&self, changed: &[&FileEntry]) -> Result<()> {
        let update = self.update_folder();
        let wanted: HashSet<PathBuf> = changed.iter().map(|file| self.part(file)).collect();
        let entries = match std::fs::read_dir(&update) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e).about("read", &update),
        };
        for entry in entries {
            let path = entry.about("read", &update)?.path();
            if !wanted.contains(&path) {
                std::fs::remove_file(&path).about("remove", &path)?;
            }
        }
        Ok(())
    }

    fn enough_space(&self, changed: &[&FileEntry]) -> Result<()> {
        let mut needed = 0;
        for file in changed {
            let have = std::fs::metadata(self.part(file)).map_or(0, |data| data.len());
            needed += file.size.saturating_sub(have);
        }
        // Some room for what else is written meanwhile.
        let needed = if needed > 0 { needed + (64 << 20) } else { 0 };
        let free =
            fs4::available_space(&self.folder).about("ask for the space of", &self.folder)?;
        if free < needed {
            return Err(Problem::DiskFull {
                missing: needed - free,
            });
        }
        Ok(())
    }

    /// Makes the new files, with every piece in them that is on this disk
    /// already: from an update that was interrupted, or in the old files.
    /// Returns what is missing, and where it belongs.
    fn prepare(
        &self,
        release: &Release,
        changed: &[&FileEntry],
        progress: &Progress,
    ) -> Result<HashMap<Hash, (Piece, Vec<Place>)>> {
        let update = self.update_folder();
        std::fs::create_dir_all(&update).about("make", &update)?;
        progress.begin(
            Phase::Preparing,
            changed.iter().map(|file| file.size).sum::<u64>(),
        );
        // By both lists: the files may be of either, or damaged. What is read
        // is checked anyway.
        let mut had: HashMap<Hash, Vec<Place>> = HashMap::new();
        for file in self
            .installed
            .iter()
            .chain([release])
            .flat_map(|r| &r.files)
        {
            let path = self.path(&file.path);
            if !path.is_file() {
                continue;
            }
            for (at, piece) in placed(file) {
                let path = path.clone();
                had.entry(piece.hash).or_default().push(Place { path, at });
            }
        }
        let mut missing: HashMap<Hash, (Piece, Vec<Place>)> = HashMap::new();
        for file in changed {
            let path = self.part(file);
            let resumed = path.is_file();
            let part = OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(&path)
                .about("make", &path)?;
            part.set_len(file.size).about("make", &path)?;
            for (at, piece) in placed(file) {
                progress.go_on()?;
                progress.add(u64::from(piece.size));
                if resumed && read_piece(&path, at, piece).is_some() {
                    continue;
                }
                let old = had.get(&piece.hash).into_iter().flatten();
                let old = old
                    .take(4)
                    .find_map(|place| read_piece(&place.path, place.at, piece));
                if let Some(bytes) = old {
                    write_at(&part, at, &bytes).about("write", &path)?;
                } else {
                    let path = path.clone();
                    let (_, places) = missing
                        .entry(piece.hash)
                        .or_insert_with(|| (piece.clone(), Vec::new()));
                    places.push(Place { path, at });
                }
            }
        }
        Ok(missing)
    }

    fn download(
        &self,
        release: &Release,
        missing: HashMap<Hash, (Piece, Vec<Place>)>,
        from: &Download,
        progress: &Progress,
    ) -> Result<()> {
        let pieces: Vec<Piece> = missing.values().map(|(piece, _)| piece.clone()).collect();
        let bytes = pieces.iter().map(|piece| u64::from(piece.stored())).sum();
        progress.begin(Phase::Downloading, bytes);
        from.fetch(&release.packs, pieces, progress, &|piece, bytes| {
            for place in &missing[&piece.hash].1 {
                let open = OpenOptions::new().write(true).open(&place.path);
                open.and_then(|part| write_at(&part, place.at, bytes))
                    .about("write", &place.path)?;
            }
            Ok(())
        })
    }

    /// Reads a new file as a whole once more and sees that it is on the disk.
    fn seal_part(&self, file: &FileEntry) -> Result<()> {
        let path = self.part(file);
        if hash_file(&path, &Progress::default())? != Some(file.hash) {
            let _ = std::fs::remove_file(&path);
            let what = format!("the pieces of {} do not make the file", file.path);
            return Err(Problem::Server(what));
        }
        let part = OpenOptions::new().write(true).open(&path);
        part.and_then(|part| part.sync_all()).about("write", &path)
    }

    /// Puts an update in place that is ready, if there is one. Can be
    /// interrupted anywhere and called again.
    pub fn finish(&mut self, progress: &Progress) -> Result<()> {
        let update = self.update_folder();
        let ready = update.join(READY);
        let sealed = match std::fs::read(&ready) {
            Ok(sealed) => sealed,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e).about("read", &ready),
        };
        let release = match Release::open(&sealed, &self.key) {
            Ok(release) => release,
            Err(_) => {
                // Not ours, or of another time. Some of its files may be in
                // place already: from here on only the files themselves say
                // what is there.
                let list = self.folder.join(INSTALLED);
                if list.exists() {
                    std::fs::remove_file(&list).about("remove", &list)?;
                }
                self.installed = None;
                return std::fs::remove_file(&ready).about("remove", &ready);
            }
        };
        progress.begin(Phase::Finishing, 0);
        self.not_running(&release)?;
        // The program first: if it was started this very moment, nothing has
        // been changed under it.
        let program = |file: &&FileEntry| file.path != release.run;
        let mut files: Vec<&FileEntry> = release.files.iter().collect();
        files.sort_by_key(program);
        for file in files {
            let part = self.part(file);
            if !part.exists() {
                continue;
            }
            let to = self.path(&file.path);
            if let Some(folder) = to.parent() {
                std::fs::create_dir_all(folder).about("make", folder)?;
            }
            patiently(|| std::fs::rename(&part, &to)).about("replace", &to)?;
        }
        let old = self.installed.iter().flat_map(|release| &release.files);
        let kept: HashSet<String> = release
            .files
            .iter()
            .map(|file| file.path.to_lowercase())
            .collect();
        for file in old.filter(|file| !kept.contains(&file.path.to_lowercase())) {
            let path = self.path(&file.path);
            match patiently(|| std::fs::remove_file(&path)) {
                Err(e) if e.kind() != ErrorKind::NotFound => Err(e).about("remove", &path)?,
                _ => {}
            }
        }
        write_whole(&self.folder.join(INSTALLED), &sealed)?;
        self.installed = Some(release);
        // The list goes first: without it, what else is there is only rubbish.
        std::fs::remove_file(&ready).about("remove", &ready)?;
        let _ = std::fs::remove_dir_all(&update);
        Ok(())
    }
}

/// Fetches a single file of a release to a place of its own: the launcher.
pub fn fetch_file(
    release: &Release,
    file: &FileEntry,
    from: &Download,
    to: &Path,
    progress: &Progress,
) -> Result<()> {
    let out = File::create(to).about("make", to)?;
    out.set_len(file.size).about("make", to)?;
    let mut places: HashMap<Hash, Vec<u64>> = HashMap::new();
    let mut pieces = Vec::new();
    for (at, piece) in placed(file) {
        let places = places.entry(piece.hash).or_default();
        if places.is_empty() {
            pieces.push(piece.clone());
        }
        places.push(at);
    }
    let bytes = pieces.iter().map(|piece| u64::from(piece.stored())).sum();
    progress.begin(Phase::Downloading, bytes);
    // One at a time: they share the place in the file.
    let out = std::sync::Mutex::new(out);
    from.fetch(&release.packs, pieces, progress, &|piece, bytes| {
        let out = out
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for at in &places[&piece.hash] {
            write_at(&out, *at, bytes).about("write", to)?;
        }
        Ok(())
    })?;
    let out = out
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    out.sync_all().about("write", to)?;
    if hash_file(to, &Progress::default())? != Some(file.hash) {
        let what = format!("the pieces of {} do not make the file", file.path);
        return Err(Problem::Server(what));
    }
    Ok(())
}

/// The hash of a file on this disk, if it can be read.
pub fn hash_of(path: &Path) -> Option<Hash> {
    hash_file(path, &Progress::default()).ok().flatten()
}

/// The pieces of a file with where each begins in it.
fn placed(file: &FileEntry) -> impl Iterator<Item = (u64, &Piece)> {
    file.pieces.iter().scan(0, |at, piece| {
        let begins = *at;
        *at += u64::from(piece.size);
        Some((begins, piece))
    })
}

/// A piece from the disk, if it is what it should be.
fn read_piece(path: &Path, at: u64, piece: &Piece) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut bytes = vec![0; piece.size as usize];
    file.read_exact(&mut bytes).ok()?;
    (Hash::of(&bytes) == piece.hash).then_some(bytes)
}

fn write_at(mut file: &File, at: u64, bytes: &[u8]) -> std::io::Result<()> {
    file.seek(SeekFrom::Start(at))?;
    file.write_all(bytes)
}

/// `None` if the file cannot be read: damaged like any other.
fn hash_file(path: &Path, progress: &Progress) -> Result<Option<Hash>> {
    let Ok(mut file) = File::open(path) else {
        return Ok(None);
    };
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        progress.go_on()?;
        match file.read(&mut buffer) {
            Ok(0) => return Ok(Some(Hash(*hasher.finalize().as_bytes()))),
            Ok(read) => {
                hasher.update(&buffer[..read]);
                progress.add(read as u64);
            }
            Err(_) => return Ok(None),
        }
    }
}

/// Writes a file so that it is there as a whole or not at all.
fn write_whole(path: &Path, bytes: &[u8]) -> Result<()> {
    let new = path.with_extension("new");
    let write = || {
        let mut file = File::create(&new)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        patiently(|| std::fs::rename(&new, path))
    };
    write().about("write", path)
}

/// Virus scanners hold on to new files for a moment.
fn patiently(act: impl Fn() -> std::io::Result<()>) -> std::io::Result<()> {
    for _ in 0..20 {
        match act() {
            Err(e) if in_use(&e) => std::thread::sleep(Duration::from_millis(100)),
            done => return done,
        }
    }
    act()
}

/// Somebody has the file open. A running program that is written to is
/// "being used by another process" (32) on Windows, "text file busy" elsewhere.
fn is_open(error: &std::io::Error) -> bool {
    error.kind() == ErrorKind::ExecutableFileBusy
        || (cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33)))
}

/// Replacing or removing such a file is "access denied" on Windows.
fn in_use(error: &std::io::Error) -> bool {
    is_open(error) || error.kind() == ErrorKind::PermissionDenied
}
