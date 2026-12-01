#!/usr/bin/env -S python3 -I
"""Tally the pairs an `edges` head dump adds over its base by what they reach: a constructor of another class, the
caller's own name, or a type or other symbol. Usage: harness edges addedshape <base.tsv> <head.tsv>"""
import collections
import sys


def rows(path):
    with open(path, encoding="utf-8", errors="replace") as handle:
        for line in handle:
            parts = line.rstrip("\n").split("\t")
            if len(parts) >= 6:
                yield parts


base = set()
for parts in rows(sys.argv[1]):
    base.add(tuple(parts[:6]))
tally = collections.Counter()
examples = collections.defaultdict(list)
for parts in rows(sys.argv[2]):
    if tuple(parts[:6]) in base:
        continue
    caller, callee = parts[1], parts[4]
    bare = callee.rsplit("::", 1)[-1]
    owner = callee.rsplit("::", 2)[-2] if "::" in callee else ""
    if bare == caller.rsplit("::", 1)[-1]:
        shape = "own-name"
    elif owner == bare:
        shape = "constructor"
    else:
        shape = "other"
    tally[shape] += 1
    if len(examples[shape]) < 12:
        examples[shape].append("%s:%s %s -> %s %s:%s" % (parts[0], parts[2], caller, callee, parts[3], parts[5]))
print(tally)
for shape in ("own-name", "other"):
    print(shape)
    for example in examples[shape]:
        print("  ", example)
