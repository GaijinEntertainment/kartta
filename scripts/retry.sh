#!/bin/sh
set -u

usage() {
  cat <<'USAGE'
usage: scripts/retry.sh <command> [<argument>...]   run a command until it succeeds, three tries at most

For a CI step whose command only fetches, such as an image pull, which an outage at the far end fails and a later try
passes. Waits 10 s before the second try and 30 s before the third, and exits with the last try's status.
USAGE
}

if [ "$#" -eq 0 ]; then
  usage >&2
  exit 64
fi

for wait in 10 30; do
  "$@" && exit 0
  printf '%s exited %s; trying again in %s s\n' "$1" "$?" "$wait" >&2
  sleep "$wait"
done
exec "$@"
