#!/bin/zsh
# usage: harness gates rust [--log <file>] <detached-scratch-worktree> <target-dir> <jobs> <commit>...
#        harness gates rust [--log <file>] --width <repo> <commit>...
#
# Run the Rust gates on each commit given, in the scratch worktree, one after another. It checks each commit out
# there, so it refuses a worktree on a branch: pass one made with `git worktree add --detach`. A commit that passes
# every gate is recorded in <target-dir>/gates-passed by its tree, its parent's tree and this script, and a commit that
# matches a record is skipped; delete the file to run them again. --width runs the width check alone, in any checkout
# of the repository, with no checkout of the commits and no build. --log <file> appends each result line to the file as
# it is printed, so a caller killed in the middle of a series keeps the results of the commits gated so far.
set -u
usage="usage: harness gates rust [--log <file>] <detached-scratch-worktree> <target-dir> <jobs> <commit>...
       harness gates rust [--log <file>] --width <repo> <commit>..."
[[ ${1:-} == (-h|--help) ]] && { print -- "$usage"; exit 0; }
width_only=0 log=
while (( $# > 0 )); do
  case $1 in
    --width) width_only=1; shift ;;
    --log) (( $# >= 2 )) || { print -u2 -- "$usage"; exit 64; }; log=${2:A}; shift 2 ;;
    *) break ;;
  esac
done
say() {
  if [[ -n $log ]]; then
    print -r -- "$1" >> "$log" || { print -u2 -- "cannot append to $log"; exit 2; }
  fi
  print -r -- "$1"
}
if (( width_only )); then
  (( $# >= 2 )) || { print -u2 -- "$usage"; exit 64; }
  cd "$1" || exit 2
  shift
else
  (( $# >= 4 )) || { print -u2 -- "$usage"; exit 64; }
  wt=$1 target=$2 jobs=$3
  shift 3
  export CARGO_TARGET_DIR=$target CARGO_BUILD_JOBS=$jobs RUST_TEST_THREADS=$jobs RAYON_NUM_THREADS=$jobs
  self=$(git hash-object -- "$0") || exit 2
  passed=$target/gates-passed
  cd "$wt" || exit 2
  if branch=$(git symbolic-ref -q --short HEAD); then
    print -u2 -- "$wt is on branch $branch; gates.sh would detach it. Pass a worktree made with git worktree add --detach."
    exit 64
  fi
fi
# Prints each line that commit $1 adds to a .rs file past 120 characters as <path>:<line>:<text>, and succeeds when
# there is one. A series gated from a base CI passed then holds the same long lines as a check of the whole tree, and
# each long line is named once, at the commit that adds it.
long_added_lines() {
  local LC_ALL=en_US.UTF-8 text file= line=0 in_hunk=0 found=1
  while IFS= read -r text; do
    if [[ $text == 'diff --git '* ]]; then
      in_hunk=0
    elif [[ $text == '@@ '* ]]; then
      in_hunk=1
      line=${${text#*+}%%[, ]*}
    elif (( ! in_hunk )); then
      [[ $text == '+++ b/'* ]] && file=${text#'+++ b/'}
    elif [[ $text == +* ]]; then
      (( ${#text} > 121 )) && { print -r -- "$file:$line:${text#+}"; found=0; }
      (( line += 1 ))
    fi
  done < <(git show --format= --diff-merges=first-parent -M -U0 --no-color --no-ext-diff "$1" -- '*.rs')
  return $found
}
msrv_check() {
  local msrv=$(rg -or '$1' '^rust-version = "([0-9.]+)"' Cargo.toml)
  [[ -n $msrv ]] || { say "cannot read rust-version from Cargo.toml"; return 1; }
  [[ $msrv == <->.<-> ]] && msrv+=.0
  # constraint: cargo +<version> installs a missing toolchain
  rustup toolchain list | rg -q "^$msrv-" ||
    { say "toolchain $msrv is not installed: rustup toolchain install $msrv --profile minimal"; return 1; }
  cargo +$msrv check --locked --workspace --exclude kartta-node --all-features -q
}
fail=0
for c in "$@"; do
  git rev-parse -q --verify "$c^{commit}" >/dev/null || { print -u2 -- "no such commit: $c"; exit 2; }
  say "== $c $(git log -1 --format=%s "$c")"
  if (( ! width_only )); then
    key="$self $(git rev-parse -q --verify "$c^^{tree}") $(git rev-parse "$c^{tree}")"
    if [[ -r $passed ]] && grep -qxF -- "$key" "$passed"; then
      say "SKIP $c: it passed every gate before, as $passed records"
      continue
    fi
    git checkout -q --detach "$c" || exit 2
  fi
  failed=0
  if long=$(long_added_lines "$c"); then say "$long"; say "FAIL width $c"; failed=1; fi
  if (( width_only )); then
    (( fail |= failed ))
    continue
  fi
  cargo fmt --all --check || { say "FAIL fmt $c"; failed=1; }
  if [ -f notices/generate.py ]; then python3 notices/generate.py >/dev/null 2>&1 && git diff --quiet -- notices/ || { say "FAIL notices $c"; failed=1; git checkout -q -- notices/ 2>/dev/null; }; fi
  cargo clippy --locked --workspace --all-targets --all-features -q -- -D warnings || { say "FAIL clippy $c"; failed=1; }
  msrv_check || { say "FAIL msrv $c"; failed=1; }
  RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --all-features --no-deps -q || { say "FAIL doc $c"; failed=1; }
  out=$(cargo test --locked --workspace --all-features -q 2>&1)
  test_status=$?
  failing=$(print -r -- "$out" | rg -e '^test result: FAILED' -e 'panicked' -e '^error' -e 'FAILED')
  [[ -z $failing ]] || say "$failing"
  say "$(print -r -- "$out" | awk '/^test result:/ { suites++
      for (i = 2; i <= NF; i++) { if ($i ~ /^passed;/) passed += $(i-1); if ($i ~ /^failed;/) failed += $(i-1) } }
    END { printf "tests passed=%d failed=%d suites=%d\n", passed, failed, suites }')"
  (( test_status == 0 )) || { say "FAIL test $c"; failed=1; }
  (( failed )) || print -r -- "$key" >> "$passed"
  (( fail |= failed ))
done
say "== done fail=$fail"
exit $fail
