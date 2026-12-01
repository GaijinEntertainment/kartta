#!/usr/bin/env python3 -I
"""Count C++ outside-graph listings whose written parent starts with a namespace alias the tree defines.

usage: alias_census.py <census.tsv> <aliases.txt>

aliases.txt holds `rg -o --no-filename` matches of `namespace X = Y;`. Prints, per alias head, the listings whose
written parent starts with `X::`, and the total. An alias name that is also a real namespace counts too, so the total
is an upper bound.
"""

import re
import sys
from collections import Counter

ALIAS = re.compile(r"namespace\s+(\w+)\s*=\s*([\w:]+)\s*;")


def main() -> None:
    census, aliases_file = sys.argv[1:3]
    aliases = {}
    for line in open(aliases_file, errors="replace"):
        match = ALIAS.search(line)
        if match:
            aliases.setdefault(match.group(1), set()).add(match.group(2))
    heads = Counter()
    asks = Counter()
    total = 0
    for row in open(census, errors="replace"):
        fields = row.rstrip("\n").split("\t")
        if len(fields) < 8 or fields[2] != "cpp":
            continue
        total += 1
        written = fields[6].lstrip(":")
        head = written.split("::", 1)[0]
        if "::" in written and head in aliases:
            heads[head] += 1
            asks[fields[0]] += 1
    print(f"cpp listings: {total}")
    print(f"written through an alias head: {sum(heads.values())}")
    for head, count in heads.most_common():
        print(f"  {head} ({' | '.join(sorted(aliases[head]))}): {count}")
    for ask, count in asks.most_common(20):
        print(f"    ask {ask}: {count}")


if __name__ == "__main__":
    main()
