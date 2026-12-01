#!/bin/sh
# usage: floorcheck.sh <target> <worktree> <dir with the CI tarballs> <out dir>
# Runs in the manylinux image. Hides a CI archive as scripts/ffi-archive.sh does, packs it with the worktree's WIRE.md,
# and runs the worktree's glibc-floor.sh over the result, leaving kartta-mcp and kartta-abi in <out dir>.
set -eu
target=$1
tree=$2
ci=$3
out=$4
work=$(mktemp -d)
mkdir "$work/ffi" "$work/pack"
tar -xzf "$ci"/kartta-ffi-*.tar.gz -C "$work/ffi" --strip-components=1
exports=$(nm -g "$work/ffi/libkartta_ffi.a" 2>/dev/null | awk '$2 == "T" && $3 ~ /^_?kartta_/ { print $3 }' | sort -u)
# shellcheck disable=SC2086
ld -r $(printf ' -u %s' $exports) "$work/ffi/libkartta_ffi.a" -o "$work/kartta_ffi.o"
objcopy --wildcard --keep-global-symbol 'kartta_*' "$work/kartta_ffi.o"
rm "$work/ffi/libkartta_ffi.a"
ar crs "$work/ffi/libkartta_ffi.a" "$work/kartta_ffi.o"
cp "$tree/crates/kartta-ffi/WIRE.md" "$work/ffi/WIRE.md"
tar -czf "$work/pack/ffi.tar.gz" -C "$work" ffi
mkdir -p "$out"
tar -xzf "$ci"/kartta-mcp-*.tar.gz -C "$out" --strip-components=1
"$tree/scripts/glibc-floor.sh" "$target" 2.28 "$work/pack/ffi.tar.gz" "$out"
ls -l "$out/kartta-abi" "$out/kartta-mcp"
