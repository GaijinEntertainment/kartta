#!/usr/bin/env python3 -I
"""usage: harness symbols structshape <tree> < `KIND=Struct localcount.sh` output

Sorts each listed body-local Rust struct by the shape its declaration writes, read from the source at its line:
unit (`struct S;`), tuple (`struct S(..)`), braced (`struct S {..}`), union, or other (a macro-written or unparsed one).
Prints the count of each shape, then `--list <shape>` lines when asked."""
import re
import sys
from collections import Counter


def shape(text, name):
    m = re.search(r"\b(struct|union)\s+" + re.escape(name) + r"\b", text)
    if not m:
        return "other"
    if m.group(1) == "union":
        return "union"
    at, depth = m.end(), 0
    while at < len(text):
        c = text[at]
        if c == "<":
            depth += 1
        elif c == ">":
            depth -= 1
        elif depth == 0 and not c.isspace():
            if c == ";":
                return "unit"
            if c == "(":
                return "tuple"
            if c == "{" or text.startswith("where", at):
                return "braced"
            return "other"
        at += 1
    return "other"


def main():
    if len(sys.argv) < 2 or sys.argv[1] in ("-h", "--help"):
        print(__doc__)
        sys.exit(0 if len(sys.argv) > 1 else 64)
    tree = sys.argv[1]
    listed = sys.argv[3] if len(sys.argv) > 3 and sys.argv[2] == "--list" else None
    counts = Counter()
    for line in sys.stdin:
        m = re.match(r"^(.+):(\d+) (\S+)$", line.strip())
        if not m:
            continue
        path, at, name = m.group(1), int(m.group(2)), m.group(3)
        with open(f"{tree}/{path}", encoding="utf-8", errors="replace") as f:
            lines = f.readlines()
        kind = shape("".join(lines[at - 1 : at + 20]), name)
        counts[kind] += 1
        if kind == listed:
            print(f"{path}:{at} {name}")
    for kind in ("unit", "tuple", "braced", "union", "other"):
        print(f"{kind} {counts[kind]}", file=sys.stderr)


main()
