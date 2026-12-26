# Working guide for implementation agents

You are one of several agents building this project in parallel. A lead
integrates the work. The owner of the project does not read code, so
automated tests are the only review: test what matters, especially failure
paths.

## Read first

1. `docs/architecture.md` — the design you implement. If you think it is
   wrong or incomplete, say so in your report; do not silently diverge.
2. The contract files named in your brief.

[notes/](notes/README.md) holds what agents before you learned: problems
with their fix, tips and tricks. Read the pages for your area first, and add
what you learn before you finish.

## Ownership

* You may create and edit files only in the directories your brief gives you.
* **Never edit**: `crates/protocol`, `crates/rpc`, `proto/`, `migrations/`,
  `crates/gamedata`, `crates/svc-common`, `docs/architecture.md`, the root
  `Cargo.toml`, `compose.yaml`, `docker/`, `scripts/`, or another agent's
  directory. If you need a change there, finish what you can and describe
  the exact change in your report.
* Add dependencies in your own crate's `Cargo.toml`. Use
  `name.workspace = true` for anything already in the root
  `[workspace.dependencies]`; otherwise pin a version in your own crate.
* Do not run `git commit`, `git add`, `git stash`, `git checkout` or anything
  else that changes repository state. The lead commits.
* Do not install software or change system settings. Do not push or publish.

## Environment (Windows 11, PowerShell or Git Bash)

* **Phase 2 work happens in `D:/MMO`** (git branch `phase2`). The
  folder `D:/MMO` is the MVP being stabilised: do not edit anything there.
* Never use common file names in the shared scratchpad; keep temporary
  files in a folder named after your agent.

* Rust 1.99.1 (pinned in `rust-toolchain.toml`). `protoc` is configured
  through `.cargo/config.toml`; you do not need to do anything.
* **Use your own build directory** so parallel agents do not block each
  other: set `CARGO_TARGET_DIR=D:/MMO/target-agents/<your agent name>` for
  every cargo command (the name is in your brief). All agent builds live
  under that one folder, so it can be deleted in one go; do not create
  `target-<name>` folders in the repository root.
* Library versions on this machine are newer than you may remember. Before
  using an API you are not sure of, read the real source under
  `~/.cargo/registry/src/` (after a first `cargo build` or `cargo fetch`) or
  the crate's docs. Prefer the newest stable release; do not use
  pre-releases unless a required library forces it.
* PostgreSQL 17 runs in Docker on `127.0.0.1:5432`, user `mmo`, password in
  `D:/MMO/.env` (`POSTGRES_PASSWORD`). **Do not use the database `mmo`**; it
  holds development data. Use your own test database
  `mmo_test_<your agent name>`: 
  `DATABASE_URL=postgres://mmo:<password>@127.0.0.1:5432/mmo_test_<name> cargo run -p migrate`
  creates it and applies the schema. sqlx's `#[sqlx::test]` (which creates a
  throwaway database per test from `DATABASE_URL`) is also fine.
* The internal secret for local runs is `INTERNAL_SECRET` in `.env`.
  Development certificates are in `certs/` (`ca.pem`, `server.pem`,
  `server.key`), valid for `localhost`, `127.0.0.1`, `::1`.
* Do not stop or remove Docker containers you did not start. Stop every
  process you start before you finish.
* If you run services natively for a test, use non-default ports (add an
  offset of your choosing) so you do not collide with other agents.

## Code rules

* No `unsafe` (the workspace forbids it).
* No panics on input that comes from a client, another service or the
  database: no `unwrap`/`expect`/indexing on such data. `expect` is fine for
  programmer errors and at startup for configuration.
* SQL uses `sqlx::query` / `query_as` / `query_scalar` functions with bound
  parameters, never the `query!` macros and never string-built SQL.
* Services log with `tracing`, read configuration through `svc_common`, and
  start `main` with `svc_common::maybe_run_healthcheck(port)`.
* Build only what your brief asks for: no stubs or placeholders for other
  agents' parts.
* `cargo clippy --all-targets -- -D warnings` clean for your crates, and
  `cargo fmt`.
* Keep modules small and named for what they do; comment the *why* of
  anything non-obvious. The code will be extended in phase 2.

## Report

End with a report containing exactly:

1. **Built**: what exists now, by file or module.
2. **Ran**: the exact commands you ran to verify, and what you saw (test
   counts, key output lines). Only claim what you ran.
3. **Not done / not tested**: anything missing, flaky, assumed or skipped.
4. **Contract changes needed**: exact changes to files you do not own, if any.
5. **Public surface**: for libraries, the main types and functions others
   will call, with one line each.
