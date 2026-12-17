#!/bin/zsh
# Runs the watch-bearing suites of a checkout <runs> times and prints each failing test per run. With --vitest, runs the
# Node binding's test files that match <filter> instead, on an addon built once, and keeps each failing run's output.
# Usage: harness gates flake [--vitest <filter>] <checkout> <target-dir> <runs> [cargo test args | vitest args]
filter=
if [[ $1 == --vitest ]]; then
  filter=$2
  [[ -n $filter ]] || { print -u2 -- "--vitest takes a filter: a part of a test file's path"; exit 64; }
  shift 2
fi
checkout=$1 target=$2 runs=$3
shift 3
cd "$checkout" || exit 2
target=${target:a}
if [[ -n $filter ]]; then
  cd bindings/node || exit 2
  [[ -d node_modules ]] || { print -u2 -- "bindings/node has no node_modules: run npm ci there first"; exit 2; }
  addons=(kartta.*.node(N))
  kept=$(mktemp -d "${TMPDIR:-/tmp}/flake-addon.XXXXXX") || exit 2
  (( $#addons == 0 )) || cp -p -- $addons "$kept/" || exit 2
  trap 'rm -f kartta.*.node(N); (( $#addons == 0 )) || mv -- "$kept"/kartta.*.node .; rmdir "$kept"' EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM
  logs=$(mktemp -d "${TMPDIR:-/tmp}/flake.XXXXXX") || exit 2
  CARGO_TARGET_DIR=$target CARGO_BUILD_JOBS=2 node_modules/.bin/vp run build >"$logs/build.log" 2>&1 ||
    { print -u2 -- "the addon build failed: $logs/build.log"; exit 2; }
  rm "$logs/build.log"
fi
failed=0
for run in {1..$runs}; do
  print -- "== run $run $(uptime | sed 's/.*load/load/')"
  if [[ -n $filter ]]; then
    NO_COLOR=1 RAYON_NUM_THREADS=2 node_modules/.bin/vp test run --maxWorkers 2 "$filter" "$@" >"$logs/$run.log" 2>&1
    code=$?
    if (( code == 0 )); then
      rm "$logs/$run.log"
    else
      rg '^ FAIL |^ +(Tests|Errors) |^No test files' "$logs/$run.log"
    fi
  else
    CARGO_TARGET_DIR=$target CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=2 RAYON_NUM_THREADS=2 \
      cargo test --locked --no-fail-fast "$@" 2>&1 | rg '^test .*FAILED|^test result: F|^error|^    [a-z_:]+$' | sort -u
    code=${pipestatus[1]}
  fi
  print -- "exit $code"
  (( code == 0 )) || (( failed += 1 ))
done
if [[ -n $logs ]] && (( failed == 0 )); then
  rmdir "$logs"
  logs=
fi
print -- "== finished failed_runs=$failed${logs:+ logs=$logs}"
(( failed == 0 ))
