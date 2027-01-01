#!/bin/zsh
# Usage: at.sh <checkout> <out-dir> [target-dir]
# Writes a copy of this crate to <out-dir> whose kartta-ffi dependency is <checkout>/crates/kartta-ffi, then builds
# wirecall, wirelines and wireprobe there on a copy of the checkout's Cargo.lock, and prints the release directory.
# The default target is <out-dir>-target; give each side of a comparison its own, because one target holds one side's
# binaries.
set -euo pipefail

checkout=${1:?checkout} out=${2:?out-dir}
target=${3:-$out-target}
here=${0:A:h}

[[ -d $checkout/crates/kartta-ffi ]] || { print -u2 "no crates/kartta-ffi under $checkout"; exit 1; }
rm -rf $out
mkdir -p $out
cp -R $here/src $checkout/Cargo.lock $out/
perl -pe 's{^kartta-ffi = \{ path = "[^"]*" \}}{kartta-ffi = { path = "'"${checkout:A}"'/crates/kartta-ffi" }}' \
  $here/Cargo.toml > $out/Cargo.toml
grep -q "${checkout:A}/crates/kartta-ffi" $out/Cargo.toml || { print -u2 "kartta-ffi path not rewritten"; exit 1; }
(cd $out && CARGO_TARGET_DIR=$target cargo build -q --release --offline)
print $target/release
