#!/bin/bash
# Usage, inside kartta-win-probe:1 with this directory at /p and a writable /out:
#   bash /p/run.sh
# Links one std-only staticlib of each Windows Rust target with each mingw-w64 C runtime, and runs what linked.
cd /out
for target in x86_64-pc-windows-msvc x86_64-pc-windows-gnu; do
  rm -f "/out/$target.a"
  rustc --edition 2021 --crate-type staticlib --target "$target" --crate-name probe -C panic=unwind \
    --print native-static-libs -o "/out/$target.a" /p/probe.rs 2>&1 | grep -E 'native-static-libs|error'
  [ -f "/out/$target.a" ] || { echo "=== $target: rustc wrote no archive"; continue; }
  for cc in x86_64-w64-mingw32-gcc-posix x86_64-w64-mingw32ucrt-gcc; do
    echo "=== $target with $cc"
    extra="-lkernel32 -lntdll -luserenv -lws2_32 -ldbghelp"
    rm -f "/out/$target-$cc.exe"
    "$cc" -o "/out/$target-$cc.exe" /p/main.c "/out/$target.a" $extra 2>&1 | cut -c1-150 | sort | uniq -c | sort -rn | head -14
    if [ -f "/out/$target-$cc.exe" ]; then echo LINKED; WINEDEBUG=-all timeout 60 wine "/out/$target-$cc.exe" 2>&1 | tail -3; echo "run exit ${PIPESTATUS[0]}"; fi
  done
done
