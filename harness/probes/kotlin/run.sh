#!/bin/zsh
# Usage: run.sh kotlinc|kotlin <arguments>...
# Runs the Kotlin compiler (kotlinc) or its program runner (kotlin) that `harness setup compilers jdk kotlinc` unpacked
# into the cache, on the JDK pinned beside it, and so only on a host compilers/archives.tsv pins both for
# (darwin-arm64). Each must be at this host's pin in archives.tsv. The compiler is the release compilers/kotlin is
# cloned at:
#   run.sh kotlinc Probe.kt -d <dir>    compile, printing the compiler's diagnostics
#   run.sh kotlin -cp <dir> ProbeKt     run what it compiled
set -euo pipefail

tool=${1:?kotlinc or kotlin}
shift
[[ $tool == kotlinc || $tool == kotlin ]] || { print -u2 "run.sh: $tool is neither kotlinc nor kotlin"; exit 2; }
cache=$(${0:A:h}/../../harness config get paths.cache)
pins=${0:A:h}/../../compilers/archives.tsv
host=${(L)$(uname -s)}-$(uname -m)
for name in jdk kotlinc; do
  home=$cache/compilers/$name
  [[ -r $home/.sha256 ]] \
    && awk -F'\t' -v n=$name -v h=$host -v s=$(<$home/.sha256) \
      '$1 == n && $2 == h && $4 == s { f = 1 } END { exit !f }' $pins \
    || {
      print -u2 "run.sh: $home is missing or not at this host's pin in archives.tsv;" \
        "move it away and run harness setup compilers jdk kotlinc"
      exit 2
    }
done
JAVA_HOME=$cache/compilers/jdk exec $cache/compilers/kotlinc/bin/$tool "$@"
