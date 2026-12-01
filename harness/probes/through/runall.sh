#!/bin/zsh
# usage: runall.sh <through-bin> <out-dir> <threads> <tree>...
# Runs the through probe over each configured tree, on the languages the configuration names for it, one
# `<name>.tsv` and `<name>.log` per tree. Run it with HARNESS set to harness/harness.
set -u
(( $# >= 4 )) || { print -u2 -- "usage: runall.sh <through-bin> <out-dir> <threads> <tree>..."; exit 64; }
bin=$1 out=$2 threads=$3
shift 3
harness=${HARNESS:?set HARNESS to the harness/harness router}
mkdir -p $out
failed=0
for name in "$@"; do
  root=$($harness config tree $name) || exit 1
  langs=$($harness config tree $name languages)
  print -r -- "== $name $(uptime)"
  $bin $root $out/$name.tsv $threads $langs 2>&1 | tee $out/$name.log | rg -v '=0 ' -
  code=${pipestatus[1]}
  (( code == 0 )) || { print -r -- "FAIL $name exit $code"; (( failed += 1 )); }
done
print -r -- "== done failed=$failed $(uptime)"
(( failed == 0 ))
