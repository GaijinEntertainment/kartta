#!/bin/zsh
# Usage: harness gates lint <repo> <sha>...: the gates of a change that touches no Rust, on each commit alone in a scratch
# worktree: actionlint on every workflow, shellcheck on scripts/*.sh, rumdl check on the tree, mdlinks.py on the
# Markdown files the commit changes (local links only; run mdlinks.py --urls by hand for the web ones) and
# scripts/version.sh --check. Builds nothing, so it takes seconds where `gates rust` builds and tests the
# workspace. Exits with the number of failed gates.
set -u
(( $# >= 2 )) || { print -u2 -- "usage: harness gates lint <repo> <sha>..."; exit 64; }
repo=${1:a}
shift
worktree=$(mktemp -d /tmp/lintgates.XXXXXX)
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
  print -- "== lint gates on $(git -C "$worktree" log -1 --format='%h %s')"
  cd "$worktree" || exit 1
  actionlint 2>&1 | tail -5; rc=${pipestatus[1]}; print -- "actionlint $rc"; (( failed += rc != 0 ))
  shellcheck scripts/*.sh 2>&1 | tail -5; rc=${pipestatus[1]}; print -- "shellcheck $rc"; (( failed += rc != 0 ))
  rumdl check . 2>&1 | tail -2; rc=${pipestatus[1]}; print -- "rumdl $rc"; (( failed += rc != 0 ))
  changed=("${(@f)$(git diff-tree --no-commit-id --name-only --diff-filter=AM -r HEAD -- '*.md')}")
  if [[ -n ${changed[1]-} ]]; then
    "${HARNESS:?run through harness/harness}" gates links "$worktree" "${changed[@]}" 2>&1 | tail -5; rc=${pipestatus[1]}
  else
    rc=0
  fi
  print -- "links $rc"; (( failed += rc != 0 ))
  scripts/version.sh --check 2>&1 | tail -2; rc=${pipestatus[1]}; print -- "versions $rc"; (( failed += rc != 0 ))
  cd /
done
git -C "$repo" worktree remove --force "$worktree"
print -- "== done failed=$failed"
exit $failed
