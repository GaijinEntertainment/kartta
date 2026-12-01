#!/bin/sh
# Inside the pinned Alpine image: build.sh <target> <dist|release|dev>. Builds the archive and links stackhwm against it,
# static as a musl consumer links, into /target/hwm-<profile>[-dynamic]. /src is the checkout, /scratch this directory.
set -euo pipefail
target=$1
profile=$2
cd /src
export RUSTUP_TOOLCHAIN="$(rustup toolchain list | head -1 | cut -d' ' -f1)"
cargo rustc --locked --profile "$profile" -p kartta-ffi --target "$target" --crate-type staticlib 2>&1 | tail -2
dir=$profile
[ "$profile" = dev ] && dir=debug
ls -l "/target/$target/$dir/libkartta_ffi.a"
export PATH="/usr/local/go/bin:$PATH" GOCACHE=/tmp/gocache GOFLAGS='-p=2 -buildvcs=false' CGO_ENABLED=1
export CGO_LDFLAGS="-L/target/$target/$dir" CGO_CFLAGS="-D_GNU_SOURCE -g -O2 -I/src/bindings/go"
cd /scratch/stackhwm
# constraint: the go command does not hash an archive under -L, so a kept cache links the archive of an earlier build
go build -ldflags=-extldflags=-static -o "/target/hwm-$profile" .
go build -o "/target/hwm-$profile-dynamic" .
# PT_GNU_STACK raises musl's default thread stack, to 8 MiB at most, so a call that passes 131,072 bytes still reports.
go build -ldflags='-extldflags "-static -Wl,-z,stack-size=8388608"' -o "/target/hwm-$profile-big" .
ls -l "/target/hwm-$profile" "/target/hwm-$profile-dynamic" "/target/hwm-$profile-big"
