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

### `cargo test -p bots`: the four tests of `thin.rs` fail in a new worktree

**Cause:** there is no `certs/ca.pem`; it is made by `scripts\mmo.ps1 up` and not checked in.

### `scripts\areas-test.ps1 up` while another agent uses it

**Cause:** ports and the database `mmo_test_areas` are the same for all worktrees, and `up`
makes the database anew. It does not see a stack that was started from another worktree.
**Fix:** first `netstat -ano | grep ":22051 "`; if something listens there, wait.

### `bots suite` leaves out `transfer`

It goes from map to map through a portal, and `world` has none. It is run again as soon as the
start map has one.

### The character dies in the middle of a script about the large map

**Cause:** in the showcase the monsters of `world` fight back. `cue calm` before the pictures,
`cue level_up` to fill the health.

### `bots check quests` takes over an hour, and stops at the crew

**Cause:** the bot waits for people who sleep, and a day of the world is 60 real minutes. On
the large map the camp of the crew is 300 m from the town: a bot that dies there comes back to
the town and attacks whatever it sees on the way, so 30 minutes were not enough (3 of 5
bandits). `Fighter` with a home far away would have to walk there first.
**Fix:** none yet. The steps before it (flour, wolves, pelt, trap, fire) pass.

### `bots check social`: "Anna got [20, 20] for her kills"

**Cause:** those who wait at `places::NEAR_THE_WOLVES` are killed there while Anna hunts, and the
dead do not share. Look at `hp` in `characters`: it is 0.
**Fix:** none yet; the others need a safer place or more health.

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

### Tip: look at a small egui window without opening it

`egui_kittest` (with the feature `wgpu`) draws a `Ui` into a picture.
`launcher/src/window/tests.rs` does it for every state of the launcher; the
black edge in the pictures is of the test, not of the window.

### Tip: try the launcher without a window

`mmo-launcher --no-window --folder F --url http://127.0.0.1:8090 --channel next`
against `mmo-release serve releases`. Keep `F` outside of the repository, or
the game finds `assets` up to three folders above and does not use its
bundles. `MMO_RELEASE_KEYS=<folder>` makes `mmo.ps1 release` use throwaway keys.

### A server to try `mmo.ps1 server` on, without having one

Run Ubuntu 24.04 with `docker.io docker-compose-v2 openssh-server` as a
`--privileged` container with a volume at `/var/lib/docker`, and map its ports to
others than those of the dev backend. `MMO_RELEASE_KEYS` and `MMO_SSH_CONFIG` name
throwaway keys and an SSH configuration of its own. After `server setup localhost`,
set `MMO_SITE=http://localhost` and `PUBLIC_GATEWAY_ADDR` in its `.env`: Caddy
cannot get a public certificate there. `docker stats` shows 0 B in it; use `ps`.

### A scripted skill does nothing right after a map change

Every skill is blocked for its full cooldown after a portal or `cue story_go`.
Use `wait_until skill_ready N`, or wait that long for the secret one (`skill 0`),
and check with `expect not refused ready`.
