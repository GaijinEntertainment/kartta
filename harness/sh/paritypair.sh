#!/bin/zsh
# Build two revisions' servers, run the answers plan on each tree for both, then compare each tree's pair. The last
# lines hold each tree's call counts and verdict, so a caller that bounds the output with `tail` keeps every tree. Each
# tree's whole compare report, its diffs included, goes to <out-dir>/<tree>-compare.txt, named by the tree's last path
# component, so two trees named alike are refused; the output keeps the report up to its first diff (counts, per-tool
# table, one-sided traces) and that file's path. The summary lines also go to <out-dir>/summary.txt. Exit 2 when a
# build, an answers run or a compare failed, else 1 when any tree's pair reads DIFFERENT, 0 when every pair is
# IDENTICAL.
set -eu
# An answers run that fails must stop the pair, not be read through the `| tail -1` that bounds its output.
setopt pipe_fail
usage="usage: harness parity pair [--threads N] [--stride N] [--sample N] [--show N] [--mask ATTR[,ATTR...]]
  [--mask-text REGEX] [--mask-graph LANG] [--mask-counts] [--mask-floor] [--drop-lines REGEX]
  <base-rev> <tip-rev> <out-dir> <tree>..."
threads=2
[[ ${1:-} == (-h|--help) ]] && { print -- "$usage"; exit 0; }
plan=()
compare_args=()
while [[ ${1:-} == --* ]]; do
  case $1 in
    (--mask-counts|--mask-floor) compare_args+=("$1"); shift; continue ;;
    (--threads|--stride|--sample|--show|--mask|--mask-text|--mask-graph|--drop-lines) ;;
    (*) print -u2 -- "unknown option $1"$'\n'"$usage"; exit 64 ;;
  esac
  (( $# >= 2 )) || { print -u2 -- "$1 takes a value"$'\n'"$usage"; exit 64; }
  case $1 in
    (--threads) threads=$2 ;;
    (--stride|--sample) plan+=("$1" "$2") ;;
    (*) compare_args+=("$1" "$2") ;;
  esac
  shift 2
done
(( $# >= 4 )) || { print -u2 -- "$usage"; exit 64; }
typeset -A seen
for tree in "${@:4}"; do
  (( ! ${+seen[${tree:t}]} )) ||
    { print -u2 -- "two trees are named ${tree:t}; their files would share names"; exit 64; }
  seen[${tree:t}]=1
done
parity=("${HARNESS:?run through harness/harness}" parity)
export CARGO_BUILD_JOBS=$threads
base=$($parity rev "$1" | tail -1) || exit 2
tip=$($parity rev "$2" | tail -1) || exit 2
out=$3
shift 3
mkdir -p "$out" || exit 2
summary=()
rc=0
finish() {
  print -r -- "== summary"
  print -rl -- "${summary[@]}"
  print -rl -- "${summary[@]}" >"$out/summary.txt"
  exit $1
}
for tree in "$@"; do
  name=${tree:t}
  for side in base tip; do
    $parity answers "${(P)side}" "$tree" "$out/$name-$side.jsonl" --threads "$threads" "${plan[@]}" | tail -1 ||
      { summary+=("$name: the $side answers run failed"); finish 2; }
  done
  print -r -- "== $name"
  code=0
  report=$($parity compare "$out/$name-base.jsonl" "$out/$name-tip.jsonl" "${compare_args[@]}") || code=$?
  verdict=${report##*$'\n'}
  # constraint: compare exits 1 on an uncaught error too, so only a DIFFERENT verdict line reads as a difference
  if (( code == 1 )) && [[ $verdict == DIFFERENT* ]]; then
    (( rc )) || rc=1
  elif (( code )); then
    rc=2
    verdict="compare failed (exit $code)"
  fi
  print -r -- "$report" >"$out/$name-compare.txt"
  print -r -- "${report%%$'\n\n=== '*}"
  print -r -- "report: $out/$name-compare.txt"
  counts=
  for line in "${(@f)report}"; do
    [[ $line == 'calls: '* ]] && { counts=$line; break; }
  done
  summary+=("$name: ${counts:+$counts }$verdict")
done
finish $rc
