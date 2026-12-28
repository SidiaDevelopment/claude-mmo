//! The launcher replaces itself. A running program cannot be written to on
//! Windows, but it can be renamed: it steps aside, the new one takes its
//! name and is started.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use patch::release::FileEntry;
use patch::{install, Download, Progress, Release};

fn aside(program: &Path) -> PathBuf {
    program.with_extension("old")
}

/// Removes the launcher that was replaced, once it has ended.
pub fn clean_up() {
    let Ok(program) = std::env::current_exe() else {
        return;
    };
    let old = aside(&program);
    if !old.exists() {
        return;
    }
    std::thread::spawn(move || {
        for _ in 0..50 {
            if std::fs::remove_file(&old).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    });
}

/// The launcher of a release, if it is another than this one.
pub fn newer(release: &Release) -> Option<&FileEntry> {
    let program = std::env::current_exe().ok()?;
    let new = release.launcher.as_ref()?;
    (install::hash_of(&program)? != new.hash).then_some(new)
}

/// Fetches the new launcher, takes its place and starts it. When this fails,
/// the old one is still there and works.
pub fn replace(
    release: &Release,
    new: &FileEntry,
    from: &Download,
    progress: &Progress,
) -> Result<(), String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let fetched = program.with_extension("new");
    let result = install::fetch_file(release, new, from, &fetched, progress)
        .map_err(|e| e.to_string())
        .and_then(|()| exchange(&program, &fetched).map_err(|e| e.to_string()));
    if let Err(why) = result {
        let _ = std::fs::remove_file(&fetched);
        return Err(why);
    }
    Command::new(&program)
        .args(std::env::args_os().skip(1))
        .arg("--replaced")
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn exchange(program: &Path, new: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(new, std::fs::Permissions::from_mode(0o755))?;
    }
    let old = aside(program);
    if old.exists() {
        std::fs::remove_file(&old)?;
    }
    std::fs::rename(program, &old)?;
    std::fs::rename(new, program).inspect_err(|_| {
        let _ = std::fs::rename(&old, program);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_new_program_takes_the_place_or_the_old_one_stays() {
        let folder = std::env::temp_dir().join(format!("mmo-itself-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (program, new) = (folder.join("l.exe"), folder.join("l.new"));
        std::fs::write(&program, b"old").unwrap();
        assert!(exchange(&program, &new).is_err());
        assert_eq!(std::fs::read(&program).unwrap(), b"old");
        std::fs::write(&new, b"new").unwrap();
        // One from the time before is still there.
        std::fs::write(aside(&program), b"older").unwrap();
        exchange(&program, &new).unwrap();
        assert_eq!(std::fs::read(&program).unwrap(), b"new");
        assert_eq!(std::fs::read(aside(&program)).unwrap(), b"old");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
