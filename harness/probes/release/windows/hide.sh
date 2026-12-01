#!/bin/bash
# Usage, inside kartta-win-probe:1 (linux/amd64) with a checkout at /src:ro, this directory at /s:ro, a writable /out:
#   bash /s/hide.sh [ucrt|msvcrt]
# Builds the dist staticlib of x86_64-pc-windows-gnu with the given MinGW runtime, keeps cargo's archive, then runs the
# checkout's scripts/ffi-archive.sh on it with the MinGW binutils as nm, ld, objcopy and ar. Prints the global defined
# names of both archives by prefix, their sizes and the time of the hiding step.
rt=${1:-ucrt}
case $rt in
  ucrt) prefix=x86_64-w64-mingw32ucrt ;;
  msvcrt) prefix=x86_64-w64-mingw32 ;;
esac
target=x86_64-pc-windows-gnu
export CARGO_HOME=/out/cargo-home RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=/out/t-$rt
export CARGO_BUILD_JOBS=2 RAYON_NUM_THREADS=2
export CC_x86_64_pc_windows_gnu=$prefix-gcc AR_x86_64_pc_windows_gnu=$prefix-ar
mkdir -p /tmp/shim "/out/raw-$rt"
for tool in nm ld objcopy objdump ar; do ln -sf "/usr/bin/$prefix-$tool" "/tmp/shim/$tool"; done
cd /src || exit 1
built=$CARGO_TARGET_DIR/$target/dist
# an earlier run's ffi-archive.sh rewrote this archive in place, so a failed build must not leave it to be read as raw
rm -f "$built/libkartta_ffi.a" "/out/raw-$rt/libkartta_ffi.a"
time cargo rustc --locked --profile dist --target "$target" -p kartta-ffi --crate-type staticlib 2>&1 | tail -2
status=${PIPESTATUS[0]}
[ "$status" = 0 ] || { echo "cargo rustc: exit $status"; exit "$status"; }
cp "$built/libkartta_ffi.a" "/out/raw-$rt/libkartta_ffi.a"
count() {
  "$prefix-nm" -g --defined-only "$1" 2>/dev/null | awk 'NF == 3 { print $3 }' | sort -u | awk '
    /^kartta_/ {k++; next} /^ts_/ {t++; next} /^tree_sitter_/ {g++; next} /^__imp_/ {i++; next} {o++}
    END { printf "kartta_ %d, ts_ %d, tree_sitter_ %d, __imp_ %d, other %d\n", k, t, g, i, o }'
  ls -l "$1" | awk '{ print $5, "bytes" }'
}
echo "== cargo's archive"
count "/out/raw-$rt/libkartta_ffi.a"
echo "== ffi-archive.sh"
time PATH=/tmp/shim:$PATH sh /src/scripts/ffi-archive.sh "$target" 2>&1 | tail -3
echo "ffi-archive.sh: exit ${PIPESTATUS[0]}"
count "$built/libkartta_ffi.a"
"$prefix-nm" -g --defined-only "$built/libkartta_ffi.a" 2>/dev/null | awk 'NF == 3 && $3 !~ /^kartta_/' | head -20
