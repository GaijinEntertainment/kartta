#!/bin/zsh
# Runs the tip's tests of one crate against the base's code, to show that a change's new tests fail without it. It adds
# a detached scratch worktree of the kartta repository at <base> under a fresh /tmp directory, which also holds the
# target directory, and removes both on every exit. Taken from <tip>: the whole crates/<crate>/tests directory (files
# the tip deleted are deleted), a src file that is only a test module (src/**/tests.rs, src/**/tests/*.rs) where the
# base holds that file, and an in-file test module where both sides end their file with it (a column-0 #[cfg(test)]
# followed by "mod <name> {"): the base's file up to its module, then the tip's module. Every other changed src file
# stays as the base has it, and the script lists it. Each test target runs alone (--lib, --bins, then each --test), so
# a target the base's code cannot build reads BUILD-ERROR with cargo's first errors and the others still run. It prints
# each target's failing tests with their count, then "== done failed=N build_errors=N"; it exits 0 when every target
# built, 1 when one did not or when no test ran at all (it prints NO TESTS RAN: the filter matches test names, so a test
# file's name selects none), 2 when the worktree could not be set up, and 64 on bad usage. The thread budget comes from
# CARGO_BUILD_JOBS (default 4), which also sets RUST_TEST_THREADS and RAYON_NUM_THREADS where they are unset.
setopt err_exit no_unset pipe_fail
usage="usage: harness proof tests-on-base <base> <tip> <crate> [<test-name-filter>]  (the filter matches test names, not file names)"
[[ ${1:-} == (-h|--help) ]] && { print -- "$usage"; exit 0; }
(( $# == 3 || $# == 4 )) || { print -u2 -- "$usage"; exit 64; }
repo=${KARTTA_REPO:-${HARNESS_KARTTA:?run through harness/harness}}
base=$(git -C "$repo" rev-parse --verify --quiet "$1^{commit}") || { print -u2 -- "no such commit: $1"; exit 64; }
tip=$(git -C "$repo" rev-parse --verify --quiet "$2^{commit}") || { print -u2 -- "no such commit: $2"; exit 64; }
crate=$3
filter=()
[[ -n ${4:-} ]] && filter=("$4")
dir=crates/$crate
for side in $base $tip; do
  git -C "$repo" cat-file -e "${side}:$dir/Cargo.toml" 2>/dev/null \
    || { print -u2 -- "no $dir/Cargo.toml at $side"; exit 64; }
done
jobs=${CARGO_BUILD_JOBS:-4}
export CARGO_BUILD_JOBS=$jobs RUST_TEST_THREADS=${RUST_TEST_THREADS:-$jobs}
export RAYON_NUM_THREADS=${RAYON_NUM_THREADS:-$jobs}

scratch=$(mktemp -d /tmp/kartta-testsonbase.XXXXXX)
wt=$scratch/worktree
export CARGO_TARGET_DIR=$scratch/target
# Every process this script started, deepest first: an interrupted run stops them, and waits for each process that
# names the scratch directory (rustc, a test binary) to end, before it removes the directory.
descendants() {
  local child
  for child in $(ps -A -o pid= -o ppid= | awk -v parent=$1 '$2 == parent { print $1 }'); do
    descendants $child
    print -- $child
  done
}
cleanup() {
  local running
  running=($(descendants $))
  (( $#running )) && kill -TERM $running 2>/dev/null
  for _ in {1..50}; do
    pkill -TERM -f -- "$scratch" || break
    sleep 0.2
  done
  git -C "$repo" worktree remove --force "$wt" 2>/dev/null || git -C "$repo" worktree prune || true
  rm -rf -- "$scratch" || true
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# The line that opens a file's trailing test module, or 0 when the file does not end with one.
test_module_line() {
  awk 'prev ~ /^#\[cfg\(test\)\]$/ && $0 ~ /^mod [A-Za-z0-9_]+ \{$/ { at = NR - 1 } { prev = $0; last = $0 }
    END { print (at && last == "}") ? at : 0 }'
}

git -C "$repo" worktree add -q --detach "$wt" "$base" || exit 2
print -- "== base $(git -C "$repo" log -1 --format='%h %s' "$base")"
print -- "== tip  $(git -C "$repo" log -1 --format='%h %s' "$tip")"
taken=0
if git -C "$repo" cat-file -e "${tip}:$dir/tests" 2>/dev/null; then
  taken=$(git -C "$repo" diff --name-only "$base" "$tip" -- "$dir/tests" | wc -l | tr -d ' ')
  git -C "$wt" checkout -q "$tip" -- "$dir/tests" || exit 2
fi
for gone in ${(f)"$(git -C "$repo" diff --name-only --diff-filter=D "$base" "$tip" -- "$dir/tests")"}; do
  rm -f -- "$wt/$gone"
done
print -- "taken: $dir/tests ($taken files changed)"
changed=$(git -C "$repo" diff --name-only --diff-filter=AM "$base" "$tip" -- "$dir/src" | rg '\.rs$' || true)
for file in ${(f)changed}; do
  if [[ $file == */tests.rs || $file == */tests/*.rs ]]; then
    git -C "$wt" checkout -q "$tip" -- "$file" || exit 2
    print -- "taken: $file (a test module file)"
    continue
  fi
  if ! git -C "$repo" cat-file -e "${base}:$file" 2>/dev/null; then
    print -- "left on base: $file (the tip adds it, and it is no test module file)"
    continue
  fi
  base_text=$(git -C "$repo" show "${base}:$file")
  tip_text=$(git -C "$repo" show "${tip}:$file")
  base_at=$(print -r -- "$base_text" | test_module_line)
  tip_at=$(print -r -- "$tip_text" | test_module_line)
  if (( base_at == 0 || tip_at == 0 )); then
    print -- "left on base: $file (it does not end with a test module on both sides)"
    continue
  fi
  tip_module=$(print -r -- "$tip_text" | tail -n +$tip_at)
  if [[ $(print -r -- "$base_text" | tail -n +$base_at) == "$tip_module" ]]; then
    print -- "left on base: $file (its test module is the same on both sides)"
    continue
  fi
  { print -r -- "$base_text" | head -n $(( base_at - 1 )); print -r -- "$tip_module" } > "$wt/$file.spliced"
  mv -- "$wt/$file.spliced" "$wt/$file"
  print -- "taken: $file (the tip's test module, from line $tip_at)"
done

targets=()
[[ -f $wt/$dir/src/lib.rs ]] && targets+=(--lib)
[[ -f $wt/$dir/src/main.rs || -d $wt/$dir/src/bin ]] && targets+=(--bins)
for test_file in $wt/$dir/tests/*.rs(N) $wt/$dir/tests/*/main.rs(N); do
  name=${${test_file#$wt/$dir/tests/}%.rs}
  targets+=("--test=${name%/main}")
done
failed=0 broken=0 ran=0
for target in $targets; do
  case $target in
    --lib) label=lib ;;
    --bins) label=bins ;;
    *) label=tests/${target#--test=}.rs ;;
  esac
  out=$(cd "$wt" && cargo test --locked -p "$crate" "$target" -- "${filter[@]}" 2>&1) && test_status=0 || test_status=$?
  results=$(print -r -- "$out" | rg '^test result:' || true)
  if (( test_status != 0 )) && [[ -z $results ]]; then
    print -- "BUILD-ERROR $label"
    print -r -- "$out" | rg -m 3 '^error' | sed 's/^/   /' || true
    broken=$(( broken + 1 ))
    continue
  fi
  names=$(print -r -- "$out" | rg -o -r '$1' '^test (\S+) \.\.\. FAILED$' || true)
  failing=()
  [[ -n $names ]] && failing=("${(@f)names}")
  count=${#failing}
  passed=$(print -r -- "$results" \
    | awk '{ for (i = 2; i <= NF; i++) if ($i ~ /^passed;/) n += $(i-1) } END { print n + 0 }')
  print -- "$label failed=$count passed=$passed"
  [[ -n $names ]] && print -r -- "$names" | sed 's/^/   /'
  failed=$(( failed + count ))
  ran=$(( ran + count + passed ))
done
print -- "== done failed=$failed build_errors=$broken"
if (( ran == 0 && broken == 0 )); then
  print -- "NO TESTS RAN: no target ran a test${filter:+ whose name matches '${filter[1]}'};" \
    "the filter matches test names (cargo test's), not a test file's name, which --test selects"
  exit 1
fi
(( broken == 0 ))
