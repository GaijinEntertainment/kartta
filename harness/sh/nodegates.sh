#!/bin/zsh
# Usage: harness gates node <repo> <target-dir> <jobs> <sha>...: the Node gates on each commit alone, in a scratch
# worktree, with fmt, lint, the build and the tests capped at <jobs> threads.
usage="usage: harness gates node <repo> <target-dir> <jobs> <sha>..."
(( $# >= 4 )) || { print -u2 -- "$usage"; exit 64; }
repo=${1:a} target=${2:a} jobs=$3
shift 3
if [[ $jobs != <1-> ]] || git -C "$repo" rev-parse -q --verify "$jobs^{commit}" >/dev/null; then
  print -u2 -- "<jobs> is a thread count, and $jobs is not one or names a commit"
  print -u2 -- "$usage"
  exit 64
fi
worktree=$(mktemp -d /tmp/nodegates.XXXXXX)
rmdir "$worktree"
git -C "$repo" worktree add --detach "$worktree" "$1" || exit 1
cd "$worktree/bindings/node" || exit 1
failed=0
step() { echo "$1 $2"; (( $2 == 0 )) || (( failed += 1 )); }
for sha in "$@"; do
  if ! commit=$(git -C "$repo" rev-parse -q --verify "$sha^{commit}"); then
    print -u2 -- "no such commit in $repo: $sha"
    exit 1
  fi
  git -C "$worktree" checkout -q "$commit" || exit 1
  echo "== gates on $sha: $(git -C "$worktree" log -1 --format='%h %s')"
  npm ci --ignore-scripts --no-audit --no-fund 2>&1 | tail -1
  ci=${pipestatus[1]}
  (( ci == 0 )) || { step "npm ci" $ci; continue; }
  export PATH="$PWD/node_modules/.bin:$PATH"
  vp fmt --check --threads=$jobs 2>&1 | tail -1; step fmt ${pipestatus[1]}
  vp lint --threads=$jobs 2>&1 | tail -3; step lint ${pipestatus[1]}
  vp run typecheck 2>&1 | tail -2; step typecheck ${pipestatus[1]}
  CARGO_TARGET_DIR=$target CARGO_BUILD_JOBS=$jobs vp run build 2>&1 | tail -1; step build ${pipestatus[1]}
  RAYON_NUM_THREADS=$jobs vp test --maxWorkers $jobs 2>&1 | sed 's/\x1b\[[0-9;]*m//g' | rg 'Test Files|Tests  |FAIL' -; step test ${pipestatus[1]}
  ../../scripts/version.sh --check; step versions $?
  rm -f kartta.*.node(N)
done
cd /
git -C "$repo" worktree remove --force "$worktree"
print -- "== done failed=$failed"
exit $(( failed > 0 ))
