//! Generated gRPC types for service-to-service calls. The source of truth is
//! the `proto/` directory; only the lead changes it.

pub mod login {
    tonic::include_proto!("mmo.login.v1");
}
pub mod world {
    tonic::include_proto!("mmo.world.v1");
}
pub mod core {
    tonic::include_proto!("mmo.core.v1");
}

/// Metadata key that carries the shared internal secret on every call.
pub const SECRET_HEADER: &str = "x-internal-secret";
