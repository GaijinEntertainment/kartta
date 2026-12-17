#!/bin/zsh
# Dump every side on every tree through dumpcache.py, one at a time, and print one tab-separated "<side> <tree> <dump>"
# line each, and on stderr one line as each side and tree starts and another with its wall time as it ends.
# A checkout side's key is taken once, before the first dump, and a checkout edited since is refused.
set -eu -o pipefail
usage="usage: harness dump many [--bin B] [--language L] [--threads N] <side>=<rev|checkout>... -- <tree>..."
bin=edges language=rust threads=2
while (( $# )) && [[ $1 == --* && $1 != -- ]]; do
  case $1 in
    -h|--help) print -- "$usage"; exit 0 ;;
    --bin) bin=$2; shift 2 ;;
    --language) language=$2; shift 2 ;;
    --threads) threads=$2; shift 2 ;;
    *) print -u2 -- "$usage"; exit 64 ;;
  esac
done
sides=()
while (( $# )) && [[ $1 != -- ]]; do
  [[ $1 == *=* ]] || { print -u2 -- "$usage"; exit 64; }
  sides+=("$1")
  shift
done
(( $# > 1 && ${#sides} > 0 )) || { print -u2 -- "$usage"; exit 64; }
shift
dumpcache=("${HARNESS:?run through harness/harness}" dump one)
typeset -A keys
for side in "${sides[@]}"; do
  keys[$side]=$($dumpcache "${side#*=}" --print-key)
done
# Prints the path of one side's dump of one tree, with its start and its wall time on stderr.
dump_side() {
  local side=$1 tree=$2 started=$SECONDS out rc=0
  print -u2 -- "dump many: ${side%%=*} on $tree, $bin, started"
  out=$(RAYON_NUM_THREADS=$threads $dumpcache "${side#*=}" "$tree" --bin "$bin" --language "$language" \
    --threads "$threads" --expect-key "${keys[$side]}" | tail -1) || rc=$?
  print -u2 -- "dump many: ${side%%=*} on $tree, $bin, took $(( SECONDS - started ))s"
  (( rc == 0 )) || return $rc
  print -r -- "$out"
}
for tree in "$@"; do
  for side in "${sides[@]}"; do
    dump=$(dump_side "$side" "$tree") || { printf '%s\t%s\tFAILED\n' "${side%%=*}" "$tree"; exit 1; }
    printf '%s\t%s\t%s\n' "${side%%=*}" "$tree" "$dump"
  done
done
