#!/usr/bin/env python3
"""Per sampled pair of a `pooled.py` stdout, the nearest line above the site that writes the callee's name.

usage: harness edges declsite <pooled-stdout> <tree>=<root>...

A removed pair of a bare call of a parameter reads right when that line declares the name as a parameter of a function
around the site. Prints `path:site name` then the line, or `MINIFIED` where the site's line is past 2,000 bytes.
"""
import re
import sys

HEAD = re.compile(r"^\[(\S+)\]\s+\d+ (.+?):(\d+) (.+?) -> (\S+) @ (.+?:\d+)(?!\S)")


def main():
    if len(sys.argv) < 3:
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        sys.exit(64)
    roots = dict(arg.split("=", 1) for arg in sys.argv[2:])
    for row in open(sys.argv[1], encoding="utf-8", errors="replace"):
        found = HEAD.match(row)
        if not found:
            continue
        tree, path, line, caller, callee, target = found.groups()
        lines = open(f"{roots[tree]}/{path}", encoding="utf-8", errors="replace").read().split("\n")
        line = int(line)
        print(f"{tree} {path}:{line} {caller} -> {callee} @ {target}")
        if len(lines[line - 1]) > 2000:
            print("    MINIFIED")
            continue
        word = re.compile(rf"(?<![\w$.]){re.escape(callee)}(?![\w$])")
        print(f"    site {line}: {lines[line - 1].strip()[:140]}")
        for back in range(line - 2, max(line - 400, -1), -1):
            if word.search(lines[back]):
                print(f"    decl {back + 1}: {lines[back].strip()[:140]}")
                break
        else:
            print("    decl NOT FOUND")


main()
