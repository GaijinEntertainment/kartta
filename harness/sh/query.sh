#!/bin/zsh
# usage: harness time query <rounds> <threads> <tree> <tag> <side>=<kartta-mcp>...
# Runs harness parity answers per side in turn, with the first side rotating per round, each session under /usr/bin/time -l.
# Writes <cache>/runs/query/<tag>-<side>-<round>.jsonl and .time, then prints harness time qtally's table.
set -u
setopt err_exit pipe_fail
here=${0:A:h}
runs=${HARNESS_CACHE:?run through harness/harness}/runs/query
rounds=$1
threads=$2
tree=$3
tag=$4
shift 4
sides=("$@")
mkdir -p "$runs"
rm -f "$runs/$tag"-*-<->.(jsonl|time)(N)
for ((r = 1; r <= rounds; r++)); do
  for ((i = 0; i < ${#sides}; i++)); do
    spec=${sides[$(( (i + r - 1) % ${#sides} + 1 ))]}
    side=${spec%%=*}
    echo "== round $r $side $(uptime)"
    UNIT133_BIN=${spec#*=} UNIT133_TIME=$runs/$tag-$side-$r.time \
      "$HARNESS" parity answers "$here/timed-server" "$tree" "$runs/$tag-$side-$r.jsonl" \
      --stride 5 --sample 400 --threads "$threads" 2>&1 | tail -1
  done
done
"$HARNESS" time qtally "$runs" "$tag"
echo "== done"
