#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat >&2 <<'EOF'
usage: harness refresh through <kartta-checkout> <out-dir>

Writes the through probe's crate to <out-dir> against <kartta-checkout>'s
kartta and kartta-languages with that checkout's Cargo.lock, builds it into
<out-dir>/target with CARGO_BUILD_JOBS (default 4), and prints the binary.
EOF
  exit 64
}

main() {
  (( $# == 2 )) || usage
  local checkout out here
  checkout=$(cd -- "$1" && pwd -P) || exit 1
  [[ -d $checkout/crates/kartta ]] || { printf 'no crates/kartta under %s\n' "$checkout" >&2; exit 1; }
  here=$(cd -- "$(dirname -- "$0")" && pwd -P)
  mkdir -p -- "$2"
  out=$(cd -- "$2" && pwd -P)
  sed -e "s|@TREE@|$checkout|g" "$here/Cargo.toml.in" >"$out/Cargo.toml"
  cp -- "$here/main.rs" "$out/main.rs"
  cp -- "$checkout/Cargo.lock" "$out/Cargo.lock"
  CARGO_TARGET_DIR="$out/target" CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}" RUSTUP_TOOLCHAIN=1.99.1 \
    cargo build -q --release --manifest-path "$out/Cargo.toml"
  printf '%s\n' "$out/target/release/probe"
}

main "$@"
