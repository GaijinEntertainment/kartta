# The brief's Linux gate: the toolchain rust-toolchain.toml pins, with the components it names.
# Build: docker build -t kartta-linux-gates:1.101.0 -f harness/linux-gates.Dockerfile harness
# Run, with N cores, on a worktree and a target directory of its own:
#   docker run --rm --cpus N -v <worktree>:/src:ro -v <own-target>:/target -w /src -e CARGO_TARGET_DIR=/target \
#     -e CARGO_INCREMENTAL=0 -e CARGO_BUILD_JOBS=N -e RUST_TEST_THREADS=N -e RAYON_NUM_THREADS=N \
#     kartta-linux-gates:1.101.0 \
#     sh -c 'cargo clippy --locked --workspace --all-targets --all-features -- -D warnings &&
#       cargo test --locked --workspace --all-features'
FROM rust:1.101.0-bookworm@sha256:2c873f08f668851095c2df73442a1a3097ba696d5a3ad46b05b52b69cf6b2e19
RUN rustup component add clippy rustfmt
RUN rustup target add aarch64-unknown-linux-musl x86_64-unknown-linux-musl
