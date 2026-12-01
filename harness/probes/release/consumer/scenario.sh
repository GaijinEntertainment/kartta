#!/bin/zsh
# usage: scenario.sh <consumer-dir>
# Builds a consumer at the old grammars, moves only its lock to the new ones, and prints each fingerprint: the source
# identity, then the grammar's version metadata, node types digest and counts. The caller's CARGO_TARGET_DIR applies.
# Puppet carries no version metadata and has no later release, so a copy of 1.3.0 versioned 1.3.1 patches it in.
set -e
cd "$1"
export CARGO_BUILD_JOBS=2
patch=(--config "patch.crates-io.tree-sitter-puppet.path=\"$1/../grammar/tree-sitter-puppet-1.3.0\"")
rm -f Cargo.lock
cargo generate-lockfile --offline -q
cargo update --offline -q -p tree-sitter-golang --precise 1.27.0
cargo update --offline -q -p tree-sitter-quirrel --precise 4.43.2
print -- "== old grammars"
rg -A1 'name = "tree-sitter-(golang|quirrel|puppet)"' Cargo.lock | rg version
cargo run --offline -q
cargo update --offline -q -p tree-sitter-golang --precise 1.27.1
cargo update --offline -q -p tree-sitter-quirrel --precise 4.43.3
cargo update --offline -q $patch -p tree-sitter-puppet
print -- "== new grammars, lock only"
rg -A1 'name = "tree-sitter-(golang|quirrel|puppet)"' Cargo.lock | rg version
cargo run --offline -q $patch
