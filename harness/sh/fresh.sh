#!/bin/zsh
# Runs the fresh-resolve CI job's commands at a commit in a scratch worktree, and prints what moved and each failure.
# Usage: harness gates fresh <scratch-worktree> <target-dir> <commit>
tree=$1 target=$2 commit=$3
cd "$tree" || exit 2
git checkout -q -- . && git checkout -q --detach "$commit" || exit 2
export CARGO_TARGET_DIR=$target CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=2 RAYON_NUM_THREADS=2
export CARGO_PROFILE_DEV_DEBUG=line-tables-only
cargo update 2>&1 | rg 'Updating [a-z]|Adding|Removing|Locking|^error' | rg -v 'crates.io index'
update=${pipestatus[1]}
print -- "update exit $update"
git diff --stat -- Cargo.lock | tail -1
rg -A1 'name = "notify"' Cargo.lock
cargo build --workspace --all-targets --all-features 2>&1 | tail -2
build=${pipestatus[1]}
print -- "build exit $build"
cargo test --workspace --all-features --no-fail-fast 2>&1 | rg '^test .*FAILED|^test result: F|^error'
test=${pipestatus[1]}
print -- "test exit $test"
print -- "== finished"
(( update == 0 && build == 0 && test == 0 ))
