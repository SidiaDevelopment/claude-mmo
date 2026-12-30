fn main() -> Result<(), Box<dyn std::error::Error>> {
    let protos = [
        "../../proto/login.proto",
        "../../proto/world.proto",
        "../../proto/core.proto",
        "../../proto/edge.proto",
        "../../proto/chat.proto",
        "../../proto/social.proto",
        "../../proto/keeper.proto",
    ];
    for p in protos {
        println!("cargo:rerun-if-changed={p}");
    }
    tonic_prost_build::configure().compile_protos(&protos, &["../../proto"])?;
    Ok(())
}
