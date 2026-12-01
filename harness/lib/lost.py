#!/usr/bin/env -S python3 -I
"""usage: harness edges lost <base.tsv> <head.tsv> [min-tier]: removed pairs of at least min-tier whose site binds no member of the
callee's name in head, by any caller of that file: the calls a change leaves unbound, past a pair the dump keeps under
another line. Prints the count and each pair."""
import sys


def member(qualified):
    return qualified.rsplit("::", 1)[-1].rsplit("\\", 1)[-1]


def rows(path):
    with open(path, encoding="utf-8", errors="replace") as dump:
        for line in dump:
            fields = line.rstrip("\n").split("\t")
            if len(fields) >= 8:
                yield fields


def main():
    floor = int(sys.argv[3]) if len(sys.argv) > 3 else 0
    head = set()
    head_pairs = set()
    for row in rows(sys.argv[2]):
        head.add((row[0], row[7], member(row[4])))
        head_pairs.add((row[0], row[1], row[3], row[4]))
    lost = []
    for row in rows(sys.argv[1]):
        if (row[0], row[1], row[3], row[4]) in head_pairs or int(row[6]) < floor:
            continue
        if (row[0], row[7], member(row[4])) not in head:
            lost.append(row)
    print(f"lost={len(lost)}")
    for row in lost:
        print(row[6], f"{row[0]}:{row[7]}", "->", row[4])


if "--help" in sys.argv[1:] or len(sys.argv) < 3:
    print(__doc__)
    sys.exit(0 if "--help" in sys.argv[1:] else 2)
main()
