# MMO

A small 3D MMORPG in Rust. Start with [README.md](README.md),
[docs/architecture.md](docs/architecture.md) and, before delegating work,
[docs/agent-guide.md](docs/agent-guide.md).

## Notes for agents

- **[docs/notes/](docs/notes/README.md) is where agents write down what
  they learn**: problems with their cause and their fix, and tips and
  tricks. Look there before you start and when something goes wrong; the
  hardship you meet has probably been met before.
- **Add to it without being asked**, before you finish: a problem that cost
  you time, a tool that behaved unexpectedly, a faster way to do something
  common, a check that fails for reasons of its own. Correct or delete what
  turns out to be wrong. Say so in every brief.

## Platforms

- **No web build and no phone build (Android, iOS) is wanted.** Do not keep
  code, dependencies or designs compatible with them, and do not give up or
  weaken a feature for their sake (compute shaders, native threads, blocking
  calls, direct file access, QUIC and desktop graphics limits are all fine).
  Do not raise them as a concern in plans or reviews.

## Testing

- **Never run the full test suite unless the user explicitly asks for it.**
  That means `scripts\mmo.ps1 check-full`, `bots suite`, long load runs
  (for example 200 bots for 10 minutes) and `cargo test --workspace`.
  This also applies to subagents: say so in every brief.
- **Test the parts that changed instead.** Build and run the tests of the
  crates that were touched (`cargo test -p <crate>`), and at most the single
  bots check that covers the change (`bots check <name> --test`).
- `scripts\mmo.ps1 check` is the quick check (format, compile, lint, fast
  tests; a few minutes, no Docker). It is fine to run after a change.
- Do not rerun a check only to see it pass again, and do not chase an
  occasional failure with reruns: report it.
- When something was not tested, say so plainly in the report.

## Worktrees

- **An agent that worked in its own git worktree removes it when it is
  done.** Once the work is committed and merged or handed over, run
  `git worktree remove <path>` from `D:/MMO` (this deletes the folder and
  unregisters it). Say so in every brief that gives an agent a worktree.
- Remove only your own worktree, never one another agent may still be
  using. If it still holds uncommitted or unmerged work, do not force the
  removal: leave it and say so in the report.

## Windows on the user's screen

- Scripted client runs (`mmo-client --script ...`) are hidden by default.
  Do not pass `--show`, and do not run `client\scripts\os-input.ps1` (it
  opens two visible windows and sends real mouse and keyboard input),
  unless the user asks for it.

## Sound

- Nothing an agent starts may make a sound on the user's PC. Set
  `MMO_SILENT=1` in the environment for every run of the client, the engine
  demo and the tests (the engine then never opens an audio device).
  Scripted client runs are silent by themselves; do not rely on that alone.
- Never start the client or the showcase without `--script` (that is the
  normal, audible, visible game) unless the user asks for it.
