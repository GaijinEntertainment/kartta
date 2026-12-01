#!/bin/sh
# usage: boom.sh <target> <checkout with the scratch boom method> <scratch dir> <link args...>
# Builds the hidden archive with the checkout's scripts, links boom.c, static too where the target takes it, and runs.
set -eu
target=$1
src=$2
scratch=$3
shift 3
"$src/scripts/ffi-archive.sh" "$target"
built=${CARGO_TARGET_DIR:-$src/target}/$target/dist
work=$(mktemp -d)
nm -g "$built/libkartta_ffi.a" 2>/dev/null | awk '$2 == "T"' | wc -l
cc -I"$src/crates/kartta-ffi/include" -o "$work/boom" "$scratch/boom.c" "-L$built" -lkartta_ffi "$@"
cd "$scratch"
"$work/boom" 2>&1 | cut -c1-200
case $target in
  *-musl)
    cc -static -I"$src/crates/kartta-ffi/include" -o "$work/boom-s" "$scratch/boom.c" "-L$built" -lkartta_ffi "$@"
    "$work/boom-s" 2>&1 | cut -c1-200
    ;;
esac
