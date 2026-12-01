#!/usr/bin/env -S python3 -I
"""Join a pooled.py --out sample with the census rows: per pair, the property, what declares it and the class read.

usage: join.py <pooled-out> <census.tsv>...
Prints one block per sampled pair: site, callee, then `verdict owner prop class`, then the source line.
"""
import re
import sys

rows = {}
for name in sys.argv[2:]:
    for line in open(name):
        state, verdict, path, at, owner, prop, callee, cls = line.rstrip("\n").split("\t")
        rows.setdefault((path, at), []).append((state, verdict, owner.rsplit("\\", 1)[-1], prop, callee, cls))

text = open(sys.argv[1]).read().splitlines()
for number, line in enumerate(text):
    found = re.match(r"\[[^\]]+\]\s+(\d+)\s+(.+?):(\d+)\s+\S+\s+->\s+(\S+)", line)
    if not found:
        continue
    tier, path, at, target = found.groups()
    source = text[number + 1].strip() if number + 1 < len(text) else ""
    print(f"{path.split('/')[-1]}:{at} -> {target.split(chr(92))[-1]} [{tier}]")
    method = target.rsplit("::", 1)[-1]
    for row in rows.get((path, at), []):
        if row[4].lower() == method.lower():
            print("   ", row[1], row[2], row[3], row[5])
    print("   ", source[:150])
