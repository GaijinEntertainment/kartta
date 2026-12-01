#!/bin/sh
# usage: linkrun.sh <target> <worktree> <unpacked tarball>
# Runs the worktree's link-check.sh over a shipped archive with the worktree's WIRE.md, in a directory of its own.
set -eu
work=$(mktemp -d)
cp "$3"/*kartta_ffi.* "$3/kartta.h" "$work"
cp "$2/crates/kartta-ffi/WIRE.md" "$work"
"$2/scripts/link-check.sh" "$1" "$work"
echo "link-check $1: exit $?"
