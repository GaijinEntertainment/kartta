#!/usr/bin/env -S python3 -I
"""The pairs of one `edges` dump that run between two parts of a tree: which edges does this revision hold from A to B.

usage: harness edges between <edges.tsv> [--caller-path RE] [--callee-path RE] [--tier T[,T...]|T+]
                             [--source RE --root TREE] [--top N=10] [--show N=0]

Prints the pairs, the distinct caller files, a count per confidence and the N most-bound callees. `--show N` prints the
first N rows as `caller:call-line -> callee-path:line callee confidence`. `--tier` keeps the pairs at a set of
confidences, `95,90`, or a floor, `85+`; `--source` keeps those whose call line in the tree at `--root` matches, each
caller file read once, and counts as `unread=N` the pairs whose call line it cannot read. delta.py filters by the same
paths, for two dumps; this reads one.
"""

import argparse
import collections
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from pooled import tiers, whose_line_matches  # noqa: E402 -- a sibling script, imported by path


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("dump")
    parser.add_argument("--caller-path", default="")
    parser.add_argument("--callee-path", default="")
    parser.add_argument("--tier", type=tiers, metavar="T[,T...]|T+", help="keep only the pairs at these confidences")
    parser.add_argument("--source", metavar="REGEX", help="keep only the pairs whose call line matches; needs --root")
    parser.add_argument("--root", metavar="TREE", help="the dumped tree, to read each call line from")
    parser.add_argument("--top", type=int, default=10)
    parser.add_argument("--show", type=int, default=0)
    args = parser.parse_args()
    if args.source is not None and not args.root:
        parser.error("--source reads each call line, so it needs --root")
    caller = re.compile(args.caller_path)
    callee = re.compile(args.callee_path)

    rows = []
    with open(args.dump, encoding="utf-8", errors="replace") as dump:
        for line in dump:
            fields = line.rstrip("\n").split("\t")
            if len(fields) == 9 and fields[8] in ("read", "write", "update"):
                sys.exit(f"{args.dump}: a `sites` dump without the kind column, written before it; dump it again")
            if len(fields) in (8, 9) and caller.search(fields[0]) and callee.search(fields[3]):
                if args.tier is None or args.tier(int(fields[6])):
                    rows.append(fields)
    unread = 0
    if args.source is not None:
        rows, unread = whose_line_matches(rows, args.root, lambda row: (row[0], int(row[7])), re.compile(args.source))

    print(f"pairs={len(rows)} caller-files={len({row[0] for row in rows})}" + (f" unread={unread}" if unread else ""))
    by_confidence = collections.Counter(int(row[6]) for row in rows)
    for confidence, count in sorted(by_confidence.items(), reverse=True):
        print(f"confidence {confidence}: {count}")
    for name, count in collections.Counter(row[4] for row in rows).most_common(args.top):
        print(f"{count:>7} {name}")
    for row in rows[: args.show]:
        print(f"{row[0]}:{row[7]} -> {row[3]}:{row[5]} {row[4]} {row[6]}")


if __name__ == "__main__":
    main()
