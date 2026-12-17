#!/bin/zsh
# usage: harness time cargo <checkout> <jobs> <name>[:<key>=<value>,...]...
# Builds kartta-mcp, the staticlib-only libkartta_ffi.a and the Node addon in turn into one target directory per
# candidate, <cache>/scratch/candidates-<name>, emptied before the candidate's first build, under a profile that
# inherits release with the given settings, passed through --config so the checkout stays unchanged. Prints wall and
# CPU per step, then the instructions retired summed and the peak memory footprint maximized over the step's rustc
# runs, each run under /usr/bin/time -l through RUSTC_WRAPPER, which leaves out the linker a rustc spawns and the build
# scripts' runs; then each artifact's bytes. A step that fails prints FAILED with cargo's exit status and skips the rest
# of its candidate, and the run exits 1.
set -u
wrapper=${0:A:h}/rustc-time
cd "$1" || exit 1
jobs=$2
shift 2
export CARGO_BUILD_JOBS=$jobs RUST_TEST_THREADS=$jobs RAYON_NUM_THREADS=$jobs
failed=0
measure() {
  local out code runs
  export HARNESS_RUSTC_TIMES=$CARGO_TARGET_DIR/rustc-times
  rm -rf "$HARNESS_RUSTC_TIMES"
  mkdir -p "$HARNESS_RUSTC_TIMES" || exit 1
  out=$(RUSTC_WRAPPER=$wrapper /usr/bin/time -l "$@" 2>&1)
  code=$?
  print -r -- "$out" | rg --no-config 'real|error|warning: unused' -
  runs=($HARNESS_RUSTC_TIMES/*(N))
  if (( $#runs )); then
    awk '/ instructions retired$/ { ins += $1 } / peak memory footprint$/ && $1 > peak { peak = $1 }
      END { printf "rustc runs=%d instructions=%.0f peak_footprint_bytes=%.0f\n", ARGC - 1, ins, peak }' $runs
  else
    echo "rustc runs=0"
  fi
  (( code == 0 )) || { echo "FAILED exit $code"; failed=1; }
  return $code
}
for spec in "$@"; do
  name=${spec%%:*}
  settings=()
  if [[ $spec == *:* ]]; then
    for kv in ${(s:,:)${spec#*:}}; do
      key=${kv%%=*}
      value=${kv#*=}
      if [[ $value == <-> ]]; then
        settings+=(--config "profile.$name.$key=$value")
      else
        settings+=(--config "profile.$name.$key=\"$value\"")
      fi
    done
  fi
  settings+=(--config "profile.$name.inherits=\"release\"")
  export CARGO_TARGET_DIR=$HARNESS_CACHE/scratch/candidates-$name
  rm -rf "$CARGO_TARGET_DIR"
  echo "== $name $(uptime)"
  echo "-- kartta-mcp"
  measure cargo build --locked -q --profile "$name" "${settings[@]}" -p kartta-mcp || continue
  echo "-- archive"
  measure cargo rustc --locked -q --profile "$name" "${settings[@]}" -p kartta-ffi --crate-type staticlib || continue
  echo "-- addon"
  measure cargo build --locked -q --profile "$name" "${settings[@]}" -p kartta-node || continue
  echo "-- probe example"
  measure cargo build --locked -q --profile "$name" "${settings[@]}" -p kartta-fs --example probe || continue
  echo "-- sizes"
  for f in kartta-mcp libkartta_ffi.a libkartta_node.dylib; do
    print -r -- "$name $f $(wc -c <"$CARGO_TARGET_DIR/$name/$f")"
  done
done
echo "== done failed=$failed"
exit $failed
