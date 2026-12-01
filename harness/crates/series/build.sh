#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat >&2 <<'EOF'
usage: harness refresh build <name> <kartta-tree>

Builds the series harness over the kartta workspace at <kartta-tree>, as <name>:
`main` for the git archive of main, `branch` for a unit's worktree, any other
name for a third side. The manifest comes from Cargo.toml.in, the lock is the
tree's own, and the binary is $CARGO_TARGET_DIR/release/kartta-series-<name>
(CARGO_TARGET_DIR defaults to <cache>/targets/series). The generated crate
lives in <cache>/series/<name>.
EOF
  exit 64
}

main() {
  (( $# == 2 )) || usage
  local name=$1 tree here
  tree=$(cd -- "$2" && pwd -P) || exit 1
  here=$(cd -- "$(dirname -- "$0")" && pwd -P) || exit 1
  local crate=${HARNESS_CACHE:?run through harness/harness}/series/$name
  export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$HARNESS_CACHE/targets/series}
  export RUSTUP_TOOLCHAIN=1.99.1

  mkdir -p -- "$crate"
  sed -e "s|@NAME@|$name|g" -e "s|@TREE@|$tree|g" -e "s|@SRC@|$here/src|g" "$here/Cargo.toml.in" \
    >"$crate/Cargo.toml"
  cp -- "$tree/Cargo.lock" "$crate/Cargo.lock"
  cargo build --release --manifest-path "$crate/Cargo.toml"
  printf 'built %s/release/kartta-series-%s over %s\n' \
    "$CARGO_TARGET_DIR" "$name" "$tree"
}

main "$@"
