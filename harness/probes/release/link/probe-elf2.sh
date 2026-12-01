#!/bin/sh
# usage: probe-elf2.sh <archive dir> <scratch dir> <link args...>
# The partial link that pulls only the members the exports reach, against the archive as shipped.
set -u
dir=$1
src=$2
shift 2
work=$(mktemp -d)
us=$(nm -g --defined-only "$dir/libkartta_ffi.a" 2>/dev/null | awk '$3 ~ /^kartta_/ {print "-u " $3}' | sort -u)
echo "$us" | tr '\n' ' '
echo
ld -r $us "$dir/libkartta_ffi.a" -o "$work/kartta_ffi.o" || exit 1
objcopy --wildcard --keep-global-symbol 'kartta_*' "$work/kartta_ffi.o" || exit 1
mkdir "$work/l"
ar crs "$work/l/libkartta_ffi.a" "$work/kartta_ffi.o"
ls -l "$dir/libkartta_ffi.a" "$work/l/libkartta_ffi.a"
nm -g --defined-only "$work/l/libkartta_ffi.a" 2>/dev/null | awk 'NF==3' | wc -l
nm -u "$work/kartta_ffi.o" | wc -l
cc -I"$dir" -o "$work/control" "$src/smoke.c" "$dir/libkartta_ffi.a" "$@" && (cd "$src" && "$work/control" | cut -c1-30)
cc -I"$dir" -o "$work/hidden" "$src/smoke.c" "$work/l/libkartta_ffi.a" "$@" && (cd "$src" && "$work/hidden" | cut -c1-30)
cc -DCLASH -I"$dir" -o "$work/clash" "$src/smoke.c" "$work/l/libkartta_ffi.a" "$@" && (cd "$src" && "$work/clash" | cut -c1-30)
ls -l "$work/control" "$work/hidden" "$work/clash"
size "$work/control" "$work/hidden"
echo "static:"
cc -static -I"$dir" -o "$work/s" "$src/smoke.c" "$work/l/libkartta_ffi.a" "$@" && (cd "$src" && "$work/s" | cut -c1-30)
