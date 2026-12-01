#!/bin/zsh
# in.sh <arch> <checkout> <extra docker args...> -- <command...>: one run in the image the go-musl job pins, on 2 cores.
arch=$1; checkout=$2; shift 2
extra=()
while [ "$1" != "--" ]; do extra+=("$1"); shift; done
shift
exec docker run --rm --cpus 2 --platform linux/$arch -e CARGO_BUILD_JOBS=2 -e CARGO_TARGET_DIR=/target \
  -v $checkout:/src:ro -v ${SCRATCH:?set SCRATCH to the scratch directory}:/scratch:ro \
  -v kartta-stack-target-$arch${SIDE:+-$SIDE}:/target -v kartta-stack-cargo:/usr/local/cargo/registry \
  -v kartta-stack-go-$arch:/usr/local/go:ro -w /src "${extra[@]}" \
  rust@sha256:7e9e2d068a107a2adafd19930011178d14a78326053cd4c3a9f7ad3fd049557d "$@"
