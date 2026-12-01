#!/usr/bin/env python3 -I
"""Draw a seeded sample of `through` probe rows and print each with its source lines.

usage: sample.py <n> <seed> <tree>=<rows.tsv>=<root>... [--graph NAME] [--skip REGEX] [--only REGEX]
Each row: the method, its owner's declaration line, the caller's call line, and the parent method it binds through.
--skip drops rows whose through qn matches, --only keeps those that match. Prints the pool sizes first.
"""

import random
import re
import sys


def line_of(root, path, line):
    try:
        with open(f"{root}/{path}", encoding="utf-8", errors="replace") as handle:
            for number, text in enumerate(handle, 1):
                if number == line:
                    return text.strip()[:220]
    except OSError:
        return "<unreadable>"
    return "<past end>"


def main():
    args = sys.argv[1:]
    skip = only = graph = None
    if "--graph" in args:
        at = args.index("--graph")
        graph = args[at + 1]
        del args[at : at + 2]
    if "--skip" in args:
        at = args.index("--skip")
        skip = re.compile(args[at + 1])
        del args[at : at + 2]
    if "--only" in args:
        at = args.index("--only")
        only = re.compile(args[at + 1])
        del args[at : at + 2]
    count, seed, *trees = args
    pool = []
    for spec in trees:
        name, rows, root = spec.split("=", 2)
        kept = 0
        with open(rows, encoding="utf-8") as handle:
            for row in handle:
                fields = row.rstrip("\n").split("\t")
                through = fields[10]
                if graph and fields[0] != graph:
                    continue
                if skip and skip.search(through):
                    continue
                if only and not only.search(through):
                    continue
                pool.append((name, root, fields))
                kept += 1
        print(f"pool {name}: {kept}")
    print(f"pool all: {len(pool)}")
    random.Random(int(seed)).shuffle(pool)
    for number, (name, root, fields) in enumerate(pool[: int(count)], 1):
        _, mfile, mqn, mline, cfile, cqn, cline, confidence, call_line, tfile, tqn, tline = fields
        print(f"--- {number} [{name}] {mqn} <- {cqn} through {tqn} (confidence {confidence})")
        print(f"  method  {mfile}:{mline}: {line_of(root, mfile, int(mline))}")
        print(f"  call    {cfile}:{call_line}: {line_of(root, cfile, int(call_line))}")
        print(f"  through {tfile}:{tline}: {line_of(root, tfile, int(tline))}")


main()
