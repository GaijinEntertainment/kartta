#!/bin/zsh
# Run the Rust gates on each commit given, in the scratch worktree, one after another. It checks each commit out
# there, so it refuses a worktree on a branch: pass one made with `git worktree add --detach`.
set -u
usage="usage: harness gates rust <detached-scratch-worktree> <target-dir> <jobs> <commit>..."
[[ ${1:-} == (-h|--help) ]] && { print -- "$usage"; exit 0; }
(( $# >= 4 )) || { print -u2 -- "$usage"; exit 64; }
wt=$1 target=$2 jobs=$3
shift 3
export CARGO_TARGET_DIR=$target CARGO_BUILD_JOBS=$jobs RUST_TEST_THREADS=$jobs RAYON_NUM_THREADS=$jobs
cd "$wt" || exit 2
if branch=$(git symbolic-ref -q --short HEAD); then
  print -u2 -- "$wt is on branch $branch; gates.sh would detach it. Pass a worktree made with git worktree add --detach."
  exit 64
fi
fail=0
for c in "$@"; do
  git checkout -q --detach "$c" || exit 2
  echo "== $c $(git log -1 --format=%s)"
  cargo fmt --all --check || { echo "FAIL fmt $c"; fail=1; }
  if git ls-files -z -- '*.rs' | LC_ALL=en_US.UTF-8 xargs -0 grep -nHE '^.{121,}'; then echo "FAIL width $c"; fail=1; fi
  if [ -f notices/generate.py ]; then python3 notices/generate.py >/dev/null 2>&1 && git diff --quiet -- notices/ || { echo "FAIL notices $c"; fail=1; git checkout -q -- notices/ 2>/dev/null; }; fi
  cargo clippy --locked --workspace --all-targets --all-features -q -- -D warnings || { echo "FAIL clippy $c"; fail=1; }
  RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --all-features --no-deps -q || { echo "FAIL doc $c"; fail=1; }
  out=$(cargo test --locked --workspace --all-features -q 2>&1)
  test_status=$?
  print -r -- "$out" | rg -e '^test result: FAILED' -e 'panicked' -e '^error' -e 'FAILED'
  print -r -- "$out" | awk '/^test result:/ { suites++
      for (i = 2; i <= NF; i++) { if ($i ~ /^passed;/) passed += $(i-1); if ($i ~ /^failed;/) failed += $(i-1) } }
    END { printf "tests passed=%d failed=%d suites=%d\n", passed, failed, suites }'
  (( test_status == 0 )) || { echo "FAIL test $c"; fail=1; }
done
echo "== done fail=$fail"
exit $fail
