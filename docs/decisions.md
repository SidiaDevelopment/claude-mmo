# Decisions

Choices that fill gaps in the brief or depart from it, with the reason.

1. **Loot drops become items only when picked up.** A drop on the ground
   lives in the core's memory; the item row and its audit row are created in
   one transaction at pick-up, keyed by the drop's id (`minted_from`,
   unique). Reason: a core killed mid-loot can then never leave an item
   without owner or create one twice. Cost: drops on the ground are lost if
   the core crashes.

2. **Gateway to core traffic uses one gRPC stream per gateway per core**,
   including movement. Movement between client and gateway is unreliable
   datagrams as required; between gateway and core it rides the reliable
   internal stream. Reason: both sit on the same private network, and it
   keeps tonic as the only service-to-service transport.

3. **Gameplay payloads cross gRPC as opaque postcard bytes** rather than
   being redefined in protobuf. Reason: one definition of client messages
   (the `protocol` crate); the core still validates them itself.

4. **Text keys (`"wolf"`, `"rusty_sword"`) identify data entries** in files,
   the database and the protocol. Reason: readable data and audit rows;
   the size cost is negligible at this scale.

5. **TOML for data files.** Reason: easy to edit by hand without knowing Rust.

6. **sqlx without compile-time query macros.** Reason: the workspace and the
   Docker image build without a running database. Queries are exercised by
   integration tests instead.

7. **Health checks are a `healthcheck` argument of each binary** (asking its
   own gRPC health service). Reason: the runtime images stay minimal, with no
   curl or shell tooling needed.

8. **The development CA's private key is discarded** after signing the
   server certificate. Reason: a trusted root whose key does not exist cannot
   be misused. Cost: adding a host name means regenerating all three files.

9. **protoc is found through a local, uncommitted `.cargo/config.toml`** on
   the development machine (`PROTOC=...`), because shells opened before the
   install do not see the new PATH entry. In Docker it comes from the
   distribution package.

10. **Destroying an item is part of the MVP** (not listed in the brief).
    Reason: without stacking, a 30-slot bag fills up during play and there
    would be no way to make room.
