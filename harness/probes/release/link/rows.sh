#!/bin/sh
# usage: rows.sh <archive dir> <scratch dir>
# Tries link lines from the shortest up, inside a Linux image, against the shipped archive.
dir=$1
src=$2
work=$(mktemp -d)
try() {
  rm -f "$work/p"
  if cc -I"$dir" -o "$work/p" "$src/smoke.c" "$@" 2>"$work/err"; then
    out=$(cd "$src" && "$work/p"); code=$?
    if [ "$code" -eq 0 ]; then printf '%s\nOK  : %s\n' "$(printf '%s\n' "$out" | cut -c1-20)" "$*"
    else printf 'RUN %s: %s\n' "$code" "$*"; fi
  else
    printf 'FAIL: %s :: %s\n' "$*" "$(grep -oE 'undefined reference to `[^`]*|cannot find -l[a-z_]*' "$work/err" | sort | uniq -c | sort -rn | head -3 | tr '\n' ' ')"
  fi
}
try -L"$dir" -lkartta_ffi
try -L"$dir" -lkartta_ffi -lm
try -L"$dir" -lkartta_ffi -lm -ldl
try -L"$dir" -lkartta_ffi -lpthread -lm -ldl
try -L"$dir" -lkartta_ffi -lgcc_s -lpthread -lm -ldl
try -L"$dir" -lkartta_ffi -lgcc_s -lrt -lpthread -lm -ldl
try -L"$dir" -lkartta_ffi -lunwind -lc
try -static -L"$dir" -lkartta_ffi
try -static -L"$dir" -lkartta_ffi -lunwind -lc
try -static -L"$dir" -lkartta_ffi -lm -ldl -lpthread
