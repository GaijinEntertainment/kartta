#!/usr/bin/env python3
"""Per sampled pair of a `pooled.py` stdout, the target's line and the lines of the target's file that pass its name.

usage: harness edges passed <pooled-stdout> <tree>=<root>...

A pair holds through a value where a caller of the site's function passes the target under that name: the lines
`name={name}`, `, name)`, `(name,`, `name: name`, or `{ name }` in an argument. Prints up to 4 such lines per pair, and
the target's own line, for a reading by hand. Skips sites in lines past 2,000 bytes.
"""
import re
import sys

HEAD = re.compile(r"^\[(\S+)\]\s+\d+ (.+?):(\d+) (.+?) -> (\S+) @ (.+?):(\d+)(?!\S)")


def main():
    if len(sys.argv) < 3:
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        sys.exit(64)
    roots = dict(arg.split("=", 1) for arg in sys.argv[2:])
    seen = 0
    for row in open(sys.argv[1], encoding="utf-8", errors="replace"):
        found = HEAD.match(row)
        if not found:
            continue
        tree, path, line, caller, callee, target, at = found.groups()
        lines = open(f"{roots[tree]}/{target}", encoding="utf-8", errors="replace").read().split("\n")
        seen += 1
        if len(lines[int(at) - 1]) > 2000:
            continue
        print(f"{seen:2} {path.rsplit('/', 1)[-1]}:{line} {caller} -> {callee} @ {target.rsplit('/', 1)[-1]}:{at}")
        print(f"     def  {lines[int(at) - 1].strip()[:120]}")
        word = re.compile(rf"(?<![\w$.]){re.escape(callee)}(?![\w$(])")
        shown = 0
        for number, text in enumerate(lines, 1):
            if number != int(at) and word.search(text) and shown < 4:
                print(f"     {number:5} {text.strip()[:110]}")
                shown += 1


main()
