#!/bin/sh
# usage: probe-coff2.sh <dir with kartta_ffi.lib>
# Lists the defined externals of the Windows archive that are neither ours nor Rust-mangled, grouped by a name prefix.
llvm-nm --defined-only --extern-only --format=just-symbols "$1/kartta_ffi.lib" 2>/dev/null | sort -u | \
  awk '/^kartta_/ || /^ts_/ || /^tree_sitter_/ || /^_ZN/ || /^_R/ || /^\?/ {next} {print}' | \
  awk '{n=$0; sub(/[0-9].*$/,"",n); split(n,p,"_"); k=substr($0,1,6); c[k]++} END {for (k in c) print c[k], k}' | sort -rn | head -40
llvm-nm --defined-only --extern-only --format=just-symbols "$1/kartta_ffi.lib" 2>/dev/null | sort -u | grep -c '^__imp_'
llvm-nm --defined-only --extern-only --format=just-symbols "$1/kartta_ffi.lib" 2>/dev/null | sort -u | \
  awk '/^kartta_/ || /^ts_/ || /^tree_sitter_/ || /^_ZN/ || /^_R/ || /^\?/ || /^__imp_/ || /^\.|^__/ {next} {print}' | head -60
