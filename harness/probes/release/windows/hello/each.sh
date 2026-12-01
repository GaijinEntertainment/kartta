#!/bin/bash
# Usage, inside kartta-win-box64:1 from the module's directory: bash /p/hello/each.sh <test exe>
# Runs each listed top-level test in a Wine process of its own, so a crash names its test.
exe=$1
bash /p/hello/box.sh /out/h-nocgo.exe | tail -1
for t in Test_withBindingID Test_pinAgreeingScores Test_Call_ids Test_Kartta Test_golden Test_Build_cancel \
  Test_Grep_cancel Test_Refresh_cancel Test_Close_stops_a_build_in_flight Test_Close_stops_a_grep_yet_to_enter \
  Test_Close_stops_a_refresh_in_flight Test_Close_stops_a_raw_call_yet_to_enter; do
  echo "=== $t"
  bash /p/hello/box.sh "$exe" -test.run "^$t\$" -test.timeout 200s | grep -E -- '^(--- |    --- FAIL|ok|PASS|FAIL|panic|exit|fatal|Exception|.*_test.go:[0-9]+)' | tail -14 | cut -c1-200
done
