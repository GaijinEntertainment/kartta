#!/usr/bin/env python3
"""analyze.py <output-file> [top]: reads stackhwm rows, prints the plain calls, the deepest per shape, and the last row."""
import re
import sys

rows = []
tail = []
for line in open(sys.argv[1], errors="replace"):
    parts = line.rstrip("\n").split("\t")
    if len(parts) == 8 and parts[0] != "label":
        rows.append(parts)
    tail.append(line.rstrip("\n"))
top = int(sys.argv[2]) if len(sys.argv) > 2 else 12
print("rows", len(rows), "stack", rows[0][2] if rows else "?")
for row in rows:
    if " depth=" not in row[0] and not row[0].startswith(("refresh ", "outline ", "segment ")):
        print(f"{row[0]:24} {row[4]:>9} {row[5]:>6}% {row[6]} {row[7]}")
shape = {}
for row in rows:
    key = re.sub(r"depth=\d+", "", row[0]) + row[1] if " depth=" in row[0] else row[0] if row[0].startswith(("refresh ", "outline ", "segment ")) else None
    if key and row[6] == "ok" and (key not in shape or int(row[4]) > int(shape[key][4])):
        shape[key] = row
print("--- deepest accepted per shape")
for key, row in sorted(shape.items(), key=lambda kv: -int(kv[1][4]))[:top]:
    print(f"{row[0]:48} {row[1]:10} {row[4]:>9} {row[5]:>6}%")
refused = [row for row in rows if row[6] != "ok"]
print("--- deepest refused", max((int(r[4]) for r in refused), default=0), len(refused))
print("--- last", tail[-1][:200])
running = [l for l in tail if l.endswith("\trunning")]
if tail and any("SIGSEGV" in l for l in tail):
    print("--- DIED in", running[-1])
