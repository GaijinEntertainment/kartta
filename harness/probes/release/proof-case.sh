#!/usr/bin/env bash
# One semver-gate case on the scratch clone: applies the named .sub files, runs scripts/semver.sh from the unit's
# worktree, prints the result lines and the exit status, and restores the clone.
# Usage: proof-case.sh <clone> <semver.sh> [<file.sub>...]
set -u
clone=$1
script=$2
shift 2
export CARGO_TARGET_DIR=${TMPDIR:-/tmp}/kartta-proof-target CARGO_BUILD_JOBS=2 NUM_JOBS=2 RAYON_NUM_THREADS=2
export PATH=${TMPDIR:-/tmp}/kartta-csc/bin:$PATH
cd "$clone" || exit 1
for sub in "$@"; do
  "${HARNESS:?set HARNESS to harness/harness}" proof substitute "$clone" "$sub" || exit 2
done
start=$SECONDS
"$script" 2>&1 | rg -- '--- failure|Failed in|Checking kartta|Summary semver|^error|^\s+[a-z_:]+.*(ranking|lib)\.rs' -
printf 'exit %s, %ss\n' "${PIPESTATUS[0]}" "$((SECONDS - start))"
git checkout -q -- . && git clean -fdq -e target
