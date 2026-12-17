#!/bin/zsh
# Shows that a test pins a behavior: applies a change that disables the behavior in a clean scratch worktree, runs the
# tests, restores the tree, and reports whether the tests failed, which is the wanted outcome, with every failing test
# (`failing=N`) and five panic lines; a run that fails with no failing test (a change that does not build, or a cargo
# argument it refuses) reports BROKEN and counts as unpinned. A change is a `git diff` patch, or a substitution file
# (`*.sub`, see substitute.py), which still applies after an edit moves its lines. Changes joined by `+`
# (`a.sub+b.sub`) apply together as one mutation, for a control that needs both at once. The target directory holds the
# last mutation's artifacts, and cargo takes them as fresh in another worktree of the same sources, so never build your
# unit's worktree into it. A change that only a suite outside the cargo arguments pins reads as PASSED, so name the
# suites that hold the tests. The run passes `--locked -q --no-fail-fast`, and drops a copy of each from the cargo
# arguments before their `--`, which cargo would refuse; `--no-fail-fast` lists every suite that pins a change. The exit
# status is the check: through a pipe, read `unpinned=` in the last line instead. A command after `--` that starts with
# `go` runs as given in `bindings/go` in place of `cargo test`, for a mutation of the Go binding: `-- go test -race
# -run Test_X ./...`, with `CGO_LDFLAGS` naming a built `libkartta_ffi.a` in the environment. One that starts with `vp`
# runs in `bindings/node`, for the Node binding (`-- vp test run <file>`; the worktree needs its node_modules and built
# addon), and vitest's `FAIL` and `×` lines name the failing tests. A Go package that does not build (`[build failed]`)
# and a vitest run that collects no test (a file that does not transform) read BROKEN, with their compiler lines. One
# that starts with `sh`, `bash` or `zsh` runs as given in the worktree, for a script, and any non-zero exit reads as
# pinned.
# MUTATE_TIMEOUT=<seconds> bounds each test run: a run past it is killed with its whole process group and reads HUNG, a
# test the change deadlocks (one that waits on a handle the mutated code never releases). A hang is not counted as
# pinned, since CI shows it only as its own timeout: read the hanging test. The last line is `== done unpinned=N
# hung=M`, and the exit status is N + M. --rev <commit> first checks the scratch worktree out at that commit,
# detached, so a rerun after a fold tests the folded commit; without it the run tests the worktree's HEAD as it stands.
# --log <file> appends each line the run prints to stdout to the file as it prints it, so a caller killed before the
# end keeps every result so far. --dump <tree> shows whether a change the tests do not pin moves a real tree's dump:
# it dumps the unchanged scratch worktree, then each change that reads PASSED, through `harness dump one
# <scratch-worktree> <tree>` with --bin (edges by default), --language and --threads passed on, and prints under the
# PASSED line whether the mutant's dump equals the unchanged one's, row for row, and when it does not, the delta that
# the bin's comparer prints. Each mutant's bins build under their own dump cache key.
set -u
usage="usage: harness proof mutate [--rev <commit>] [--log <file>] [--dump <tree>
       [--bin edges|sites|implementors|includes|extracts|ambiguous|unbound] [--language L[,L...]] [--threads N]]
       <scratch-worktree> <target-dir>
       <patch|substitution>... -- <cargo test args | go test ... | vp test ... | sh <script> ...>"
[[ ${1:-} == (-h|--help) ]] && { print -- "$usage"; exit 0; }
rev= log=/dev/null tree= bin=edges dump_args=()
while [[ ${1:-} == (--rev|--log|--dump|--bin|--language|--threads) ]]; do
  case $1 in
    --rev) rev=${2:-} ;;
    --log) log=${2:-} ;;
    --dump) tree=${2:-}; [[ -n $tree ]] || { print -u2 -- "--dump takes a tree"; exit 64; } ;;
    *)
      [[ $1 == --bin ]] && bin=${2:-}
      dump_args+=("$1" "${2:-}") ;;
  esac
  shift $(( $# < 2 ? $# : 2 ))
done
(( $# >= 4 )) && [[ -n $log ]] || { print -u2 -- "$usage"; exit 64; }
if [[ -z $tree ]] && (( ${#dump_args} )); then
  print -u2 -- "--bin, --language and --threads go with --dump <tree>"
  exit 64
fi
case $bin in
  edges | sites | implementors | includes) compare=(edges delta) ;;
  extracts) compare=(symbols extracts) ;;
  ambiguous | unbound) compare=(edges "$bin") ;;
  *) print -u2 -- "--bin $bin is no dump bin"; exit 64 ;;
esac
wt=$1 target=$2
shift 2
[[ ${log:A} != ${wt:A}/* ]] || { print -u2 -- "--log $log lies in $wt, whose restore would delete it"; exit 64; }
print -n >> "$log" || { print -u2 -- "cannot append to --log $log"; exit 64; }
patches=()
while (( $# > 0 )) && [[ $1 != -- ]]; do
  parts=("${(@s:+:)1}")
  parts=("${(@)parts:A}")
  patches+=("${(j:+:)parts}")
  shift
done
[[ ${1:-} == -- ]] && (( ${#patches} )) || { print -u2 -- "$usage"; exit 64; }
shift
if [[ -n $(git -C "$wt" status --porcelain) ]]; then
  print -u2 -- "$wt has changes; pass a clean scratch worktree"
  exit 2
fi
if [[ -n $rev ]]; then
  if branch=$(git -C "$wt" symbolic-ref -q --short HEAD); then
    print -u2 -- "$wt is on branch $branch; --rev would detach it. Pass a worktree made with git worktree add --detach."
    exit 64
  fi
  git -C "$wt" checkout -q --detach "$rev" || { print -u2 -- "no such commit in $wt: $rev"; exit 2; }
fi
for patch in "${patches[@]}"; do
  for part in ${(s:+:)patch}; do
    [[ -r $part ]] || { print -u2 -- "no such change: $part"; exit 64; }
  done
done
substitute=("${HARNESS:?run through harness/harness}" proof substitute)
# Each substitution is checked before anything builds: every stale one is named here and reads STALE in its turn,
# and a run whose every change is stale stops before the build.
any_fresh=0
for patch in "${patches[@]}"; do
  fresh=1
  for part in ${(s:+:)patch}; do
    [[ $part == *.sub ]] || continue
    $substitute --check "$wt" "$part" || { print -u2 -- "STALE before any build: $part"; fresh=0; }
  done
  (( fresh )) && any_fresh=1
done
(( any_fresh )) || { print -u2 -- "every change is stale, so nothing is left to test"; exit 2; }
# Dumps the scratch worktree as it stands and sets $dumped to the dump's path; dump one's stderr says why it failed.
dump_tree() {
  dumped=$("$HARNESS" dump one "$wt" "$tree" "${dump_args[@]}") || return
  dumped=${dumped##*$'\n'}
}
# Prints whether the mutant's dump equals the unchanged tree's, and the delta the bin's comparer reads when it does not.
report_dump() {
  if ! dump_tree; then
    print -- "   the mutant's $bin dump of $tree failed: dump one's stderr says why" | tee -a "$log"
  elif cmp -s "$sorted_tip" <(LC_ALL=C sort -- "$dumped"); then
    print -- "   the mutant's $bin dump of $tree equals the unchanged tree's: the change moves no row of it" \
      | tee -a "$log"
  else
    print -- "   the mutant moves the $bin dump of $tree: harness ${compare[*]} $tip $dumped" | tee -a "$log"
    "$HARNESS" "${compare[@]}" "$sorted_tip" "$dumped" 2>&1 | sed 's/^/   /' | tee -a "$log"
  fi
}
# Takes back one mutation whole: the worktree was clean before it, so its HEAD is the state to return to.
undo() {
  git -C "$wt" checkout -q -- . && git -C "$wt" clean -fdq || { print -u2 -- "cannot restore $wt"; exit 2; }
}
# Runs a command in its own process group, kills the group past $1 seconds and exits 124 then, else as the command.
readonly KILLER='my $t = shift; my $p = fork // die "fork: $!"; if (!$p) { setpgrp(0, 0); exec @ARGV or exit 127 }
$SIG{ALRM} = sub { kill "TERM", -$p; sleep 2; kill "KILL", -$p; exit 124 }; alarm $t; waitpid($p, 0);
exit($? & 127 ? 128 + ($? & 127) : $? >> 8)'
# Runs the tests `--` names under MUTATE_TIMEOUT: the Go command in bindings/go, the vp command in bindings/node, a
# shell script in the worktree, or cargo test in the worktree.
run_tests() {
  local limit=()
  (( ${MUTATE_TIMEOUT:-0} > 0 )) && limit=(perl -e "$KILLER" "$MUTATE_TIMEOUT")
  case ${1:-} in
    go) (cd "$wt/bindings/go" && "${limit[@]}" "$@" 2>&1) ;;
    vp) (cd "$wt/bindings/node" && "${limit[@]}" "$@" 2>&1) ;;
    sh | bash | zsh) (cd "$wt" && "${limit[@]}" "$@" 2>&1) ;;
    *)
      local own=(--locked -q --quiet --no-fail-fast) cut=${argv[(i)--]}
      (cd "$wt" && "${limit[@]}" cargo test --locked -q --no-fail-fast "${(@)argv[1,cut-1]:|own}" "${(@)argv[cut,-1]}" \
        2>&1) ;;
  esac
}
# The lines that name a failing test, in cargo's, Go's and vitest's output (vitest's may carry colour codes): a vitest
# `FAIL` line names a test (`file > test`) or a file (`file [ file ]`), where Go's names a package.
failing=(-e '^---- ' -e '^\s*--- FAIL' -e '^(\x1b\[[0-9;]*m)*\s*(FAIL\s.*( > | \[ )|×)')
# vitest's tally when it collected no test.
no_tests='^(\x1b\[[0-9;]*m)*\s*Tests\s.*no tests'
# The lines that say why a run built nothing: cargo's and rustc's errors, Go's compiler lines, and vitest's errors with
# the transform's diagnostic.
build_errors=(-e '^error' -e '^\s*Caused by' -e '^\S+\.go:\d+:\d+: ' -e '^(\x1b\[[0-9;]*m)*\w*Error(\x1b\[[0-9;]*m)*: '
  -e '^\[[A-Z_]+\] ')
# Reads the run's failing tests out of $out: every line that names one, a vitest file that fails whole counting as
# one test, and every panic line.
read_failing() {
  names=(${(f)"$(rg "${failing[@]}" <<< "$out")"})
  panics=(${(f)"$(rg 'panicked at' <<< "$out")"})
}
# Prints every failing test's line, then five panic lines and how many more there are.
print_failing() {
  print -rl -- "${names[@]}" ${panics[1,5]} | sed 's/^/   /'
  (( ${#panics} <= 5 )) || print -- "   ... $(( ${#panics} - 5 )) more panic lines"
}
export CARGO_TARGET_DIR=$target
print -- "== testing $(git -C "$wt" log -1 --format='%h %s')" | tee -a "$log"
out=$(run_tests "$@")
rc=$?
if (( rc == 124 && ${MUTATE_TIMEOUT:-0} > 0 )); then
  print -- "the unchanged tree's tests outlived MUTATE_TIMEOUT=$MUTATE_TIMEOUT s, so no mutation can be read" \
    "against it" | tee -a "$log"
  exit 2
elif (( rc != 0 )); then
  read_failing
  print -- "the unchanged tree fails these tests, so no mutation can show that it pins anything: failing=${#names}" \
    | tee -a "$log"
  if (( ${#names} )); then
    print_failing | tee -a "$log"
  else
    print -- "   no test failed: the test command refused an argument or the tree does not build:" | tee -a "$log"
    rg -m 3 "${build_errors[@]}" <<< "$out" | sed 's/^/   /' | tee -a "$log"
  fi
  exit 2
fi
if [[ -n $tree ]]; then
  if ! dump_tree; then
    print -- "the unchanged tree's $bin dump of $tree failed: dump one's stderr says why" | tee -a "$log"
    exit 2
  fi
  tip=$dumped
  sorted_tip=$(mktemp /tmp/mutate-tip.XXXXXX) || exit 2
  LC_ALL=C sort -o "$sorted_tip" -- "$tip" || { rm -f -- "$sorted_tip"; exit 2; }
fi
fail=0
hung=0
done_changes=0
trap '[[ -z ${sorted_tip:-} ]] || rm -f -- "$sorted_tip"; undo' EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
for patch in "${patches[@]}"; do
  parts=("${(@s:+:)patch}")
  parts=("${(@)parts:t}")
  print -u2 -- "== change $(( done_changes += 1 )) of ${#patches}: ${(j:+:)parts}"
  stale=
  for part in ${(s:+:)patch}; do
    if [[ $part == *.sub ]]; then
      $substitute "$wt" "$part" >/dev/null || { stale=$part; break; }
    else
      git -C "$wt" apply "$part" || { print -u2 -- "patch does not apply: $part"; undo; exit 2; }
    fi
  done
  if [[ -n $stale ]]; then
    undo
    print -- "STALE $stale (its lines occur nowhere or more than once, so it proves nothing)" | tee -a "$log"
    (( fail += 1 ))
    continue
  fi
  out=$(run_tests "$@")
  rc=$?
  if (( rc == 0 )); then
    print -- "PASSED $patch (the tests do not pin it)" | tee -a "$log"
    (( fail += 1 ))
    [[ -z $tree ]] || report_dump
  elif (( rc == 124 && ${MUTATE_TIMEOUT:-0} > 0 )); then
    print -- "HUNG $patch (the run outlived MUTATE_TIMEOUT=$MUTATE_TIMEOUT s and was killed: a test hangs under it)" \
      | tee -a "$log"
    rg -m 5 -e '^test .* has been running' -e '^running' <<< "$out" | sed 's/^/   /' | tee -a "$log"
    (( hung += 1 ))
  elif [[ ${1:-} == (sh|bash|zsh) ]]; then
    print -- "FAILED $patch (pinned: the script exited $rc)" | tee -a "$log"
    [[ -n $out ]] && print -r -- "$out" | tail -3 | sed 's/^/   /' | tee -a "$log"
  elif read_failing; (( ${#names} )) && ! rg -q "$no_tests" <<< "$out"; then
    print -- "FAILED $patch (pinned) failing=${#names}" | tee -a "$log"
    print_failing | tee -a "$log"
  else
    print -- "BROKEN $patch (the run fails with no failing test, so it proves nothing)" | tee -a "$log"
    rg -m 3 "${build_errors[@]}" <<< "$out" | sed 's/^/   /' | tee -a "$log"
    (( fail += 1 ))
  fi
  undo
done
print -- "== done unpinned=$fail hung=$hung" | tee -a "$log"
exit $(( fail + hung ))
