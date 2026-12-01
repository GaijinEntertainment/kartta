#!/usr/bin/env -S python3 -I
"""Tally the pairs a head `edges` dump adds whose caller and callee lie under different leading directories, to find
a bind across vendored copies. Usage: harness edges acrosstrees <base.tsv> <head.tsv> [depth=4] [tier-below]"""
import collections
import sys


def rows(path):
    with open(path, encoding="utf-8", errors="replace") as handle:
        for line in handle:
            parts = line.rstrip("\n").split("\t")
            if len(parts) >= 6:
                yield parts


depth = int(sys.argv[3]) if len(sys.argv) > 3 else 4
below = int(sys.argv[4]) if len(sys.argv) > 4 else 0
base = {tuple(parts[:6]) for parts in rows(sys.argv[1])}
tally = collections.Counter()
examples = {}
total = 0
for parts in rows(sys.argv[2]):
    if tuple(parts[:6]) in base:
        continue
    if below and int(parts[6]) >= below:
        continue
    total += 1
    head = lambda path: "/".join(path.split("/")[:depth])
    key = (head(parts[0]), head(parts[3]))
    if key[0] != key[1]:
        tally[key] += 1
        examples.setdefault(key, "%s:%s %s -> %s %s:%s" % (parts[0], parts[2], parts[1], parts[4], parts[3], parts[5]))
print("added", total, "across", sum(tally.values()))
for key, count in tally.most_common(40):
    print(count, key[0], "->", key[1])
    print("    ", examples[key])
