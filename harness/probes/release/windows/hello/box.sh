#!/bin/bash
# Usage, inside kartta-win-box64:1: bash /p/hello/box.sh <exe> [args...]
# Runs a windows/amd64 binary under x86-64 Wine under Box64.
export WINEDEBUG=-all BOX64_LOG=0 BOX64_NOBANNER=1 WINEPREFIX=/tmp/wp WINEDLLOVERRIDES='mscoree,mshtml='
wine=$(ls /usr/lib/wine/wine64 2>/dev/null || command -v wine64)
timeout 900 box64 "$wine" "$@" 2>&1 | grep -v -E 'XDG|rundll32|BOX64' | tail -60 | cut -c1-220
echo "exit ${PIPESTATUS[0]}"
