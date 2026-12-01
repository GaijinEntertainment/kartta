#!/bin/bash
# Usage, inside kartta-win-box64:1 from the module's directory: bash /p/hello/suite.sh
# Warms a Wine prefix, then tells apart how far a kartta binary gets under Box64.
bash /p/hello/box.sh /out/h-nocgo.exe | tail -2
echo "== smoke C"
bash /p/hello/box.sh /out/smoke-gnuU-ccU.exe 'Z:\src\crates\kartta-ffi\tests\fixture' | tail -9 | cut -c1-120
echo "== list"
bash /p/hello/box.sh /out/gnuU-ccU.test.exe -test.list '.*' | tail -30
