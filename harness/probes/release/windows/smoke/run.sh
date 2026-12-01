#!/bin/bash
# Usage, inside the probe image: bash /p/smoke/run.sh <cc> <libdir> <label> [extra link args...]
# Links smoke.c against the kartta-ffi library in <libdir> and runs it under Wine over the wire fixture.
cc=$1 libdir=$2 label=$3
shift 3
rm -f "/out/smoke-$label.exe"
"$cc" -O1 -I/src/bindings/go -o "/out/smoke-$label.exe" /p/smoke/smoke.c "-L$libdir" -lkartta_ffi \
  -lntdll -luserenv -lws2_32 -ldbghelp "$@" 2>&1 | grep -oE 'undefined reference to.*|multiple definition.*|collect2.*|cannot find.*' \
  | sort | uniq -c | sort -rn | head -24
[ -f "/out/smoke-$label.exe" ] || { echo "$label: LINK FAILED"; exit 1; }
echo "$label: linked $(stat -c %s "/out/smoke-$label.exe") bytes"
cd /out || exit 1
WINEPATH="Z:${libdir//\//\\}" WINEDEBUG=-all timeout 300 wine "/out/smoke-$label.exe" 'Z:\src\crates\kartta-ffi\tests\fixture' 2>&1 \
  | grep -v -E 'XDG|rundll32' | cut -c1-200
echo "$label: exit ${PIPESTATUS[0]}"
