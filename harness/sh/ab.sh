#!/bin/zsh
# usage: harness time resolve <main-resolution-bin> <probe-resolution-bin> <rounds> <resolves> <tree>
# Runs main and the probe in turn, the first side flipping each round, each at RAYON_NUM_THREADS=4. One line per run:
# side, the bin's own best and median resolve, instructions retired, peak footprint.
main_bin=$1 probe_bin=$2 rounds=$3 resolves=$4 tree=$5
export RAYON_NUM_THREADS=4
failed=0
run() {
  local side=$1 out code
  shift
  out=$(/usr/bin/time -l "$@" "$tree" python "$resolves" 2>&1)
  code=$?
  if (( code != 0 )) || [[ $out != *"sites resolved"* ]]; then
    print -- "$side FAILED exit $code"
    failed=1
    return
  fi
  print -r -- "$out" |
    perl -ne '$r=$_ if /sites resolved/; $i=$1 if /(\d+)\s+instructions retired/; $f=$1 if /(\d+)\s+peak memory/;
      END { $r =~ /best (\S+)s median (\S+)s/; printf "'$side' best %s median %s instr %.1fG footprint %.1fMiB\n", $1, $2, $i/1e9, $f/1048576 }'
}
uptime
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
