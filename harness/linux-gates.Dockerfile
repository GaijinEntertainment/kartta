# The brief's Linux gate: the toolchain rust-toolchain.toml pins, with the components it names.
# Build: docker build -t kartta-linux-gates:1.100.0 -f harness/linux-gates.Dockerfile harness
FROM rust:1.100.0-bookworm@sha256:75d26c23c24cc6ea1cdabf0714a6bff8fd7bf3248716043fd7ae86dac7f41b94
RUN rustup component add clippy rustfmt
RUN rustup target add aarch64-unknown-linux-musl x86_64-unknown-linux-musl
