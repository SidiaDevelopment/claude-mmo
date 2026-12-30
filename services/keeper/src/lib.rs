//! The keeper of items and gold: the only service that writes them. See
//! docs/architecture.md, section 5.

pub mod book;
mod deals;
pub mod ledger;
mod requests;
pub mod service;
pub mod write;
