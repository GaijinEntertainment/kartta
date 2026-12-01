#!/bin/sh
# Runs inside rust:1.99-alpine with the scratch directory mounted at /w: builds the C ABI archive for musl and prints the
# libraries a final link needs.
set -eo pipefail
cd /w/src
export RUSTUP_TOOLCHAIN="$(rustup toolchain list | head -1 | cut -d' ' -f1)"
export CARGO_TARGET_DIR=/w/target-musl
export CARGO_BUILD_JOBS=2
rustc --version
rustc -vV | sed -n 's/^host: //p'
cargo rustc --locked -p kartta-ffi --lib --crate-type staticlib --release -j2 -- --print native-static-libs 2>&1 | tail -8
ls -la "$CARGO_TARGET_DIR/release/libkartta_ffi.a"
