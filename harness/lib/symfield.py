#!/usr/bin/env python3 -I
"""The symbols whose one field differs between two `extract` bins, in the files an `extracts.py --list` run names.

usage: harness symbols extracts <base.tsv> <head.tsv> --field symbols --list |
       symfield.py <extract-bin-base> <extract-bin-head> <root> [--field exported]

The bins come from `dumpcache.py <rev> --bin extract --print-bin`. The field is one that every symbol's `Debug` text
carries, `exported` or `kind` for example. Prints one line per symbol whose field moved: file:line, qualified name,
base -> head, and the source line; then `moved=N added-or-removed=M`, the symbols only one side holds. It parses the
`Debug` text, so it breaks when `Symbol` changes shape.
"""

import argparse
import re
import subprocess
import sys

CHANGED = re.compile(r"^\S+\s+(?P<path>.+?)\s+fields:")


def symbols(binary, path, pattern):
    out = subprocess.run([binary, path], capture_output=True, text=True, check=True).stdout
    return {(m["q"], int(m["l"])): m["v"] for m in pattern.finditer(out)}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("base_bin")
    parser.add_argument("head_bin")
    parser.add_argument("root")
    parser.add_argument("--field", default="exported")
    args = parser.parse_args()
    pattern = re.compile(
        r"qualified_name: \"(?P<q>[^\"]*)\",.*?\n\s+line: (?P<l>\d+),.*?\n\s+"
        + re.escape(args.field)
        + r": (?P<v>[^\n]*?),?\n",
        re.S,
    )
    root = args.root.rstrip("/")
    moved = other = 0
    for raw in sys.stdin:
        found = CHANGED.match(raw)
        if not found:
            continue
        rel = found["path"]
        base = symbols(args.base_bin, f"{root}/{rel}", pattern)
        head = symbols(args.head_bin, f"{root}/{rel}", pattern)
        other += len(base.keys() ^ head.keys())
        with open(f"{root}/{rel}", encoding="utf-8", errors="replace") as source:
            lines = source.read().splitlines()
        for key in sorted(base.keys() & head.keys(), key=lambda k: k[1]):
            if base[key] != head[key]:
                moved += 1
                qualified, line = key
                text = lines[line - 1].strip() if line <= len(lines) else ""
                print(f"{rel}:{line}\t{qualified}\t{base[key]}->{head[key]}\t{text}")
    print(f"moved={moved} added-or-removed={other}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
