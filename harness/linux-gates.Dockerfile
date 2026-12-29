# The brief's Linux gate: the toolchain rust-toolchain.toml pins, with the components it names.
# Build: docker build -t kartta-linux-gates:1.101.0 -f harness/linux-gates.Dockerfile harness
FROM rust:1.101.0-bookworm@sha256:2c873f08f668851095c2df73442a1a3097ba696d5a3ad46b05b52b69cf6b2e19
RUN rustup component add clippy rustfmt
RUN rustup target add aarch64-unknown-linux-musl x86_64-unknown-linux-musl
