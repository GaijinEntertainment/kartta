#!/bin/zsh
# Compares the raw initialize and tools/list replies of two kartta-mcp binaries byte for byte. No root is given, so
# neither server builds an index. Exit 0 when both replies match, 1 when one differs.
# usage: harness parity raw <binary-a> <binary-b> [protocol]
# It also prints each side's tools/list result bytes as the_tool_list_stays_within_its_budget counts them (compact
# JSON) against that test's LIST_BYTES, read from crates/kartta-mcp/tests/stdio.rs in $KARTTA_REPO (default the configured
# checkout; point it at a unit's worktree for the tip's budget), and the headroom left.
setopt err_exit no_unset pipe_fail
if [[ ${1:-} == (-h|--help) || $# -lt 2 ]]; then
  print -r -- "usage: harness parity raw <binary-a> <binary-b> [protocol]  (protocol default 2025-06-18)"
  print -r -- "  then the tools/list result bytes against LIST_BYTES (\$KARTTA_REPO's kartta-mcp tests), headroom"
  exit 0
fi
proto=${3:-2025-06-18}
init='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"'$proto'","capabilities":{},"clientInfo":{"name":"rawtools","version":"0"}}}'
inited='{"jsonrpc":"2.0","method":"notifications/initialized"}'
list='{"jsonrpc":"2.0","id":2,"method":"tools/list"}'
dir=$(mktemp -d)
trap 'rm -rf $dir' EXIT
ask() {
  { print -r -- $init; print -r -- $inited; print -r -- $list; sleep 2 } |
    env -i PATH=/usr/bin:/bin HOME=$dir KARTTA_TOOLS=explicit KARTTA_UPDATE_CHECK=off $1 >$2
}
ask $1 $dir/a
ask $2 $dir/b
differs=0
for id name in 1 initialize 2 tools/list; do
  rg -F "\"id\":$id," $dir/a >$dir/a.$id || true
  rg -F "\"id\":$id," $dir/b >$dir/b.$id || true
  a=$(wc -c <$dir/a.$id | tr -d ' ')
  b=$(wc -c <$dir/b.$id | tr -d ' ')
  if cmp -s $dir/a.$id $dir/b.$id; then
    print -r -- "$name: identical, $a bytes"
  else
    differs=1
    print -r -- "$name: differs, a $a bytes, b $b bytes"
    diff <(jq -S . $dir/a.$id) <(jq -S . $dir/b.$id) | head -60 || true
  fi
done
test_file=${KARTTA_REPO:-${HARNESS_KARTTA:?run through harness/harness}}/crates/kartta-mcp/tests/stdio.rs
budget=$(rg -o -r '$1' 'const LIST_BYTES: usize = ([^;]+);' $test_file 2>/dev/null || true)
result_a=$(( $(jq -c .result $dir/a.2 | wc -c) - 1 ))
result_b=$(( $(jq -c .result $dir/b.2 | wc -c) - 1 ))
if [[ -n $budget ]]; then
  budget=$(( ${budget//_/} ))
  print -r -- "tools/list result: a $result_a bytes, b $result_b bytes; budget $budget (LIST_BYTES, $test_file)," \
    "headroom a $(( budget - result_a )), b $(( budget - result_b ))"
else
  print -r -- "tools/list result: a $result_a bytes, b $result_b bytes; budget unknown: no LIST_BYTES in $test_file"
fi
exit $differs
