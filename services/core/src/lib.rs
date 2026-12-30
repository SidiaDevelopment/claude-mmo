//! The core: authoritative 20 Hz simulation of the maps it hosts.
//!
//! How the parts fit together (docs/architecture.md, sections 4 and 5):
//!
//! * [`sim`] owns all game state and runs on its own thread. It talks to the
//!   rest only through channels and never waits for anything.
//! * [`persistence`] runs the database work the simulation asks for and sends
//!   the outcomes back. [`store`] holds the SQL.
//! * [`grpc`] serves `CoreControl` (called by world) and `CoreLink` (called
//!   by gateways) and turns requests into simulation commands.
//! * [`world`] keeps the core registered with the world service, releases
//!   characters that left and asks for transfers to other maps.
//! * [`area`] is what the simulation gets if the core runs one area of a large
//!   map: the shared clock, the handing over of characters, and [`border`], the
//!   line to the cores of the other areas. [`border_link`] is that line over
//!   gRPC.
//! * [`keeper`] is the line to the service that has and writes all items and gold.
//! * [`social`] learns from the social service who is in a party.
//! * [`reload`] reads changed stories while the core runs, for development.
//! * [`service`] starts and stops all of it.

pub mod area;
pub mod border;
pub mod border_link;
pub mod config;
pub mod grpc;
pub mod keeper;
pub mod persistence;
pub mod reload;
pub mod service;
pub mod sim;
pub mod social;
pub mod stats;
pub mod store;
pub mod world;
