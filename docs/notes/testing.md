# Testing

The rules are in `CLAUDE.md`: never the full suite unasked, test what
changed, do not rerun to see green, say what was not tested.

## Problems

### `bots --test thin` fails inside `scripts\mmo.ps1 check`

Seen: all four tests fail with "certs/server.pem is missing" or "cannot
load the CA file certs/ca.pem", in a worktree and once on `main` right
after a merge. `cargo test -p bots --test thin` on `main` then passed.
**Cause:** `certs/` is not checked in, so a worktree has none. Why it also
failed on `main` inside the check is not known.
**Fix:** this is not your change. Report it, with the output. In a
worktree, the tests that need certificates can only pass on `main`.

### A test compares two materials or textures and they differ after a load

**Cause:** a picture that is read from a file carries how it is imported
(`TextureData::import`), and that is part of what makes two pictures equal.
Two pictures from files are equal if the bytes of the files are; a file
with other bytes that shows the same is another picture.
**Fix:** read both the same way, or give both the same
`with_import(..)`. The size limit is not carried: the picture has the
smaller size from the start. A picture from a file and one made in memory
are compared by their pixels.

### A test wants to know that a picture was not decoded

`TextureData::is_decoded()` of that picture. Do not use the count
`TextureData::decoded()` in a test: tests run at the same time. In the unit
tests of the engine a model's pictures may be decoded when it is loaded,
because other tests there make a graphics device (see `decode_ahead`); the
tests under `crates/engine/tests` never have one.

### A test that fails on `main` too

Seen: `effect_pass::the_layout_fits_the_vertex` still expected the size a
struct had before decals were added, and nobody had run `cargo test -p
engine` since.
**Fix:** before you take a failure for your own, look at what the test
checks and at `git log` of the file. If it is plainly out of date and
small, correct it and say so in the report; otherwise report it.

## Tips

### What a player sees at the start, with a script

With `--script` the client waits for the town before its first frame, so
pictures are the same every time. `MMO_LOADING=background` turns that off:
the intro comes first (a `screenshot` followed by `wait 0.27`, several times,
shows its stages), a map that is entered meanwhile waits for its end, and
after `enter` the picture for the next start is
written to the folder of the import (`backdrop.png`). `MMO_LAPS=1` prints
`at start first frame`, `at start town shown` and `at start intro over`.
`--play` has no intro.
With `--account` the character is selected until the intro is nearly over, and
`expect map` fails at once on that screen: `wait 4` first.

### What `check` runs last is not run after a failure

`scripts\mmo.ps1 check` stops at the first failing test. Say in the report
which tests did not run because of that.

### Tests never compress pictures

Compression needs a folder to keep its results in, and only the client and
the editor set one. Tests see pictures as they are, so numbers of bytes in
tests stay exact. A test that gives a folder itself (`Mips::imported`)
gets the picture as it is the first time, and the kept one after
`import::wait()`.
