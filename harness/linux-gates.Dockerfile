# The brief's Linux gate: the toolchain rust-toolchain.toml pins, with the components it names.
# Build: docker build -t kartta-linux-gates:1.100.1 -f harness/linux-gates.Dockerfile harness
FROM rust:1.100.1-bookworm@sha256:e8e9a26557403bec5a37ba8b0c3f57ec0992f984ade7dee820071ab418a86b85
RUN rustup component add clippy rustfmt
RUN rustup target add aarch64-unknown-linux-musl x86_64-unknown-linux-musl
