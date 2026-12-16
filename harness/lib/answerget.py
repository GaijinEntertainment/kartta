#!/usr/bin/env -S python3 -I
"""The answers of the calls whose `<match>` holds the symbol at one location, read from answers files a plan wrote,
so a symbol the plan asked about needs no index built again.

usage: harness answers get <answers.jsonl>... --loc <path>:<line> [--tool T]...

A match holds the symbol when its `loc=`, or a call path's `from_loc=` or `to_loc=`, names <path> and starts at
<line>, the first line every `loc=` writes; `<path>:<start>-<end>`, as copied from a `loc=`, reads as its start. The
path is compared as written on disk, with the escapes an answer writes in an attribute undone.
Prints, per file and per call in plan order, a line with the file, the tool and the arguments, then the call's whole
answer. `--tool`, repeatable, keeps the calls of those tools. When no match starts there, prints how many calls each
file holds and up to 5 locations of <path> its matches start at, nearest the line first, with the tools that ask
about each, and exits 1.
"""

import argparse
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from answersample import attributes, first_line, path_of  # noqa: E402 -- a sibling script, imported by path

ENDS = ("loc", "from_loc", "to_loc")
SHOWN = 5


def main():
    parser = argparse.ArgumentParser(usage=__doc__.split("\n\n")[1].removeprefix("usage: "), add_help=False)
    parser.add_argument("files", nargs="+")
    parser.add_argument("--loc", required=True)
    parser.add_argument("--tool", action="append", default=[])
    args = parser.parse_args()
    path, line = path_of(args.loc), first_line(args.loc)
    if not path or line is None:
        parser.error(f"--loc takes <path>:<line>, not {args.loc}")
    found, asked, near = False, {}, {}
    for name in args.files:
        asked[name] = 0
        with open(name, encoding="utf-8") as rows:
            for row in map(json.loads, rows):
                if "key" not in row or "text" not in row or (args.tool and row["tool"] not in args.tool):
                    continue
                asked[name] += 1
                heads = [attributes(head) for head in row["text"].split("\n") if head.startswith("<match ")]
                ends = {(path_of(attrs[end]), first_line(attrs[end]))
                        for attrs in heads for end in ENDS if end in attrs}
                if (path, line) in ends:
                    found = True
                    print(f"== {name} {row['key']}")
                    print(row["text"])
                    continue
                for file, at in ends:
                    if file == path:
                        near.setdefault(at, set()).add(row["tool"])
    if found:
        return 0
    print(f"no match starts at {path}:{line} in " + ", ".join(f"{name} ({n} calls)" for name, n in asked.items()))
    for at in sorted(near, key=lambda at: (abs(at - line), at))[:SHOWN]:
        print(f"  {path}:{at} {','.join(sorted(near[at]))}")
    if len(near) > SHOWN:
        print(f"  ({len(near) - SHOWN} more locations of {path})")
    elif not near:
        print(f"  no match of these calls starts in {path}")
    return 1


sys.exit(main())
