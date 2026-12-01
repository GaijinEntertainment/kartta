#!/bin/zsh
# usage: floorjob.sh <label> <go-version> [<checkout>]
# Runs the steps of CI's `go` job in golang:<go-version>-bookworm against <checkout> (read-only), GOTOOLCHAIN=local as
# setup-go exports it, and prints one line per step with its exit status. Needs $TARGET/debug/libkartta_ffi.a
# from kartta-linux-gates (TARGET defaults to ${TMPDIR:-/tmp}/kartta-linux-target). Two cores.
label=$1
ver=$2
src=${3:?name the checkout}
target=${TARGET:-${TMPDIR:-/tmp}/kartta-linux-target}
cache=${TMPDIR:-/tmp}/kartta-gocache-$ver
mkdir -p $cache
docker run --rm --cpus 2 -v $src:/src:ro -v $target:/target:ro -v $cache:/cache \
  -w /src/bindings/go -e GOTOOLCHAIN=local -e GOMAXPROCS=2 -e GOCACHE=/cache -e GOFLAGS=-p=2 \
  -e CGO_LDFLAGS=-L/target/debug golang:$ver-bookworm bash -c '
    set -o pipefail
    go version
    go vet ./... 2>&1 | tail -4; echo "'$label' '$ver' vet=$?"
    go test -race -count=1 ./... 2>&1 | tail -8; echo "'$label' '$ver' test=$?"
  '
