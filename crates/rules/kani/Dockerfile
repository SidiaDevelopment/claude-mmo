# The Kani model checker in the project's Rust version. Kani brings the
# compiler it needs itself.
FROM rust:1.99.1-bookworm
RUN cargo install --locked kani-verifier --version 0.68.0 && cargo kani setup
