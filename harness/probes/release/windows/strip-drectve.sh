#!/bin/bash
# Usage, inside kartta-win-probe:1: bash /s/strip-drectve.sh <hidden archive> <out dir>
# Takes the one object of an archive ffi-archive.sh made, drops its .drectve section and archives it again in <out dir>.
set -e
mkdir -p "$2"
work=$(mktemp -d)
cd "$work"
x86_64-w64-mingw32-ar x "$1"
x86_64-w64-mingw32-objcopy --remove-section .drectve --remove-section .llvmbc --remove-section .llvmcmd kartta_ffi.o
rm -f "$2/libkartta_ffi.a"
x86_64-w64-mingw32-ar crs "$2/libkartta_ffi.a" kartta_ffi.o
ls -l "$2/libkartta_ffi.a" | awk '{ print $5, "bytes" }'
