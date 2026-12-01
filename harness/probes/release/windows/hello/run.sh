#!/bin/bash
# Usage, inside the probe image: bash /p/hello/run.sh
export GOCACHE=/out/gocache GOFLAGS=-buildvcs=false GOMAXPROCS=2 GOTOOLCHAIN=local GOOS=windows GOARCH=amd64
export CC=x86_64-w64-mingw32-gcc
mkdir -p /tmp/h1 /tmp/h2
rm -f /out/h-nocgo.exe /out/h-cgo.exe
cd /tmp/h1 && go mod init h1 2>/dev/null; cp /p/hello/nocgo.go.txt /tmp/h1/main.go
CGO_ENABLED=0 go build -o /out/h-nocgo.exe . && echo built-nocgo
cd /tmp/h2 && go mod init h2 2>/dev/null; cp /p/hello/hello.go /tmp/h2/main.go
CGO_ENABLED=1 go build -o /out/h-cgo.exe . && echo built-cgo
for x in h-nocgo h-cgo; do
  echo "== $x"
  [ -f "/out/$x.exe" ] || { echo "$x: not built"; continue; }
  WINEDEBUG=-all timeout 60 wine "/out/$x.exe" 2>&1 | grep -v XDG | tail -3
done
