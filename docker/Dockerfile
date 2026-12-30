# syntax=docker/dockerfile:1.7
# One Dockerfile for every backend service. Build one with `--target <name>`:
# login, gateway, world, keeper, core, social, chat, migrate. Compose does this for you.

FROM rust:1.99.1-bookworm@sha256:e6f2cff35d0f309acf8433b4f05878ed77092602c5065cc81801177da0bb3a9c AS build
RUN apt-get update \
 && apt-get install -y --no-install-recommends protobuf-compiler libprotobuf-dev \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
# The cargo registry and the build directory are cached between builds.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked \
        -p login-service -p gateway-service -p world-service -p keeper-service -p core-service \
        -p social-service -p chat-service -p migrate \
 && mkdir -p /out \
 && cp target/release/login target/release/gateway target/release/world target/release/keeper target/release/core \
       target/release/social target/release/chat target/release/migrate /out/ \
 && strip /out/*

FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c AS runtime
RUN useradd --system --uid 10001 --no-create-home mmo
WORKDIR /app
USER mmo
ENV MMO_DATA_DIR=/app/data

FROM runtime AS migrate
COPY --from=build /out/migrate /app/migrate
ENTRYPOINT ["/app/migrate"]

FROM runtime AS login
COPY --from=build /out/login /app/login
EXPOSE 8443/tcp
HEALTHCHECK --interval=5s --timeout=4s --start-period=5s --retries=6 CMD ["/app/login", "healthcheck"]
ENTRYPOINT ["/app/login"]

FROM runtime AS world
COPY --from=build /out/world /app/world
HEALTHCHECK --interval=5s --timeout=4s --start-period=5s --retries=6 CMD ["/app/world", "healthcheck"]
ENTRYPOINT ["/app/world"]

FROM runtime AS keeper
COPY --from=build /out/keeper /app/keeper
HEALTHCHECK --interval=5s --timeout=4s --start-period=5s --retries=6 CMD ["/app/keeper", "healthcheck"]
STOPSIGNAL SIGTERM
ENTRYPOINT ["/app/keeper"]

FROM runtime AS core
COPY --from=build /out/core /app/core
HEALTHCHECK --interval=5s --timeout=4s --start-period=5s --retries=6 CMD ["/app/core", "healthcheck"]
STOPSIGNAL SIGTERM
ENTRYPOINT ["/app/core"]

FROM runtime AS social
COPY --from=build /out/social /app/social
HEALTHCHECK --interval=5s --timeout=4s --start-period=5s --retries=6 CMD ["/app/social", "healthcheck"]
ENTRYPOINT ["/app/social"]

FROM runtime AS chat
COPY --from=build /out/chat /app/chat
HEALTHCHECK --interval=5s --timeout=4s --start-period=5s --retries=6 CMD ["/app/chat", "healthcheck"]
ENTRYPOINT ["/app/chat"]

FROM runtime AS gateway
COPY --from=build /out/gateway /app/gateway
EXPOSE 4433/udp
HEALTHCHECK --interval=5s --timeout=4s --start-period=5s --retries=6 CMD ["/app/gateway", "healthcheck"]
ENTRYPOINT ["/app/gateway"]
