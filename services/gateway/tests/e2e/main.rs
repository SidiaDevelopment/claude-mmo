//! End-to-end tests: the real login, world and gateway services over real
//! sockets and a real database, with a fake core and a minimal QUIC client.

#[path = "../../../world/tests/support/database_trouble.rs"]
mod database_trouble;
#[allow(dead_code)]
#[path = "../../../world/tests/support/fake_core.rs"]
mod fake_core;
#[allow(dead_code)]
#[path = "../../../login/tests/support/https.rs"]
mod https;
#[path = "../../../world/tests/support/isolated.rs"]
mod isolated;

mod characters;
mod failures;
mod fake_edge;
mod hostile;
mod play;
mod sessions;
mod social;
mod support;
mod transfer;
