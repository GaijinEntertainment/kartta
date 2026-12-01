#!/bin/bash
# Usage, inside kartta-win-probe:1 (linux/amd64) with a checkout at /src:ro (one that holds the scratch `boom` method),
# this directory at /s:ro, the harness's tools/release/windows at /p:ro and tools/release/link at /l:ro, a writable /out:
#   bash /s/link.sh <archive dir> <label> <cc> [link args...]
# Mirrors scripts/link-check.sh for x86_64-pc-windows-gnu under Wine: links main.c with <cc> and the link args, then
# beside a C file that defines ts_parser_new, then the five-function smoke and a caught panic. Prints each link's
# outcome and each program's answer.
dir=$1 label=$2 cc=$3
shift 3
work=/out/link-$label
rm -rf "$work"
mkdir -p "$work"
cp "$dir/libkartta_ffi.a" /src/crates/kartta-ffi/include/kartta.h "$work"
cd "$work" || exit 1
printf '#include "kartta.h"\nint main(void) { return kartta_abi_version() != KARTTA_ABI_VERSION; }\n' >main.c
printf 'void ts_parser_new(void) {}\n' >clash.c
export WINEDEBUG=-all
run() {
  timeout 300 wine "$@" 2>&1 | grep -v -E 'XDG|rundll32|rosetta' | cut -c1-160
  echo "exit ${PIPESTATUS[0]}"
}
link() {
  local name=$1
  shift
  if "$cc" -o "$name.exe" "$@" -L. -lkartta_ffi "${extra[@]}" 2>err; then
    echo "$label $name: linked $(stat -c %s "$name.exe") bytes"
  else
    echo "$label $name: LINK FAILED"
    grep -oE 'undefined reference to.*|multiple definition.*|cannot find.*' err | sort | uniq -c | sort -rn | head -6
    return 1
  fi
}
extra=("$@")
echo "== $label: $cc main.c -L. -lkartta_ffi ${extra[*]}"
link main main.c && run ./main.exe
link clash main.c clash.c && run ./clash.exe
link smoke -I. /p/smoke/smoke.c && run ./smoke.exe 'Z:\src\crates\kartta-ffi\tests\fixture'
link boom -I. /l/boom.c && (cd /src/crates/kartta-ffi/tests/fixture && run "$work/boom.exe")
x86_64-w64-mingw32-objdump -p main.exe | awk '/DLL Name/ { print $3 }' | sort -u | tr '\n' ' '
echo
