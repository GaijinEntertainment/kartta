#!/usr/bin/env -S python3 -I
"""The symbols a change removed that the head no longer holds under the same qualified name in the file.

usage: harness symbols symdiff ... --list removed | harness symbols orphans <extract-bin-head> <root>

A removed symbol the head holds elsewhere in its file was folded or moved; the others are lost. Prints the counts and
each lost symbol with its source line.
"""
import re
import sys
from pathlib import Path

from symdiff import symbols

head_bin, root = sys.argv[1], Path(sys.argv[2]).resolve()
rows = []
for raw in sys.stdin:
    path, line, qualified, kind = re.match(r"(.*?):(\d+) (.*) (\S+)$", raw.rstrip("\n")).groups()
    rows.append((path, int(line), qualified, kind))
found = symbols(head_bin, root, sorted({row[0] for row in rows}))
lost = [row for row in rows if not any(q == row[2] for q, _, _ in found.get(row[0], ()))]
print(f"removed={len(rows)} held-elsewhere-in-file={len(rows) - len(lost)} lost={len(lost)}")
for path, line, qualified, kind in lost:
    lines = (root / path).read_text(errors="replace").splitlines()
    text = lines[line - 1].strip()[:120] if line <= len(lines) else f"(past the end of its {len(lines)} lines)"
    print(f"LOST {path}:{line} {qualified} {kind}: {text}")
