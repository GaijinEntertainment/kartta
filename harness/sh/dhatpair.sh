#!/bin/zsh
# Usage: harness time dhatpair <base-sha> <tip-sha> <tree> <threads>: per side on <tree>, one cold dhat build with no
# content cache and one warm build from a cache of the side's own that the bin fills first, then the dhat diff of each
# pair; the bins build and run at <threads>. Each pair, tree and thread count writes to a directory of its own under
# scratch/dhatpair, named by the two revisions, the tree's name and path digest and the count, so runs on other pairs,
# trees or counts keep their profiles and caches.
(( $# == 4 )) && [[ $4 == <1-> ]] ||
  { print -u2 -- "usage: harness time dhatpair <base-sha> <tip-sha> <tree> <threads>"; exit 64; }
setopt err_exit pipe_fail
K=${HARNESS_CACHE:?run through harness/harness}
T=${3:A}
S=$K/scratch/dhatpair/${1//[^A-Za-z0-9._-]/_}-${2//[^A-Za-z0-9._-]/_}-${T:t}-$(print -rn -- $T | shasum | cut -c1-8)-t$4
mkdir -p $S
print "== profiles in $S at $4 threads"
export RAYON_NUM_THREADS=$4
for pair in base=$1 tip=$2; do
  side=${pair%%=*}
  rev=${pair#*=}
  bin=$("$HARNESS" dump one $rev --bin dhat --print-bin --threads $4 2>&1 | tail -1) ||
    { print -u2 -- "dump one $rev failed: $bin"; exit 1; }
  mkdir -p $S/cache-$side
  print "== $side cold $(date +%T)"
  DHAT_OUT=$S/$side-cold.json $bin $T | tail -2
  print "== $side warm $(date +%T)"
  DHAT_OUT=$S/$side-warm.json $bin $T $S/cache-$side | tail -2
done
print "== cold diff"
"$HARNESS" time dhat $S/base-cold.json $S/tip-cold.json | tail -12
print "== warm diff"
"$HARNESS" time dhat $S/base-warm.json $S/tip-warm.json | tail -12
print "== finished"
