#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat >&2 <<'EOF'
usage: harness refresh run <side> <tree> [rounds [every|end|none [base-size...]]]

Runs the series of the binary `harness refresh build` made as <side> (`main`,
`branch`, ...) over a copy of a configured tree, with the plan's defaults: 3 rounds, a check against a
fresh build after every batch, base sizes 54 107 214 429 857 1714 3429 6857
13714. The copy is removed at the end. Prints uptime before and after, and logs
to <cache>/runs/series-<side>-<tree>-<time>.log. The tree's `repo` key names
the git repository of a tree that is a snapshot outside git, and its `rev` the
revision; without them the tree is its own repository at its HEAD. LANES, THREADS and
the harness's other variables pass through. The exit status is 1 when a batch
differs from a fresh build.
EOF
  exit 64
}

[[ ${1:-} == -h || ${1:-} == --help ]] && usage
readonly ROOT=${HARNESS_CACHE:?run through harness/harness}
readonly BASES=(54 107 214 429 857 1714 3429 6857 13714)

# session <binary> <repo> <rev> <tree> <scratch> <rounds> <checking> <base-size>...
session() {
  local status=0
  printf 'uptime before: %s\n' "$(uptime)"
  "$@" || status=$?
  printf 'uptime after: %s\n' "$(uptime)"
  printf 'exit status: %s\n' "$status"
  return "$status"
}

main() {
  (( $# >= 2 )) || usage
  local side=$1 tree=$2 rounds=${3:-3} checking=${4:-every}
  local -a bases=("${BASES[@]}")
  (( $# > 4 )) && bases=("${@:5}")
  local bin=${CARGO_TARGET_DIR:-$ROOT/targets/series}/release/kartta-series-$side
  [[ -x $bin ]] || { printf 'no %s: run harness refresh build %s <kartta-tree>\n' "$bin" "$side" >&2; exit 1; }

  local path repo rev
  path=$("$HARNESS" config tree "$tree") || usage
  repo=$("$HARNESS" config tree "$tree" repo)
  repo=${repo:-$path}
  rev=$("$HARNESS" config tree "$tree" rev)
  [[ -n $rev ]] || rev=$(git -C "$repo" rev-parse HEAD)

  local scratch=$ROOT/scratch-series-$side-$tree log stamp
  stamp=$(date +%Y%m%d-%H%M%S)
  log=$ROOT/runs/series-$side-$tree-$stamp.log
  [[ ! -e $scratch ]] || { printf 'remove the stale %s first\n' "$scratch" >&2; exit 1; }

  mkdir -p -- "$ROOT/runs"
  local status=0
  {
    printf 'side=%s tree=%s path=%s repo=%s rev=%s rounds=%s checking=%s bases=%s LANES=%s\n' \
      "$side" "$tree" "$path" "$repo" "$rev" "$rounds" "$checking" "${bases[*]}" "${LANES:-all}"
    session "$bin" series "$repo" "$rev" "$path" "$scratch" "$rounds" "$checking" "${bases[@]}"
  } 2>&1 | tee "$log" || status=$?
  printf 'log: %s\n' "$log" >&2
  exit "$status"
}

main "$@"
