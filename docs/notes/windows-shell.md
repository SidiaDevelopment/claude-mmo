# The shell on this machine

Windows 11. The Bash tool is Git Bash; PowerShell is 5.1.

## Problems

### Python (or node) cannot open a `/tmp/...` file

**Cause:** Git Bash turns `/tmp` into a Windows path only in arguments,
not inside a script or a heredoc.
**Fix:** use paths relative to the folder you are in, or `C:/...`, or pass
the path as an argument.

### `rm` with a variable as its target is refused

**Cause:** a safety check of the harness.
**Fix:** write the path out. Do not work around it.

### `~/.cargo` is not found

**Fix:** `"$USERPROFILE"/.cargo`.

### `sed -i` with quotes in the pattern goes wrong

**Fix:** for anything beyond one plain word, change files with a small
Python script that asserts the old text is there before replacing it:
`assert old in s` catches a patch that no longer fits.

### A file written with `std::fs::copy` keeps the time of its source

**Cause:** Windows copies the time of the last change with the file.
**Fix:** whoever wants a watcher to see the copy reads the bytes and writes
them (`std::fs::write`), or compares the size as well as the time.

### A build ran for minutes and the program is the old one

**Cause:** `CARGO_TARGET_DIR` was set with `export` in an earlier call of
the Bash tool. Each call is a new shell: the next `cargo build` went to
`target/` of the worktree, a full build, and the program under
`target-agents/<name>` stayed as it was.
**Fix:** write `CARGO_TARGET_DIR=...` in every call that runs cargo.

### Quotes inside a command for `ssh`, `docker exec` and the like disappear

**Cause:** PowerShell 5.1 drops double quotes inside an argument for a program.
**Fix:** no double quotes in it, or send a script file. Binary data must not go
through a PowerShell pipe either (`docker save | ssh`): write a file and `scp`.

### `ssh` in Git Bash is refused where it works in PowerShell

**Cause:** they are two programs; only that of Windows asks its SSH agent for keys.
**Fix:** `/c/Windows/System32/OpenSSH/ssh.exe`.

### A script stops at the first line that cargo prints

`.\scripts\x.ps1 *> log` in Windows PowerShell 5.1 turns what a program writes to stderr into
errors, and with `$ErrorActionPreference = "Stop"` the first "Compiling ..." ends the script
(`NativeCommandError`). Redirect outside: from Git Bash
`powershell -NoProfile -ExecutionPolicy Bypass -File scripts/x.ps1 up > log 2>&1`.

## Tips

### Many edits at once

A Python heredoc with a list of `(old, new)` pairs per file, each checked
with `assert old in s`, changes a dozen places in one call and fails
loudly on the first that does not match. Write files with `newline='\n'`.

### Long commands

Anything over about two minutes belongs in the background
(`run_in_background`); the result arrives by itself. Do not poll.

### Python with numpy

The Python on the path has no numpy. Blender's has:
`"/c/Program Files/Blender Foundation/Blender 5.2/5.2/python/bin/python.exe" -I -B script.py`
runs a script that reads models with the modules of `tools/blender`
without starting Blender (`-B` leaves no `__pycache__` in the repository).

### No sound, no windows

`MMO_SILENT=1` for every run of the client, the editor, the demo and the
tests. Scripted runs are hidden; never `--show`.

### Cropping or converting a picture

Python here may have no Pillow, and `ffmpeg` may not be on the path. In PowerShell,
`Add-Type -AssemblyName System.Drawing` with `Bitmap` and
`Graphics.DrawImage(image, to, from, 'Pixel')` cuts a piece out of a screenshot.
