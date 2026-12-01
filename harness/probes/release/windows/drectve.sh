#!/bin/bash
# Usage, inside kartta-win-probe:1: bash /s/drectve.sh <archive>
# Prints the directives of every member of a gnu archive: the linker flags its .drectve sections carry, tallied by flag.
work=$(mktemp -d)
cd "$work" || exit 1
x86_64-w64-mingw32-ar x "$1"
for o in *; do
  x86_64-w64-mingw32-objcopy -O binary --only-section=.drectve "$o" "$o.d" 2>/dev/null
done
cat ./*.d 2>/dev/null | tr ' ' '\n' | sed -E 's/:.*/:/' | sort | uniq -c | sort -rn | head -20
ls | grep -vc '\.d$'
