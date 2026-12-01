#!/bin/sh
# usage: probe-elf.sh <archive dir with libkartta_ffi.a and kartta.h> <scratch dir with smoke.c> <extra link args...>
# Runs inside a Linux image: symbol classes, control link, clash link, then the same after a localizing partial link.
set -u
dir=$1
src=$2
shift 2
work=$(mktemp -d)
ld --version | head -1
cc --version | head -1
count() {
  nm -g --defined-only "$1" 2>/dev/null | awk 'NF==3 {print $3}' | sort -u | awk '
    /^kartta_/ {k++; next} /^ts_/ {t++; next} /^tree_sitter_/ {g++; next} /^_ZN|^_R/ {m++; next}
    {o++; if (o<=12) ex=ex" "$0} END {printf "kartta=%d ts=%d grammar=%d mangled=%d other=%d:%s\n",k,t,g,m,o,ex}'
}
link() {
  name=$1
  lib=$2
  shift 2
  printf '%s: ' "$name"
  if cc -I"$dir" "$@" -o "$work/$name" "$src/smoke.c" "$lib" $link_args 2>"$work/$name.err"; then
    (cd "$src" && "$work/$name") || printf 'RUN FAILED %s\n' "$?"
    ls -l "$work/$name" | awk '{print "  size", $5}'
  else
    printf 'LINK FAILED\n'
    grep -v '^collect2' "$work/$name.err" | cut -c1-160 | head -4
  fi
}
link_args="$*"
echo "== as shipped: $(ls -l "$dir/libkartta_ffi.a" | awk '{print $5}') bytes, $(ar t "$dir/libkartta_ffi.a" | wc -l) members"
count "$dir/libkartta_ffi.a"
link control "$dir/libkartta_ffi.a"
link clash "$dir/libkartta_ffi.a" -DCLASH

ld -r --whole-archive "$dir/libkartta_ffi.a" -o "$work/kartta_ffi.o" || exit 1
objcopy --wildcard --keep-global-symbol 'kartta_*' "$work/kartta_ffi.o" || exit 1
mkdir "$work/l"
ar crs "$work/l/libkartta_ffi.a" "$work/kartta_ffi.o"
echo "== localized: $(ls -l "$work/l/libkartta_ffi.a" | awk '{print $5}') bytes"
count "$work/l/libkartta_ffi.a"
link localized "$work/l/libkartta_ffi.a"
link localized_clash "$work/l/libkartta_ffi.a" -DCLASH
echo "undefined after localizing: $(nm -u "$work/kartta_ffi.o" | wc -l)"
