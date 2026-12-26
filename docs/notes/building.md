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

### "There is not enough space on the disk"

**Cause:** a target directory with everything in it (client, editor, core,
bots, their tests) is 15 to 20 GB, and several agents build at once.
**Fix:** `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0` and
`CARGO_PROFILE_TEST_DEBUG=0` from the start make it much smaller. Look at
`df -h /d` before a large build, and delete only your own target directory.

## Tips

### Lint and test one crate

`cargo clippy -q -p <crate> --all-targets -- -D warnings` and
`cargo test -q -p <crate>`. Piping the build through
`grep -E "^(error|warning)" -A12` keeps the output short.

### A dependency with native code

`intel_tex_2` (BC7) brings ready-made object files and needs no compiler
of its own. A crate that compiles C or C++ needs the MSVC tools, which are
installed.
