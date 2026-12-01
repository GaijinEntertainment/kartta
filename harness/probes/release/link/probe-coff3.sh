#!/bin/bash
# usage: probe-coff3.sh <dir with the shipped kartta_ffi.lib, kartta.h> <scratch dir>
# Runs in kartta-win-probe:1. Renames the C names of the shipped MSVC archive, then links it with MinGW and runs the
# result under Wine. Never a figure: MinGW stands in for link.exe, with the two shims the MSVC archive needs under it.
in=$1
src=$2
work=$(mktemp -d)
cd "$work" || exit 1
mkdir plain renamed
cp "$in/kartta_ffi.lib" plain/libkartta_ffi.a
llvm-nm --defined-only --extern-only --format=just-symbols "$in/kartta_ffi.lib" 2>/dev/null | sort -u \
  | awk '/^(ts_|_ts_|tree_sitter_|blake3_|_blake3_)/ {print $0, "kartta_c_" $0}' >map
wc -l map
od -An -c -N8 "$in/kartta_ffi.lib"
time llvm-objcopy --redefine-syms=map "$in/kartta_ffi.lib" renamed/libkartta_ffi.a
echo "objcopy: $?"
ls -l plain renamed
od -An -c -N8 renamed/libkartta_ffi.a
llvm-nm --defined-only --extern-only --format=just-symbols renamed/libkartta_ffi.a 2>/dev/null | sort -u | awk '
  /^ts_/ {t++} /^tree_sitter_/ {g++} /^kartta_c_/ {r++} /^kartta_[^c]/ {k++} END {print "ts",t+0,"grammar",g+0,"renamed",r+0,"kartta",k+0}'
libs="-lntdll -luserenv -lws2_32 -ldbghelp"
cc=x86_64-w64-mingw32ucrt-gcc
for side in plain renamed; do
  for def in "" -DCLASH; do
    name=$side$def
    if "$cc" -O1 -I"$in" $def -o "$name.exe" "$src/smoke.c" /p/smoke/shim.c "$side/libkartta_ffi.a" $libs 2>err; then
      echo "$name: linked $(stat -c %s "$name.exe") bytes"
      WINEDEBUG=-all wine "./$name.exe" 2>&1 | grep -v -E 'XDG|rundll32' | cut -c1-60
      echo "$name: exit ${PIPESTATUS[0]}"
    else
      echo "$name: LINK FAILED"
      grep -oE 'undefined reference to.*|multiple definition.*|cannot find.*' err | sort | uniq -c | sort -rn | head -6
    fi
  done
done
