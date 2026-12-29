# Building

## Problems

### cargo waits for "file lock on build directory"

**Cause:** another agent is building in the same target directory.
**Fix:** use one of your own for every cargo command:
`CARGO_TARGET_DIR=D:/MMO/target-agents/<your name>`. Two commands of your
own in the same directory also wait for each other, so do not start a
second build while one runs in the background.

### An API of a library is not what you remember

**Cause:** the versions here are newer than most of what is written about
them (wgpu 30, winit 0.30, egui 0.38, kira 0.12).
**Fix:** read the source under `~/.cargo/registry/src/` after a
`cargo fetch`. In Git Bash that folder is
`"$USERPROFILE"/.cargo/registry/src/*/<crate>-<version>`; `~` does not find
it. [engine.md](engine.md) lists what was found for egui.

### clippy fails on something that is not an error

**Cause:** the lints run with `-D warnings`, and deprecations count.
**Fix:** take what clippy proposes. Two that came up: `Id::new` of egui is
deprecated (`Id::unique`), and `push_str("\n")` wants `push('\n')`.

### The linker fails with `LNK1140: limit exceeded for program database`

Seen once while several agents were linking at the same time.
**Fix:** run the same `cargo build` again; nothing has to be cleaned.

### Something is "not `Send`" deep inside a large struct

Seen when a scenery was to be built on another thread: the compiler names
the `Rc` or `Cell` at the end of a long chain of "required because it
appears within".
**Fix:** read the last "within the type" lines first, they name the field.
`Rc` of something that is only read becomes `Arc`; a `Cell` or `RefCell` is
`Send` already and can stay; what is truly per window (counters that every
frame changes and all maps share) is better taken out of the struct and
handed to the function that draws.

### The build fails with "There is not enough space on the disk" (os error 112)

Seen with a dozen target directories of agents on `D:` (2 to 38 GB each).
The compiler then also dies with `STATUS_ACCESS_VIOLATION` or "IO failure
on output stream"; those are the same thing. A target directory with
everything in it (client, editor, core, bots, their tests) is 15 to 20 GB.
**Fix:** `df -h /d`. Delete your own target directory if it is half
written and build again; never somebody else's. Tell the lead.
`CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0` and
`CARGO_PROFILE_TEST_DEBUG=0` from the start make one much smaller.

### A build says "Finished" and the program is the old one

Seen: a copy of the sources (made with `git archive` to build the state
before a change) was built into the same target directory as the
worktree. Both trees have the same names for cargo, and it compares
times: whichever was built last makes the other one look up to date, and
`debug/*.exe` stays what the last real build made.
**Fix:** a target directory of its own for every copy of the sources. If
it happened: `cargo clean -p <crate>` for the crates that differ, then
build. `cmp` of two programs shows whether they are the same.

### `cargo fmt` fails with os error 1224

**Cause:** another program (an editor, a search index) has the file mapped.
**Fix:** run it again.

## Tips

### Lint and test one crate

`cargo clippy -q -p <crate> --all-targets -- -D warnings` and
`cargo test -q -p <crate>`. Piping the build through
`grep -E "^(error|warning)" -A12` keeps the output short.

### A dependency with native code

`intel_tex_2` (BC7) brings ready-made object files and needs no compiler
of its own. A crate that compiles C or C++ needs the MSVC tools, which are
installed.

### The disk fills up with build folders

**Problem.** A build ends with `There is not enough space on the disk (os
error 112)`, a compiler panic while writing a file, or `git` cannot write
an object. Every agent has a target folder of its own under
`target-agents/`, 5 to 40 GB each, and nobody removes them.

**Fix.** `du -sh D:/MMO/target-agents/*`, then delete the folders of agents
that are finished (never one of an agent that may still run). When you
finish, say in your report that your target folder can be deleted, or
delete it yourself.

Measured in one `target/debug` of 91 GB: `incremental` 47, `.pdb` 17, `.rlib` 16.
`docker system df` shows the build cache of the images (21 GB) as well. File sizes
can mislead: a sparse file says 512 GB and takes 1.6.

### Problem: a chain of commands merged although a test failed

**Cause:** `cargo test ... | grep "test result"; git commit && git merge`:
the pipe ends with grep's exit code and `;` goes on whatever happened, so
a failed test did not stop the merge.
**Fix:** run the tests in a call of their own and read the result before
the call that commits and merges.

### Waiting for a word in a build log stops at once

**Cause:** cargo prints `Compiling thiserror`, which contains "error".
**Fix:** look for `^error` or `error:` and for `Finished`.

### Problem: core and world restart forever after Docker was restarted

**Cause:** `data/` is mounted from the working copy, the programs are in the
image. A running server has read its data long ago; after a restart the old
program reads the new files and refuses a field that it does not know.
**Fix:** `scripts\mmo.ps1 up` builds the images again.

### Give the space of Docker's disk back to Windows

`docker builder prune -af` frees it inside only. Then trim
(`docker run --rm --privileged --pid=host ubuntu:24.04 nsenter -t 1 -m -- fstrim -av`),
`docker desktop stop`, `wsl --shutdown`, and in an elevated `diskpart`:
`select vdisk`, `attach vdisk readonly`, `compact vdisk`, `detach vdisk` for
`%LOCALAPPDATA%\Docker\wsl\disk\docker_data.vhdx`. 32 GB became 4.
What is not in `.dockerignore` is stored again with every build.

## Test several crates in one command, not in several

`cargo test -p a` and `cargo test -p b` can each build the shared crates again: with
other packages, dependencies get other features. Four such commands after one
`cargo test --no-run -p a -p b -p c -p d` rebuilt the engine for many minutes and
waited for each other. One `cargo test -p a -p b -p c -p d` used what was there and
took two minutes. A release build at the same time makes both much slower.
