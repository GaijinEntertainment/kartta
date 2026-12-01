#!/bin/bash
# Usage, inside kartta-win-probe:1 with the worktree at /src:ro and a writable /out: bash /p/pinned.sh
# Fetches the MinGW-w64 the go job pins, checks its digest, and runs its Windows gcc under Wine: it links the C smoke
# against the UCRT-built gnu archive, and the result runs.
apt-get install -y --no-install-recommends 7zip >/dev/null 2>&1
mkdir -p /out/mingw
cd /out/mingw || exit 1
archive=x86_64-15.2.0-release-posix-seh-ucrt-rt_v13-rev1.7z
[ -f "$archive" ] || curl -fsSLO "https://github.com/niXman/mingw-builds-binaries/releases/download/15.2.0-rt_v13-rev1/$archive"
echo "029bd02b5bce7c10fd9476165b3fe178239fe1838ad62516b5c3e0921bb283cf  $archive" | sha256sum -c || exit 1
7z x -bd -y "$archive" | tail -2
ls mingw64/bin | grep -E '^(gcc|ar|x86_64-w64-mingw32-gcc|x86_64-w64-mingw32-gcc-ar)\.exe$'
export WINEDEBUG=-all
L='Z:\out\t-gnu-ucrt\x86_64-pc-windows-gnu\debug'
timeout 280 wine 'Z:\out\mingw\mingw64\bin\gcc.exe' --version 2>&1 | grep -v -E 'XDG|rundll32|rosetta' | head -2
rm -f /out/smoke-pinned.exe
timeout 280 wine 'Z:\out\mingw\mingw64\bin\gcc.exe' -I'Z:\src\bindings\go' -o 'Z:\out\smoke-pinned.exe' 'Z:\p\smoke\smoke.c' \
  "-L$L" -lkartta_ffi -lntdll -luserenv -lws2_32 -ldbghelp 2>&1 | grep -v -E 'XDG|rundll32|rosetta' | tail -8 | cut -c1-200
[ -f /out/smoke-pinned.exe ] || { echo "smoke-pinned: LINK FAILED"; exit 1; }
ls -la /out/smoke-pinned.exe | cut -c20-
timeout 120 wine /out/smoke-pinned.exe 'Z:\src\crates\kartta-ffi\tests\fixture' 2>&1 | grep -v -E 'XDG|rundll32|rosetta' | cut -c1-120
echo "smoke exit ${PIPESTATUS[0]}"
