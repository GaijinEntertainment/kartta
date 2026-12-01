#!/usr/bin/env -S python3 -I
"""Read the DIFFERS blocks of a series log: what moved between the fresh and the refreshed answer, and its shape.

usage: harness refresh differs <series.log> [--show N] [--context N]

check prints the first differing answers of a check as two halves, fresh then refreshed. This pairs the two
halves of each block and prints, for the first --show blocks (default 5), the round, batch, the block's key and a
unified diff of the halves (--context lines around each change, default 1). Then it tallies every block by its query
(callers, callees, ...) and by its shape: the field names on the lines that changed, so "every difference moved
count" reads as one row. Exit 0 when the log holds no DIFFERS block, 1 otherwise.
"""
import collections
import difflib
import re
import sys

from serieslog import blocks

FIELD = re.compile(r"^[-+]\s*([a-z_][a-z0-9_]*):")


def shape(diff):
    fields = sorted({found[1] for line in diff if line[:1] in "+-" and not line.startswith(("+++", "---"))
                     for found in [FIELD.match(line)] if found})
    return ",".join(fields) or "(no field line: a whole value or its shape moved)"


def main():
    args = sys.argv[1:]
    if not args or args[0] in ("-h", "--help"):
        sys.exit(__doc__)
    show = int(args[args.index("--show") + 1]) if "--show" in args else 5
    context = int(args[args.index("--context") + 1]) if "--context" in args else 1
    by_query, by_shape, shown, total = collections.Counter(), collections.Counter(), 0, 0
    for round_, batch, base, compared, differing, found in blocks(args[0]):
        for key, fresh, refreshed in found:
            total += 1
            diff = list(difflib.unified_diff(fresh, refreshed, "fresh", "refreshed", n=context, lineterm=""))
            by_query[key.split(" ", 1)[0]] += 1
            by_shape[shape(diff)] += 1
            if shown < show:
                shown += 1
                print(f"== round={round_} batch={batch} base={base} check differing={differing}: {key}")
                print("\n".join(diff[2:]) if diff else "   (the halves are equal as printed)")
    print(f"blocks={total}")
    for name, counter in (("query", by_query), ("shape", by_shape)):
        for value, count in counter.most_common():
            print(f"  {name} {value}: {count}")
    return 1 if total else 0


if __name__ == "__main__":
    sys.exit(main())
