#!/bin/bash
# Usage, inside kartta-win-probe:1: bash /s/members.sh <archive>
# Splits the members of a gnu archive into import members (those with an .idata section) and the rest, by count, and
# prints a sample of each kind's names and the DLL names the import members carry.
objdump=x86_64-w64-mingw32-objdump
x86_64-w64-mingw32-ar t "$1" | wc -l
"$objdump" -h "$1" 2>/dev/null | awk '
  /file format/ { member = $1; sub(/:$/, "", member); seen[member] = 1; next }
  $2 ~ /^\.idata/ { idata[member] = 1 }
  END {
    for (m in seen) if (m in idata) i++; else o++
    printf "distinct member names with .idata %d, without %d\n", i, o
    n = 0; for (m in idata) if (n++ < 6) print "  import:", m
    n = 0; for (m in seen) if (!(m in idata) && n++ < 6) print "  other:", m
  }'
"$objdump" -s -j '.idata$7' "$1" 2>/dev/null | strings -n 5 | grep -oiE '[a-z0-9_.-]+\.dll' | sort | uniq -c | sort -rn | head -20
