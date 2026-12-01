#!/bin/zsh
# usage: series.sh <onefile-bin> <flavor> <rounds> <jobs> <alarm-seconds> <file>...
# stdout: one line per file: <name> <onefile's line>, sorted by name. A file past the alarm prints ALARM.
setopt nonomatch noequals
bin=$1 flavor=$2 rounds=$3 jobs=$4 alarm=$5
shift 5
print -l -- "$@" | xargs -P "$jobs" -I{} /bin/zsh -c '
  file=$1
  line=$(perl -e "alarm $5; exec @ARGV" "$2" "$file" "$3" "$4" 2>&1) || line="ALARM-or-crash status=$?"
  print -- "${file:t} $line"
' _ {} "$bin" "$flavor" "$rounds" "$alarm" | sort -t- -k1,1 -k2,2 -V
