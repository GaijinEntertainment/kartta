#!/bin/bash
# Usage, inside kartta-win-box64:1 from the module's directory: bash /p/hello/whole.sh <test exe>
# Runs the whole suite verbosely in one Wine process and tallies the results.
export WINEDEBUG=-all BOX64_LOG=0 BOX64_NOBANNER=1 WINEPREFIX=/tmp/wp WINEDLLOVERRIDES='mscoree,mshtml='
bash /p/hello/box.sh /out/h-nocgo.exe | tail -1
timeout 900 box64 /usr/lib/wine/wine64 "$1" -test.v -test.timeout 800s > /tmp/v.log 2>&1
echo "exit $?"
for s in '=== RUN' '--- PASS' '--- FAIL' '--- SKIP'; do echo "$s: $(grep -c -- "$s" /tmp/v.log)"; done
grep -E -- '--- (FAIL|SKIP)|^(PASS|FAIL|panic)|fatal error|Exception' /tmp/v.log | head -20 | cut -c1-180
tail -3 /tmp/v.log | cut -c1-180
