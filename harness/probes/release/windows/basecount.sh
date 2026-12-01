#!/bin/bash
# Usage, inside kartta-win-probe:1 with the base at /src:ro: bash /p/basecount.sh
# Counts the distinct names the base's link line leaves undefined against the gnu archive, and vets the tip for Windows.
export GOCACHE=/out/gocache GOFLAGS=-buildvcs=false GOMAXPROCS=2 GOTOOLCHAIN=local
export CGO_ENABLED=1 GOOS=windows GOARCH=amd64 CC=x86_64-w64-mingw32ucrt-gcc
export CGO_LDFLAGS=-L/out/t-gnu-ucrt/x86_64-pc-windows-gnu/debug
cd /src/bindings/go || exit 1
go test -c -o /tmp/x.exe . 2>&1 | grep -oE 'undefined reference to.*' | sort -u | wc -l
cd /tip/bindings/go || exit 1
go vet ./... ; echo "vet $?"
