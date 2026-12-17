#!/bin/zsh
# Usage: harness gates go <repo> <target-dir> <threads> <sha>...: the Go gates on each commit alone, in a scratch worktree.
# Compares bindings/go/kartta.h with the library's, as CI does, and builds libkartta_ffi.a from the commit into
# <target-dir>, then runs `go vet` and `go test -race` on bindings/go with the archive's directory in CGO_LDFLAGS, and
# `govulncheck` at the version the commit's ci.yml pins (it fetches the tool and the advisory database), every step
# capped at <threads>. Prints one status line per gate and exits with the number of failed gates. Keep <target-dir>
# apart from the Rust gates' target only if their runs overlap.
(( $# >= 4 )) || { print -u2 -- "usage: harness gates go <repo> <target-dir> <threads> <sha>..."; exit 64; }
repo=${1:a} target=${2:A} threads=$3
shift 3
worktree=$(mktemp -d /tmp/gogates.XXXXXX)
rmdir "$worktree"
git -C "$repo" worktree add -q --detach "$worktree" "$1" || exit 1
failed=0
for sha in "$@"; do
  if ! commit=$(git -C "$repo" rev-parse -q --verify "$sha^{commit}"); then
    print -u2 -- "no such commit in $repo: $sha"
    (( failed += 1 ))
    continue
  fi
  git -C "$worktree" checkout -q "$commit" || { (( failed += 1 )); continue; }
  print -- "== go gates on $(git -C "$worktree" log -1 --format='%h %s')"
  cmp -s "$worktree/crates/kartta-ffi/include/kartta.h" "$worktree/bindings/go/kartta.h"
  header=$?
  print -- "header $header"
  (( failed += (header != 0) ))
  (cd "$worktree" && CARGO_TARGET_DIR=$target CARGO_BUILD_JOBS=$threads cargo build --locked -q -p kartta-ffi 2>&1) | tail -3
  build=${pipestatus[1]}
  print -- "archive $build"
  if (( build != 0 )); then (( failed += 1 )); continue; fi
  cd "$worktree/bindings/go" || exit 1
  GOMAXPROCS=$threads go vet ./... 2>&1 | tail -5
  vet=${pipestatus[1]}
  print -- "vet $vet"
  CGO_LDFLAGS="-L$target/debug" GOMAXPROCS=$threads go test -race -p "$threads" -count=1 ./... 2>&1 | tail -8
  test=${pipestatus[1]}
  print -- "test $test"
  vuln_at=$(rg -o -m1 'govulncheck@v[0-9.]+' "$worktree/.github/workflows/ci.yml")
  if [[ -n $vuln_at ]]; then
    GOMAXPROCS=$threads go run "golang.org/x/vuln/cmd/$vuln_at" ./... 2>&1 | tail -5
    vuln=${pipestatus[1]}
  else
    vuln=0
    print -- "no govulncheck pin in ci.yml"
  fi
  print -- "govulncheck $vuln"
  (( failed += (vet != 0) + (test != 0) + (vuln != 0) ))
  cd /
done
git -C "$repo" worktree remove --force "$worktree"
print -- "== done failed=$failed"
exit $failed
