#!/usr/bin/env python3
"""Count the definitions of some kinds that keep no caller: no pair of an `edges` dump of the same tree and side
calls them, a definition's call of itself left out.

usage: harness edges uncalled <defs.tsv> <edges.tsv> --kind K[,K...] [--sample N] [--seed S] [--root TREE]

<defs.tsv> is a `defs` dump, whose kinds are the labels answers print (func, method, macro, ...), and <edges.tsv> the
`edges` dump of the same revision, tree and languages. A definition is its file, qualified name and start line, as an
`edges` row names its callee, read back from the escapes `defs` writes them with, and its kind; rows that share all
four are one definition. An `edges` row ends with its callee's kind in a ninth column, so it calls the definition of
that kind; a row of eight columns, from a dump written before that column, calls every kind that shares the three
fields. Prints one line per kind asked for, with its definitions and those no caller calls, then, with --sample N, N of
each kind's uncalled ones drawn by the seed under a `<kind> uncalled sample: k of M` line, every one when N is past
them, each as `file:line qualified-name kind`, and with --root its source line.
"""

import argparse
import random
from collections import Counter

from delta import source_line, unescaped


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("defs")
    parser.add_argument("edges")
    parser.add_argument("--kind", required=True, help="the kinds to count, comma-separated, as func,method")
    parser.add_argument("--sample", type=int, default=0)
    parser.add_argument("--seed", type=int, default=203)
    parser.add_argument("--root", help="the dumped tree, to print each sampled definition's source line")
    args = parser.parse_args()
    if args.sample < 0:
        parser.error("--sample takes a count of 0 or more")
    kinds = list(dict.fromkeys(args.kind.split(",")))

    called, called_any = set(), set()
    with open(args.edges, encoding="utf-8") as handle:
        for line in handle:
            parts = line.rstrip("\n").split("\t")
            if len(parts) == 9 and parts[:3] != parts[3:6]:
                called.add((*parts[3:6], parts[8]))
            elif len(parts) == 8 and parts[:3] != parts[3:6]:
                called_any.add(tuple(parts[3:6]))
    definitions = set()
    with open(args.defs, encoding="utf-8") as handle:
        for line in handle:
            parts = line.rstrip("\n").split("\t")
            if len(parts) == 5 and parts[2] in kinds:
                definitions.add((unescaped(parts[0]), unescaped(parts[1]), parts[3], parts[2]))
    held, pools = Counter(), {kind: [] for kind in kinds}
    for definition in sorted(definitions):
        held[definition[3]] += 1
        if definition not in called and definition[:3] not in called_any:
            pools[definition[3]].append(definition)
    for kind in kinds:
        print(f"{kind}: definitions={held[kind]} uncalled={len(pools[kind])}")
    if not args.sample:
        return
    for kind in kinds:
        pool = pools[kind]
        picked = sorted(random.Random(args.seed).sample(pool, min(args.sample, len(pool))))
        print(f"{kind} uncalled sample: {len(picked)} of {len(pool)}")
        for path, name, line, _ in picked:
            print(f"{path}:{line} {name} {kind}")
            if args.root:
                print(f"      | {source_line(args.root, path, int(line))}")


if __name__ == "__main__":
    main()
