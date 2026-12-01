#!/usr/bin/env -S python3 -I
"""The pairs of one `edges` dump that run between two parts of a tree: which edges does this revision hold from A to B.

usage: harness edges between <edges.tsv> [--caller-path RE] [--callee-path RE] [--top N=10] [--show N=0]

Prints the pairs, the distinct caller files, a count per confidence and the N most-bound callees. `--show N` prints the
first N rows as `caller:call-line -> callee-path:line callee confidence`. delta.py filters by the same paths, for two
dumps; this reads one.
"""

import argparse
import collections
import re


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("dump")
    parser.add_argument("--caller-path", default="")
    parser.add_argument("--callee-path", default="")
    parser.add_argument("--top", type=int, default=10)
    parser.add_argument("--show", type=int, default=0)
    args = parser.parse_args()
    caller = re.compile(args.caller_path)
    callee = re.compile(args.callee_path)

    rows = []
    with open(args.dump, encoding="utf-8", errors="replace") as dump:
        for line in dump:
            fields = line.rstrip("\n").split("\t")
            if len(fields) == 8 and caller.search(fields[0]) and callee.search(fields[3]):
                rows.append(fields)

    print(f"pairs={len(rows)} caller-files={len({row[0] for row in rows})}")
    by_confidence = collections.Counter(int(row[6]) for row in rows)
    for confidence, count in sorted(by_confidence.items(), reverse=True):
        print(f"confidence {confidence}: {count}")
    for name, count in collections.Counter(row[4] for row in rows).most_common(args.top):
        print(f"{count:>7} {name}")
    for row in rows[: args.show]:
        print(f"{row[0]}:{row[7]} -> {row[3]}:{row[5]} {row[4]} {row[6]}")


if __name__ == "__main__":
    main()
