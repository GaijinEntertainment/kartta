#!/bin/bash
# Usage, inside kartta-win-probe:1 with the worktree at /src:ro and a writable /out: bash /s/win-print.sh
# Prints what rustc states an MSVC-target staticlib of kartta-ffi needs; the C objects come from MinGW, as no cl is here.
export CARGO_HOME=/out/cargo-home RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=/out/t-msvc CARGO_BUILD_JOBS=2
mkdir -p /tmp/bin
ln -sf "$(readlink -f "$(command -v llvm-ar)")" /tmp/bin/llvm-lib
export CC_x86_64_pc_windows_msvc=x86_64-w64-mingw32ucrt-gcc AR_x86_64_pc_windows_msvc=/tmp/bin/llvm-lib
cd /src || exit 1
cargo rustc --locked -p kartta-ffi --target x86_64-pc-windows-msvc --crate-type staticlib -- --print native-static-libs 2>&1 \
  | grep -E 'native-static-libs|^error|Finished|fatal error' | cut -c1-400 | head -20
