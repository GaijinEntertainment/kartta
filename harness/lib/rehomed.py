#!/usr/bin/env -S python3 -I
"""Splits an `edges` delta by what moved at each call site, for a change that folds declarations.

usage: harness edges rehomed <base.tsv> <head.tsv> [--root TREE] [--sample N] [--seed S] [--show CLASS]

A call site is (caller file, caller, caller line, site line). Each site's removed and added targets are compared:
- rehomed: the same qualified name in the same file at another line, the declaration replaced by the definition, at
  the same confidence;
- rehomed-tier: the same, at another confidence;
- relinked: the same qualified name in another file;
- rebound: another qualified name;
- only-added, only-removed: the site gains or loses a target with no counterpart.
"""
import argparse
import collections
import csv
import random
import sys

csv.field_size_limit(10**7)


def load(path):
    with open(path, newline="", errors="replace") as source:
        return {tuple(row) for row in csv.reader(source, delimiter="\t", quoting=csv.QUOTE_NONE) if len(row) >= 8}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("base")
    parser.add_argument("head")
    parser.add_argument("--root")
    parser.add_argument("--sample", type=int, default=0)
    parser.add_argument("--seed", type=int, default=416)
    parser.add_argument("--show")
    args = parser.parse_args()
    base, head = load(args.base), load(args.head)
    removed, added = collections.defaultdict(list), collections.defaultdict(list)
    for row in base - head:
        removed[(row[0], row[1], row[2], row[7])].append(row)
    for row in head - base:
        added[(row[0], row[1], row[2], row[7])].append(row)
    classes = collections.defaultdict(list)
    for site in removed.keys() | added.keys():
        gone, new = list(removed.get(site, [])), list(added.get(site, []))
        for old in list(gone):
            same = [row for row in new if row[3] == old[3] and row[4] == old[4]]
            if same:
                name = "rehomed" if same[0][6] == old[6] else "rehomed-tier"
                classes[name].append((old, same[0]))
                gone.remove(old)
                new.remove(same[0])
        for old in list(gone):
            same = [row for row in new if row[4] == old[4]]
            if same:
                classes["relinked"].append((old, same[0]))
                gone.remove(old)
                new.remove(same[0])
        while gone and new:
            classes["rebound"].append((gone.pop(), new.pop()))
        classes["only-removed"].extend((row, None) for row in gone)
        classes["only-added"].extend((None, row) for row in new)
    for name in sorted(classes):
        print(f"{name}: {len(classes[name])}")
    if not args.show:
        return
    pool = sorted(classes[args.show], key=str)
    random.seed(args.seed)
    for old, new in random.sample(pool, min(args.sample, len(pool))):
        site = old or new
        print(f"{site[0]}:{site[7]} {site[1]}")
        print(f"  was {old[3]}:{old[5]} {old[4]} @{old[6]}" if old else "  was -")
        print(f"  now {new[3]}:{new[5]} {new[4]} @{new[6]}" if new else "  now -")
        if args.root:
            with open(f"{args.root}/{site[0]}", errors="replace") as source:
                print("  |", source.read().split("\n")[int(site[7]) - 1].strip()[:150])


if __name__ == "__main__":
    sys.exit(main())
