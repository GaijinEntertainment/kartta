#!/bin/zsh
# usage: harness time resolve <main-resolution-bin> <probe-resolution-bin> <rounds> <resolves> <tree> <family|languages>
# Runs main and the probe in turn, the first side flipping each round, each resolving the graph of one language family
# at the caller's RAYON_NUM_THREADS, which must be set. <family|languages> is a family of harness/lib/languages.py, as
# jsts, which stands for all its languages, or the family's languages comma-separated, as the resolution bin takes them.
# One line per run: side, the bin's own best and median resolve, the call sites resolved, instructions retired, peak
# footprint. A run that fails, or that resolves no call site, reads FAILED and the command exits 1.
if (( $# != 6 )); then
  print -u2 -- "usage: harness time resolve <main-bin> <probe-bin> <rounds> <resolves> <tree> <family|languages>"
  exit 2
fi
main_bin=$1 probe_bin=$2 rounds=$3 resolves=$4 tree=$5
if [[ -z $RAYON_NUM_THREADS ]]; then
  print -u2 -- "harness time resolve: set RAYON_NUM_THREADS to your core budget"
  exit 2
fi
languages=$(python3 -I -c '
import sys
sys.path.insert(0, sys.argv[1])
from languages import FAMILIES
given = sys.argv[2]
if given in FAMILIES:
    print(",".join(FAMILIES[given]))
elif any(set(given.split(",")) <= set(family) for family in FAMILIES.values()):
    print(given)
else:
    sys.exit(f"harness time resolve: {given} is no family and no list of languages of one family; the families are "
             + ", ".join(FAMILIES))
' "$HARNESS_ROOT/lib" "$6") || exit 2
failed=0
run() {
  local side=$1 bin=$2 out code
  out=$(/usr/bin/time -l "$bin" "$tree" "$languages" "$resolves" 2>&1)
  code=$?
  if (( code != 0 )); then
    print -r -- "$side FAILED exit $code $(print -r -- "$out" | perl -ne 'print if $after; $after = /panicked at/')"
    failed=1
    return
  fi
  if [[ ! $out =~ $'(^|\n)([0-9]+) call sites resolved: best ' ]]; then
    print -r -- "$side FAILED: prints no call site count; rebuild it with harness dump one --print-bin"
    failed=1
    return
  fi
  if (( match[2] == 0 )); then
    print -r -- "$side FAILED: resolved no call site of $languages"
    failed=1
    return
  fi
  print -r -- "$out" |
    perl -ne '$r=$_ if /call sites resolved/; $i=$1 if /(\d+)\s+instructions retired/; $f=$1 if /(\d+)\s+peak memory/;
      END { $r =~ /(\d+) call sites resolved: best (\S+)s median (\S+)s/;
        printf "'$side' best %s median %s sites %s instr %.1fG footprint %.1fMiB\n", $2, $3, $1, $i/1e9, $f/1048576 }'
}
uptime
print -r -- "resolving $languages in $tree, $resolves resolves per run, RAYON_NUM_THREADS=$RAYON_NUM_THREADS"
for round in {1..$rounds}; do
  if (( round % 2 )); then
    run main $main_bin
    run probe $probe_bin
  else
    run probe $probe_bin
    run main $main_bin
  fi
done
uptime
exit $failed
