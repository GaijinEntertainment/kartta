#!/bin/zsh
# usage: gnu-arm64.sh <checkout> <node-linux-arm64-dir>
# Repeats release.yml's aarch64-unknown-linux-gnu row on 2 cores: the archive and the addon in manylinux_2_28, the
# floor's proof with the addon, and the load on debian:10.13-slim. The volume kartta138-rust-arm64 holds the runner's
# ~/.rustup and ~/.cargo; the target directory is the checkout's target/, which the floor and load steps read.
set -euo pipefail
wt=$1
node=$2
image=quay.io/pypa/manylinux_2_28_aarch64@sha256:54b271d9562a3686298880df05367909e949ed317e7b1b79b59c696d75f78676
host=debian:10.13-slim@sha256:bb3dc79fddbca7e8903248ab916bb775c96ec61014b3d02b4f06043b604726dc
limits=(--cpus 2 -e CARGO_BUILD_JOBS=2 -e CARGO_TARGET_DIR=/src/target -v "$wt:/src" -w /src)
toolchain=(-v kartta138-rust-arm64:/r -e RUSTUP_HOME=/r/rustup -e CARGO_HOME=/r/cargo)

print "=== rustup $(date +%T)"
docker run --rm "${limits[@]}" "${toolchain[@]}" rust:1.99.1-bookworm sh -c \
  'test -x /r/cargo/bin/rustup || curl -sSf https://sh.rustup.rs | sh -s -- -y --no-modify-path --default-toolchain none; /r/cargo/bin/rustup toolchain install 2>&1 | tail -1'
print "=== archive $(date +%T)"
rm -f "$wt"/target/artifacts/kartta-*.tar.gz(N)
docker run --rm "${limits[@]}" "${toolchain[@]}" "$image" \
  sh -c 'PATH=/r/cargo/bin:$PATH exec scripts/dist.sh aarch64-unknown-linux-gnu' 2>&1 | tail -2
print "=== addon $(date +%T)"
docker run --rm "${limits[@]}" "${toolchain[@]}" -v "$node:/node:ro" "$image" \
  sh -c 'PATH=/node/bin:/r/cargo/bin:$PATH exec node bindings/node/scripts/build.ts --profile dist' 2>&1 | tail -2
print "=== floor $(date +%T)"
docker run --rm --cpus 2 -v "$wt:/src" -w /src "$image" sh -c 'scripts/glibc-floor.sh aarch64-unknown-linux-gnu 2.28 \
  target/artifacts/kartta-ffi-*.tar.gz target/floor bindings/node/kartta.linux-arm64-gnu.node'
print "floor=$?"
docker run --rm --cpus 2 -v "$wt/target/floor:/floor" -v "$node:/node:ro" "$host" \
  sh -c '/floor/kartta-abi && exec /node/bin/node -e "require(process.argv[1])" "$1"' sh /floor/kartta.linux-arm64-gnu.node
print "host=$?"
ls -la "$wt/bindings/node/kartta.linux-arm64-gnu.node" "$wt"/target/artifacts/*.tar.gz
print "=== done $(date +%T)"
