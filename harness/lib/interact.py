#!/usr/bin/env -S python3 -I
"""Which pairs a unit moves only because main moved under it: the unit's edge delta on its old base against its delta
on the new base.

usage: harness edges interact <old-base.tsv> <old-tip.tsv> <new-base.tsv> <new-tip.tsv> [--root TREE] [--sample N] [--seed S]

Prints, for added, removed and moved pairs, how many the unit moves on one base and not on the other, and samples each
side with its source line. Pairs are keyed as delta.py keys an `edges` dump.
"""

import argparse
import random
import sys


def load(path):
    edges = {}
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            parts = line.rstrip("\n").split("\t")
            if len(parts) == 9 and parts[8] in ("read", "write", "update"):
                sys.exit(f"{path}: a `sites` dump without the kind column, written before it; dump it again")
            if len(parts) in (8, 9):
                edges[tuple(parts[:6])] = (int(parts[6]), int(parts[7]))
    return edges


def delta(base, head):
    added = {k: head[k] for k in head.keys() - base.keys()}
    removed = {k: base[k] for k in base.keys() - head.keys()}
    moved = {k: (base[k][0], head[k][0], head[k][1]) for k in base.keys() & head.keys() if base[k][0] != head[k][0]}
    return added, removed, moved


def source_line(root, path, line):
    try:
        with open(f"{root}/{path}", encoding="utf-8", errors="replace") as handle:
            for number, text in enumerate(handle, 1):
                if number == line:
                    return text.strip()[:160]
    except OSError:
        pass
    return "?"


def show(title, pairs, root, sample, rng):
    print(f"{title}: {len(pairs)}")
    keys = sorted(pairs)
    for key in rng.sample(keys, min(sample, len(keys))):
        value = pairs[key]
        confidence, line = (f"{value[0]}->{value[1]}", value[2]) if len(value) == 3 else value
        print(f"  {confidence} {key[0]}:{line} {key[1]} -> {key[4]} @ {key[3]}:{key[5]}")
        if root:
            print(f"      | {source_line(root, key[0], line)}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("old_base")
    parser.add_argument("old_tip")
    parser.add_argument("new_base")
    parser.add_argument("new_tip")
    parser.add_argument("--root")
    parser.add_argument("--sample", type=int, default=30)
    parser.add_argument("--seed", type=int, default=1)
    args = parser.parse_args()
    rng = random.Random(args.seed)
    old = delta(load(args.old_base), load(args.old_tip))
    new = delta(load(args.new_base), load(args.new_tip))
    for name, before, after in zip(("added", "removed", "moved"), old, new):
        show(f"{name} on the new base only", {k: after[k] for k in after.keys() - before.keys()}, args.root,
             args.sample, rng)
        show(f"{name} on the old base only", {k: before[k] for k in before.keys() - after.keys()}, args.root,
             args.sample, rng)


if __name__ == "__main__":
    main()
