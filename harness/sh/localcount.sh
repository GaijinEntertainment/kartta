#!/bin/zsh
# usage: harness symbols locals <extract-bin> <tree> <glob>... : body-local symbols by language and kind over the tree's tracked
# files that match the globs; `KIND=Function` also lists each local of that kind on stdout.
set -eu -o pipefail
(( $# >= 3 )) || { print -u2 -- "usage: harness symbols locals <extract-bin> <tree> <glob>..."; exit 64; }
bin=$1 tree=$2
shift 2
kinds=${0:A:h:h}/lib/localkinds.py
cd "$tree"
if [[ -n ${KIND:-} ]]; then
  git ls-files -z -- "$@" | xargs -0 -n 200 "$bin" | python3 -I "$kinds" --list "$KIND"
else
  git ls-files -z -- "$@" | xargs -0 -n 200 "$bin" | python3 -I "$kinds"
fi
