#!/bin/zsh
# Runs the watch-bearing suites of a checkout <runs> times and prints each failing test per run. With --vitest, runs the
# Node binding's test files that match <filter> instead, on an addon built once. With --binary, runs a Linux test binary
# in a container of <image> capped at <cpus>, its disks throttled to <rate> bytes a second with --disk-bps and its
# memory capped with --memory, so the page cache cannot absorb the writes. Both keep each failing run's output.
# Usage: harness gates flake [--vitest <filter>] <checkout> <target-dir> <runs> [cargo test args | vitest args]
#        harness gates flake --binary <test-bin> --image <image> --cpus <cpus> [--disk-bps <rate>] [--memory <size>]
#          <runs> [test binary args]
usage="usage: harness gates flake [--vitest <filter>] <checkout> <target-dir> <runs> [args]
       harness gates flake --binary <test-bin> --image <image> --cpus <cpus> [--disk-bps <rate>] [--memory <size>]
         <runs> [args]"
filter= binary= image= cpus= bps= memory=
while [[ $1 == --(vitest|binary|image|cpus|disk-bps|memory) ]]; do
  [[ -n $2 ]] || { print -u2 -- "$1 takes a value"; print -u2 -- "$usage"; exit 64; }
  case $1 in
    --vitest) filter=$2 ;;
    --binary) binary=${2:a} ;;
    --image) image=$2 ;;
    --cpus) cpus=$2 ;;
    --disk-bps) bps=$2 ;;
    --memory) memory=$2 ;;
  esac
  shift 2
done
if [[ -n $binary ]]; then
  [[ -z $filter && -n $image && -n $cpus && -f $binary && $1 == <1-> ]] || { print -u2 -- "$usage"; exit 64; }
  runs=$1
  shift
  limits=()
  if [[ -n $bps ]]; then
    disks=$(docker run --rm --entrypoint /bin/sh "$image" -c \
      'for d in /sys/block/*/device; do [ ! -e "$d" ] || { d=${d%/device}; echo "/dev/${d##*/}"; }; done' 2>&1) ||
      { print -u2 -- "listing the disks of $image failed: $disks"; exit 2; }
    [[ -n $disks ]] || { print -u2 -- "$image lists no disk under /sys/block"; exit 2; }
    for disk in ${(f)disks}; do
      limits+=(--device-read-bps "$disk:$bps" --device-write-bps "$disk:$bps")
    done
    print -- "== disks ${(f)disks} at $bps a second"
  fi
  [[ -z $memory ]] || limits+=(--memory "$memory")
  logs=$(mktemp -d "${TMPDIR:-/tmp}/flake.XXXXXX") || exit 2
  failures='^test .*FAILED|^test result: F|^error|^docker: '
else
  [[ -z $image && -z $cpus && -z $bps && -z $memory ]] || { print -u2 -- "$usage"; exit 64; }
  checkout=$1 target=$2 runs=$3
  shift 3
  cd "$checkout" || exit 2
  target=${target:a}
fi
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
  failures='^ FAIL |^ +(Tests|Errors) |^No test files'
fi
failed=0
for run in {1..$runs}; do
  print -- "== run $run $(uptime | sed 's/.*load/load/')"
  if [[ -n $filter ]]; then
    NO_COLOR=1 RAYON_NUM_THREADS=2 node_modules/.bin/vp test run --maxWorkers 2 "$filter" "$@" >"$logs/$run.log" 2>&1
    code=$?
  elif [[ -n $binary ]]; then
    docker run --rm --cpus "$cpus" $limits -v "$binary:/flake/test:ro" "$image" /flake/test "$@" >"$logs/$run.log" 2>&1
    code=$?
  else
    CARGO_TARGET_DIR=$target CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=2 RAYON_NUM_THREADS=2 \
      cargo test --locked --no-fail-fast "$@" 2>&1 | rg '^test .*FAILED|^test result: F|^error|^    [a-z_:]+$' | sort -u
    code=${pipestatus[1]}
  fi
  if [[ -n $logs ]] && (( code == 0 )); then
    rm "$logs/$run.log"
  elif [[ -n $logs ]]; then
    rg "$failures" "$logs/$run.log"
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
