#!/usr/bin/env -S python3 -I
"""The self pairs of an `edges` dump, those whose callee is the caller itself (file, name and line alike): a count per
confidence, and with the tree's root, the count of those whose call line writes `.name(` or `->name(` on an operand
other than `this`, and a seeded sample with each call line.

usage: harness edges selfpairs <edges.tsv> [<tree-root>] [--sample N] [--tier T] [--seed S]

--sample N (needs the root) prints N self pairs drawn with --seed (default 1405), at confidence --tier when given,
each as `<file>:<line> <caller>@<caller-line>` with its source line under it.
"""
import argparse
import collections
import random
import re


def source_lines(root, path, cache):
    if path not in cache:
        try:
            with open(f"{root}/{path}", encoding="utf-8", errors="replace") as source:
                cache[path] = source.read().split("\n")
        except OSError:
            cache[path] = []
    return cache[path]


def on_a_value(name, text):
    """Whether the call line calls `name` through `.` or `->` on an operand other than `this`."""
    for match in re.finditer(r"(\.|->)\s*" + re.escape(name) + r"\s*\(", text):
        if not text[: match.start()].rstrip().endswith("this"):
            return True
    return False


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("dump")
    parser.add_argument("root", nargs="?")
    parser.add_argument("--sample", type=int, default=0, metavar="N")
    parser.add_argument("--tier", metavar="T", help="sample only the self pairs at this confidence")
    parser.add_argument("--seed", type=int, default=1405)
    args = parser.parse_args()
    if args.sample and args.root is None:
        parser.error("--sample prints each call line, so it needs the tree's root")
    every, on_value, rows, cache = collections.Counter(), collections.Counter(), set(), {}
    with open(args.dump, encoding="utf-8", errors="replace") as dump:
        for row in dump:
            cols = row.rstrip("\n").split("\t")
            if len(cols) < 8 or cols[0:3] != cols[3:6]:
                continue
            every[cols[6]] += 1
            if args.root is None:
                continue
            lines = source_lines(args.root, cols[0], cache)
            line = int(cols[7])
            text = lines[line - 1] if 0 < line <= len(lines) else ""
            if on_a_value(cols[1].rsplit("::", 1)[-1], text):
                on_value[cols[6]] += 1
            if args.sample and (args.tier is None or cols[6] == args.tier):
                rows.add(tuple(cols[:8]))
    print("self pairs per confidence:", dict(sorted(every.items())), "total", sum(every.values()))
    if args.root is not None:
        print("on an operand other than this:", dict(sorted(on_value.items())), "total", sum(on_value.values()))
    if args.sample:
        print(f"self pairs{f' at {args.tier}' if args.tier else ''}: {len(rows)}")
        for cols in random.Random(args.seed).sample(sorted(rows), min(args.sample, len(rows))):
            lines = source_lines(args.root, cols[0], cache)
            line = int(cols[7])
            text = lines[line - 1].strip() if 0 < line <= len(lines) else "?"
            print(f"{cols[0]}:{cols[7]} {cols[1]}@{cols[2]}\n      | {text[:160]}")


if __name__ == "__main__":
    main()
