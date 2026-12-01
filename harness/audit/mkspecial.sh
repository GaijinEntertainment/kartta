#!/bin/zsh
# Usage: harness audit special <dir>: makes, in a new or empty <dir>, a Go module that holds special files, which git keeps
# none of: `go.mod`, `pkg/a.go` (a held, claimed file), and the fifos `pipe.go` (named like a Go file, so the go graph
# claims it by name) and `pipe` (no language claims it). Point `parity.py call`, `wirecall` or a test's root at <dir>,
# and delete it after the run. A socket needs a live listener, so a test that wants one binds it itself.
set -eu
(( $# == 1 )) || { print -u2 -- "usage: harness audit special <dir>"; exit 64; }
dir=$1
mkdir -p "$dir"
[[ -z $(ls -A "$dir") ]] || { print -u2 -- "$dir is not empty"; exit 1; }
mkdir "$dir/pkg"
print -- 'module example.com/special

go 1.24' > "$dir/go.mod"
print -- 'package pkg

func A() int { return 1 }' > "$dir/pkg/a.go"
mkfifo "$dir/pipe.go" "$dir/pipe"
print -- "$dir"
