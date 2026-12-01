#!/bin/sh
# usage: probe-coff.sh <dir with kartta_ffi.lib>
# Runs in kartta-win-probe:1. Whether llvm-objcopy or GNU objcopy can localize or rename a COFF object of the archive.
cd "$(mktemp -d)" || exit 1
ar=x86_64-w64-mingw32-ar
objcopy=x86_64-w64-mingw32-objcopy
nm=x86_64-w64-mingw32-nm
member=$($ar t "$1/kartta_ffi.lib" | grep -m1 -- '-lib.o')
echo "member: $member"
$ar p "$1/kartta_ffi.lib" "$member" | wc -c
llvm-ar p "$1/kartta_ffi.lib" "$member" | wc -c
llvm-ar t "$1/kartta_ffi.lib" | wc -l
mkdir x
(cd x && llvm-ar x "$1/kartta_ffi.lib")
ls x | wc -l
f=$(find x -name '*-lib.o' | head -1)
echo "file: $f"
od -An -tx1 -N4 "$f"
llvm-objcopy --redefine-sym ts_parser_new=kpriv_ts_parser_new "$f" a.o
echo "llvm redefine: $?"
llvm-objcopy --keep-global-symbol kartta_call "$f" b.o
echo "llvm keep-global: $?"
llvm-objcopy --localize-symbol ts_parser_new "$f" c.o
echo "llvm localize: $?"
llvm-objcopy --prefix-symbols kpriv_ "$f" d.o
echo "llvm prefix: $?"
$objcopy --redefine-sym ts_parser_new=kpriv_ts_parser_new "$f" e.o
echo "gnu redefine: $?"
$nm e.o | grep parser_new
ls -l "$f" e.o
