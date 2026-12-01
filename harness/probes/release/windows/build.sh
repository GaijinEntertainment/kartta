#!/bin/bash
# Usage, inside kartta-win-probe:1 with the worktree at /src:ro and a writable /out:
#   bash /p/build.sh <target> <mingw-prefix> <label> [staticlib|cdylib]
# Builds kartta-ffi for <target> into /out/t-<label> with that C compiler, and prints native-static-libs.
target=$1 prefix=$2 label=$3 kind=${4:-staticlib}
envname=${target//-/_}
export CARGO_HOME=/out/cargo-home RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=/out/t-$label
export CARGO_BUILD_JOBS=2
export "CC_$envname=$prefix-gcc" "AR_$envname=$prefix-ar"
export "CARGO_TARGET_${envname^^}_LINKER=$prefix-gcc"
cd /src || exit 1
# a failed build must not leave the previous run's library to be listed and linked
rm -f "/out/t-$label/$target/debug/"*kartta_ffi*
cargo rustc --locked -p kartta-ffi --target "$target" --crate-type "$kind" -- --print native-static-libs 2>&1 \
  | grep -E 'native-static-libs|^error|Finished|warning: kartta' | cut -c1-300
status=${PIPESTATUS[0]}
echo "cargo rustc: exit $status"
[ "$status" = 0 ] || exit "$status"
ls -la "/out/t-$label/$target/debug/" | grep -E 'kartta_ffi' | grep -v '\.d$'
