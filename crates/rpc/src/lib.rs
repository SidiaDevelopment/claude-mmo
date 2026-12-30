//! Generated gRPC types for service-to-service calls. The source of truth is
//! the `proto/` directory; only the lead changes it.

// The generated code refers to other packages by their full path, so the
// module tree mirrors the protobuf package names.
#[allow(clippy::all, missing_docs)]
mod mmo {
    pub mod login {
        pub mod v1 {
            tonic::include_proto!("mmo.login.v1");
        }
    }
    pub mod world {
        pub mod v1 {
            tonic::include_proto!("mmo.world.v1");
        }
    }
    pub mod core {
        pub mod v1 {
            tonic::include_proto!("mmo.core.v1");
        }
    }
    pub mod edge {
        pub mod v1 {
            tonic::include_proto!("mmo.edge.v1");
        }
    }
    pub mod chat {
        pub mod v1 {
            tonic::include_proto!("mmo.chat.v1");
        }
    }
    pub mod social {
        pub mod v1 {
            tonic::include_proto!("mmo.social.v1");
        }
    }
    pub mod keeper {
        pub mod v1 {
            tonic::include_proto!("mmo.keeper.v1");
        }
    }
}

pub use mmo::chat::v1 as chat;
pub use mmo::core::v1 as core;
pub use mmo::edge::v1 as edge;
pub use mmo::keeper::v1 as keeper;
pub use mmo::login::v1 as login;
pub use mmo::social::v1 as social;
pub use mmo::world::v1 as world;

/// Metadata key that carries the shared internal secret on every call.
pub const SECRET_HEADER: &str = "x-internal-secret";
