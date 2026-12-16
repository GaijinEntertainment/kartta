#!/usr/bin/env -S python3 -I
"""Compare two `ambiguous` dumps: the definitions whose ambiguous count moved, by direction, and a sample of them.

usage: harness edges ambiguous <base.tsv> <tip.tsv> [--sample N] [--seed S] [--root TREE]

A row is a definition's file, qualified name and line, its ambiguous count, the calls and the uses of it, then the first
sites the answer lists, as the `ambiguous` bin's header says. Rows join on file, name and line, and a definition with
no row on one side counts 0 there. Prints the definitions each side holds, those whose count moved by direction (up,
down, from_0, to_0), and each side's sums. --sample N draws N moved definitions, every one when N is past them, and
prints each with its counts on both sides and the listed sites only one side lists, `+` for the tip's and `-` for the
base's; --root adds the source line of each definition and site. Exits 0 whether a count moved or not.
"""

import argparse
import random
import re
from pathlib import Path

UNESCAPES = {"\\\\": "\\", "\\t": "\t", "\\n": "\n", "\\r": "\r"}
DIRECTIONS = ("up", "down", "from_0", "to_0")
ZERO = (0, 0, 0, ())


def unescaped(field):
    return re.sub(r"\\[\\tnr]", lambda match: UNESCAPES[match.group()], field)


def load(path):
    rows = {}
    for line in Path(path).read_text(encoding="utf-8", errors="replace").splitlines():
        fields = line.split("\t")
        if len(fields) < 6:
            continue
        rows[tuple(fields[:3])] = (int(fields[3]), int(fields[4]), int(fields[5]), tuple(fields[6:]))
    return rows


def direction(before, after):
    if before == 0:
        return "from_0"
    if after == 0:
        return "to_0"
    return "up" if after > before else "down"


def source_line(root, path, line):
    try:
        lines = (Path(root) / unescaped(path)).read_text(encoding="utf-8", errors="replace").splitlines()
    except OSError:
        return "?"
    return lines[line - 1].strip()[:160] if 0 < line <= len(lines) else "?"


def site_text(site, root):
    kind, rest = site.split(":", 1)
    path, line = rest.rsplit(":", 1)
    text = f"{kind} {path}:{line}"
    return f"{text} | {source_line(root, path, int(line))}" if root else text


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("base")
    parser.add_argument("tip")
    parser.add_argument("--sample", type=int, default=0)
    parser.add_argument("--seed", type=int, default=203)
    parser.add_argument("--root", help="the dumped tree, to print each sampled definition's and site's source line")
    args = parser.parse_args()

    base, tip = load(args.base), load(args.tip)
    moved = sorted(key for key in base.keys() | tip.keys() if base.get(key, ZERO)[0] != tip.get(key, ZERO)[0])
    by_direction = {name: 0 for name in DIRECTIONS}
    for key in moved:
        by_direction[direction(base.get(key, ZERO)[0], tip.get(key, ZERO)[0])] += 1
    print(f"definitions base={len(base)} tip={len(tip)} moved={len(moved)} "
          + " ".join(f"{name}={count}" for name, count in by_direction.items()))
    for side, rows in (("base", base), ("tip", tip)):
        sums = [sum(row[index] for row in rows.values()) for index in range(3)]
        print(f"{side} ambiguous={sums[0]} calls={sums[1]} uses={sums[2]}")
    if not args.sample or not moved:
        return
    drawn = sorted(random.Random(args.seed).sample(moved, min(args.sample, len(moved))))
    print(f"sampled {len(drawn)} of {len(moved)} moved, seed {args.seed}")
    for key in drawn:
        (before, before_calls, before_uses, before_sites) = base.get(key, ZERO)
        (after, after_calls, after_uses, after_sites) = tip.get(key, ZERO)
        path, name, line = key
        print(f"{direction(before, after)} {path}:{line} {name} ambiguous {before}->{after} "
              f"calls {before_calls}->{after_calls} uses {before_uses}->{after_uses}")
        if args.root:
            print(f"    | {source_line(args.root, path, int(line))}")
        for mark, sites, other in (("-", before_sites, after_sites), ("+", after_sites, before_sites)):
            for site in sites:
                if site not in other:
                    print(f"  {mark} {site_text(site, args.root)}")


if __name__ == "__main__":
    main()
