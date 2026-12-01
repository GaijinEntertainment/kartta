#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat >&2 <<'EOF'
usage: harness proof layouts <empty-or-missing-dir>

Builds, with real git and no network, the repository layouts a change to how
kartta finds a root's repository has to hold, one directory each under <dir>,
and prints one row per layout: its name, the root to index, and what
`git rev-parse --show-toplevel --git-common-dir` answers from that root.

  plain             a repository with a commit: a.go, sub/b.go, a .gitignore
  nested-worktrees  plain, with a linked worktree inside it at .claude/worktrees/wt
  root-worktree     a linked worktree as the root; its repository sits beside it
  submodule         plain, with a submodule at ext/lib
  nested-clone      plain, with an untracked clone of its own at vendor/other
  separate-git-dir  a .git file naming a git directory outside the tree
  bare-gitfile      a bare repository in .bare, a .git file naming it, and a
                    worktree at main/; the root is the container
  bare-nogitfile    the same without the .git file
  root-in-repo      the root is sub/ of plain, below the repository's top
  below-worktree    a repository with a linked worktree at sub/wt; the root is
                    sub/, which holds the worktree (kartta #1279)
EOF
  exit 64
}

commit() {
  git -C "$1" add -A
  git -C "$1" -c user.name=layouts -c user.email=layouts@localhost commit -qm "$2"
}

seed() {
  mkdir -p "$1/sub"
  printf 'package a\n\nfunc A() {}\n' >"$1/a.go"
  printf 'package sub\n\nfunc B() {}\n' >"$1/sub/b.go"
  printf 'build/\n' >"$1/.gitignore"
}

repo() {
  git init -q -b main "$1"
  seed "$1"
  commit "$1" seed
}

row() {
  local name=$1 root=$2 top common
  top=$(git -C "$root" rev-parse --show-toplevel 2>/dev/null || printf -- '-')
  common=$(git -C "$root" rev-parse --git-common-dir 2>/dev/null || printf -- '-')
  printf '%-17s %s\n%17s top=%s common=%s\n' "$name" "$root" '' "$top" "$common"
}

main() {
  (( $# == 1 )) || usage
  [[ $1 == -h || $1 == --help ]] && usage
  mkdir -p -- "$1"
  local dir
  dir=$(cd -- "$1" && pwd -P)
  if [[ -n $(ls -A -- "$dir") ]]; then
    printf '%s is not empty\n' "$dir" >&2
    exit 2
  fi
  export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null

  repo "$dir/plain"

  repo "$dir/nested-worktrees"
  git -C "$dir/nested-worktrees" worktree add -q -b wt "$dir/nested-worktrees/.claude/worktrees/wt"

  repo "$dir/root-worktree-repo"
  git -C "$dir/root-worktree-repo" worktree add -q -b rooted "$dir/root-worktree"

  repo "$dir/submodule"
  git -C "$dir/submodule" -c protocol.file.allow=always submodule add -q "$dir/plain" ext/lib
  commit "$dir/submodule" submodule

  repo "$dir/nested-clone"
  git clone -q "$dir/plain" "$dir/nested-clone/vendor/other"

  git init -q -b main --separate-git-dir="$dir/separate-git-dir.git" "$dir/separate-git-dir"
  seed "$dir/separate-git-dir"
  commit "$dir/separate-git-dir" seed

  local kind
  for kind in bare-gitfile bare-nogitfile; do
    git clone -q --bare "$dir/plain" "$dir/$kind/.bare"
    git -C "$dir/$kind/.bare" worktree add -q "$dir/$kind/main" main
  done
  printf 'gitdir: ./.bare\n' >"$dir/bare-gitfile/.git"

  repo "$dir/below-worktree"
  git -C "$dir/below-worktree" worktree add -q -b below "$dir/below-worktree/sub/wt"

  row plain "$dir/plain"
  row nested-worktrees "$dir/nested-worktrees"
  row root-worktree "$dir/root-worktree"
  row submodule "$dir/submodule"
  row nested-clone "$dir/nested-clone"
  row separate-git-dir "$dir/separate-git-dir"
  row bare-gitfile "$dir/bare-gitfile"
  row bare-nogitfile "$dir/bare-nogitfile"
  row root-in-repo "$dir/plain/sub"
  row below-worktree "$dir/below-worktree/sub"
}

main "$@"
