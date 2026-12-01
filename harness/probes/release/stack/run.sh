#!/bin/sh
# Inside the pinned Alpine image: run.sh <profile> <root> <plan> [small <depth>]. Runs stackhwm built by build.sh. With
# "small", first writes the deep-nesting tree of mktree.sh at <root> and runs its own plan.
set -u
profile=$1
root=$2
plan=$3
export RAYON_NUM_THREADS=2 GOMAXPROCS=2
if [ "${4:-}" = small ]; then
	/scratch/mktree.sh "$root" "$5"
fi
/target/hwm-"$profile" "$root" "$plan"
echo "exit $?"
