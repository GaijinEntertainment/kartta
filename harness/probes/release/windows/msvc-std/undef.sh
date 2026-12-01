#!/bin/bash
# Usage: inside the probe image, after run.sh: bash /p/undef.sh
# Names what the MSVC std archive leaves undefined under each mingw-w64 C runtime.
for cc in x86_64-w64-mingw32-gcc-posix x86_64-w64-mingw32ucrt-gcc; do
  echo "=== $cc"
  "$cc" -o /tmp/x.exe /p/main.c /out/x86_64-pc-windows-msvc.a -lkernel32 -lntdll -luserenv -lws2_32 -ldbghelp 2>&1 \
    | grep -o 'undefined reference to.*\|multiple definition.*\|relocation.*' | sort | uniq -c
done
