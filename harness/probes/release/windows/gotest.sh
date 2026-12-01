#!/bin/bash
# Usage, inside kartta-win-probe:1 with the worktree at /src:ro and a writable /out:
#   bash /p/gotest.sh <cc> <libdir> <label> [race] [run] [wine test flags...]
# Cross-links the Go binding's test binary for windows/amd64 with <cc>, and with `run` runs it under Wine from the
# module's directory, so the golden replay finds its files.
cc=$1 libdir=$2 label=$3 race=$4 run=$5
shift 5
export GOCACHE=/out/gocache GOFLAGS=-buildvcs=false GOMAXPROCS=2 GOTOOLCHAIN=local
export CGO_ENABLED=1 GOOS=windows GOARCH=amd64 CC=$cc CGO_LDFLAGS=-L$libdir
cd /src/bindings/go || exit 1
raceflag=
[ "$race" = race ] && raceflag=-race
rm -f "/out/$label.test.exe"
go test $raceflag -c -o "/out/$label.test.exe" . 2>&1 | grep -oE 'undefined reference to.*|multiple definition.*|collect2.*|^FAIL.*|cannot find.*|^.*: warning.*' \
  | cut -c1-140 | sort | uniq -c | sort -rn | head -40
echo "go test -c status ${PIPESTATUS[0]}"
ls -la "/out/$label.test.exe" 2>&1 | cut -c20-
if [ "$run" = run ] && [ -f "/out/$label.test.exe" ]; then
  WINEDEBUG=-all timeout 900 wine "/out/$label.test.exe" -test.timeout 800s "$@" 2>&1 | tail -60 | cut -c1-200
  echo "run exit ${PIPESTATUS[0]}"
fi
