#!/bin/zsh
# Usage: harness gates node <repo> <target-dir> <sha>...: the Node gates on each commit alone, in a scratch worktree.
(( $# >= 3 )) || { print -u2 -- "usage: harness gates node <repo> <target-dir> <sha>..."; exit 64; }
repo=$1 target=$2
shift 2
worktree=$(mktemp -d /tmp/nodegates.XXXXXX)
rmdir "$worktree"
git -C "$repo" worktree add --detach "$worktree" "$1" || exit 1
cd "$worktree/bindings/node" || exit 1
failed=0
step() { echo "$1 $2"; (( $2 == 0 )) || (( failed += 1 )); }
for sha in "$@"; do
  git -C "$worktree" checkout -q "$sha" || exit 1
  echo "== gates on $sha"
  npm ci --ignore-scripts --no-audit --no-fund 2>&1 | tail -1
  ci=${pipestatus[1]}
  (( ci == 0 )) || { step "npm ci" $ci; continue; }
  export PATH="$PWD/node_modules/.bin:$PATH"
  vp fmt --check --threads=2 2>&1 | tail -1; step fmt ${pipestatus[1]}
  vp lint --threads=2 2>&1 | tail -3; step lint ${pipestatus[1]}
  vp run typecheck 2>&1 | tail -2; step typecheck ${pipestatus[1]}
  CARGO_TARGET_DIR=$target CARGO_BUILD_JOBS=2 vp run build 2>&1 | tail -1; step build ${pipestatus[1]}
  vp test --maxWorkers 2 2>&1 | sed 's/\x1b\[[0-9;]*m//g' | rg 'Test Files|Tests  |FAIL' -; step test ${pipestatus[1]}
  ../../scripts/version.sh --check; step versions $?
  rm -f kartta.*.node(N)
done
cd /
git -C "$repo" worktree remove --force "$worktree"
print -- "== done failed=$failed"
exit $(( failed > 0 ))
