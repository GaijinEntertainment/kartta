#!/bin/bash
# Usage, inside kartta-win-probe:1 with the worktree at /src:ro and a writable /out: bash /p/msvc-full.sh
# Builds the whole MSVC-target archive, its Rust and std the target's own and its C compiled by MinGW's gcc: no MSVC is
# installed here, and MinGW-built C is the case most favourable to a MinGW link. Links the C smoke and the Go test
# against it, then again with shim.c, which supplies the two names the link misses.
export CARGO_HOME=/out/cargo-home RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=/out/t-msvc CARGO_BUILD_JOBS=2
mkdir -p /tmp/bin
ln -sf "$(readlink -f "$(command -v llvm-ar)")" /tmp/bin/llvm-lib
export CC_x86_64_pc_windows_msvc=x86_64-w64-mingw32ucrt-gcc AR_x86_64_pc_windows_msvc=/tmp/bin/llvm-lib
cd /src || exit 1
L=/out/t-msvc/x86_64-pc-windows-msvc/debug
# a failed build must not leave the previous run's archive to be linked
rm -f "$L/"*kartta_ffi*
cargo rustc --locked -p kartta-ffi --target x86_64-pc-windows-msvc --crate-type staticlib -- \
  --print native-static-libs >/tmp/cargo.log 2>&1
status=$?
grep -E 'native-static-libs|^error|Finished|fatal error' /tmp/cargo.log | cut -c1-240 | head -20
echo "cargo rustc: exit $status"
[ "$status" = 0 ] || exit "$status"
ls -la "$L" | grep kartta_ffi | grep -v '\.d$'
for cc in x86_64-w64-mingw32-gcc x86_64-w64-mingw32ucrt-gcc; do
  echo "=== $cc, C smoke"
  "$cc" -I/src/bindings/go -o /tmp/s.exe /p/smoke/smoke.c "-L$L" -lkartta_ffi -lntdll -luserenv -lws2_32 -ldbghelp 2>&1 \
    | grep -oE 'undefined reference to.*|multiple definition.*|collect2.*|cannot find.*' | cut -c1-90 | sort | uniq -c | sort -rn | head -30
  ls /tmp/s.exe 2>/dev/null
done
bash /p/gotest.sh x86_64-w64-mingw32ucrt-gcc "$L" msvc-ccU norace norun
echo "=== with the shim"
bash /p/smoke/run.sh x86_64-w64-mingw32ucrt-gcc "$L" msvc-shim /p/smoke/shim.c
