#!/bin/zsh
# Dumps one bin of one language on two revisions, per tree, and prints edges delta's first lines for each tree.
# usage: harness dump recount <edges|sites|implementors|includes> <language> <base> <head> <threads> <tree>...
setopt err_exit no_unset pipe_fail
if [[ ${1:-} == (-h|--help) || $# -lt 6 ]]; then
  print -r -- "usage: harness dump recount <edges|sites|implementors|includes> <language> <base> <head> <threads>" \
    "<tree>..."
  exit 0
fi
harness=${HARNESS:?run through harness/harness}
bin=$1 language=$2 base=$3 head=$4 threads=$5
pair_bins=(edges sites implementors includes)
if (( ! ${pair_bins[(Ie)$bin]} )); then
  print -u2 -r -- "dump recount: $bin dumps no call-pair rows, the only rows edges delta reads;" \
    "it takes ${(j:, :)pair_bins}"
  exit 64
fi
shift 5
for tree in "$@"; do
  sides=$($harness dump many --bin $bin --language $language --threads $threads base=$base head=$head -- $tree 2>&1 |
    rg '^(base|head)\t' | awk -F'\t' 'NF==3')
  print -r -- "== ${tree:t}"
  $harness edges delta "$(print -r -- $sides | awk -F'\t' '$1=="base"{print $3}')" \
    "$(print -r -- $sides | awk -F'\t' '$1=="head"{print $3}')" | sed -n 1,6p
done
