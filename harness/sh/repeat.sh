#!/bin/zsh
# Runs the watch-bearing suites of a checkout <runs> times and prints each failing test per run.
# Usage: harness gates flake <checkout> <target-dir> <runs> [cargo test args]
checkout=$1 target=$2 runs=$3
shift 3
cd "$checkout" || exit 2
failed=0
for run in {1..$runs}; do
  print -- "== run $run $(uptime | sed 's/.*load/load/')"
  CARGO_TARGET_DIR=$target CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=2 RAYON_NUM_THREADS=2 \
    cargo test --locked --no-fail-fast "$@" 2>&1 | rg '^test .*FAILED|^test result: F|^error|^    [a-z_:]+$' | sort -u
  code=${pipestatus[1]}
  print -- "exit $code"
  (( code == 0 )) || (( failed += 1 ))
done
print -- "== finished failed_runs=$failed"
(( failed == 0 ))
