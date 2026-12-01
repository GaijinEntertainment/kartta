#!/bin/bash
# Usage, inside kartta-win-probe:1: bash /s/pe.sh <exe>...
# Prints each image's section table and the import directory's head, to tell why a loader refuses one.
for exe in "$@"; do
  echo "== $exe"
  x86_64-w64-mingw32-objdump -h "$exe" | awk 'NR > 4 && NF >= 7 { print $2, $3, $4 }' | head -30
  x86_64-w64-mingw32-objdump -p "$exe" | grep -E 'SizeOfImage|SizeOfHeaders|NumberOfRvaAndSizes|Import Directory|Import Address|Thread Storage|Load Configuration|Exception Directory|Subsystem|AddressOfEntryPoint|SectionAlignment|FileAlignment'
done
