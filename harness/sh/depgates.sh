#!/bin/zsh
# Usage: harness gates deps <repo> <sha>...: `cargo deny --locked check` on each commit alone, in a scratch worktree:
# advisories, bans, licences and sources, against the root manifest and its `deny.toml`, as CI's `deny` job checks
# them. It runs advisories on every commit, where a pull request's CI runs them only when it changes `Cargo.lock` or
# `deny.toml` (ADR 4.94), and they fetch the RustSec database and read crates.io's index for yanked versions. The tool
# is cargo-deny at the version CI's pinned `cargo-deny-action` installs, not the one on PATH, built on first use into
# <cache>/tools/cargo-deny-<version> (cap that build with CARGO_BUILD_JOBS). A commit whose ci.yml pins another
# revision of the action fails with that line, since the version below answers to the revision beside it. Each <sha> is
# resolved in <repo>. Prints cargo-deny's errors, without its warnings and inclusion graphs, and one status line per
# commit, then `== done failed=N`, and exits with the number of failed commits.
set -u
(( $# >= 2 )) || { print -u2 -- "usage: harness gates deps <repo> <sha>..."; exit 64; }
# constraint: cargo-deny-action v2.1.5 installs cargo-deny 0.22.2 (ADR 4.94); move both together
action=EmbarkStudios/cargo-deny-action@bb119f768ea239e765aeaef5769558d4f21213aa
version=0.22.2
tool=${HARNESS_CACHE:?run through harness/harness}/tools/cargo-deny-$version
if [[ ! -x $tool/bin/cargo-deny ]]; then
  cargo install --locked --quiet --root "$tool" "cargo-deny@$version" || exit 1
fi
repo=${1:A}
shift
shas=()
for rev in "$@"; do shas+=("$(git -C "$repo" rev-parse --verify "$rev^{commit}")") || exit 1; done
worktree=$(mktemp -d /tmp/depgates.XXXXXX)
rmdir "$worktree"
git -C "$repo" worktree add -q --detach "$worktree" "${shas[1]}" || exit 1
trap 'git -C "$repo" worktree remove --force "$worktree"' EXIT
trap 'exit 130' INT TERM
failed=0
for sha in "${shas[@]}"; do
  git -C "$worktree" checkout -q "$sha" || { (( failed += 1 )); continue; }
  print -- "== deps gates on $(git -C "$worktree" log -1 --format='%h %s')"
  cd "$worktree" || exit 1
  if ! rg -qF -- "$action" .github/workflows/ci.yml; then
    print -- "ci.yml pins no $action; set the cargo-deny version its pin installs in depgates.sh"
    rg -n -- 'cargo-deny-action@' .github/workflows/ci.yml
    rc=64
  else
    "$tool/bin/cargo-deny" --locked --log-level error check --hide-inclusion-graph
    rc=$?
  fi
  print -- "deny $rc"
  (( failed += rc != 0 ))
  cd /
done
print -- "== done failed=$failed"
exit $failed
