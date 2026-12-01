#!/bin/sh
# Inside the image: does -race detect on musl, and do the binding's tests pass under it. Args: target triple.
target=$1
export PATH="/usr/local/go/bin:$PATH"
cd /toy
echo "== toy, dynamic"
go test -race -count=1 . 2>&1 | grep -E 'DATA RACE|^(ok|FAIL|---)|race:|cannot|error|fatal' | head -8
echo "== toy, static"
go test -race -count=1 -ldflags=-extldflags=-static . 2>&1 | grep -E 'DATA RACE|^(ok|FAIL|---)|race:|cannot|error|fatal|multiple|undefined' | head -8
cd /src/bindings/go
export CGO_LDFLAGS="-L/target/$target/dist"
echo "== binding, dynamic"
go test -race -count=1 ./... 2>&1 | grep -E '^(ok|FAIL|SIGSEGV|PC=)|DATA RACE|fatal|ThreadSanitizer' | head -8
echo "== binding, static"
go test -race -count=1 -ldflags=-extldflags=-static ./... 2>&1 | grep -E '^(ok|FAIL|SIGSEGV|PC=)|DATA RACE|fatal|ThreadSanitizer|undefined|multiple' | head -8
