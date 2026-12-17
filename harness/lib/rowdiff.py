#!/usr/bin/env -S python3 -I
"""Compare the records two `extract --rows` outputs hold for the same files: per record kind, the rows of each side,
the rows added, removed and moved, and the receivers each side records with their bytes, so a change that respells
receivers states its added work as their count and bytes.

usage: harness symbols rowdiff <base.tsv> <head.tsv> [--kind K]... [--show added|removed|moved] [--sample N] [--seed S]

A row is keyed on its file, kind, name, line and site. Of the rows only one side holds, a removed and an added row of
one key pair up as moved, in the order of their receivers and fields; the others stay added or removed. A moved row
moves its receiver, its fields or both. A receiver is a receiver column other than `-`, and its bytes are the UTF-8
bytes of the type or qualifier it spells, none for `own`. One line per kind, as

    call rows=12->13 added=1 removed=0 moved=2 moved_receiver=2 moved_fields=0 receivers=8->9 bytes=80->95 (+15)

and with --show, a seeded sample of N rows (30 by default) of that side, headed by `-- <side>: <drawn> of <all>`: an
added or removed row as `file:line kind name [site] receiver fields...`, a moved one with the base's receiver `->` the
head's, and the fields only one side holds, each led by `-` or `+`. --kind keeps the kinds given. Make the two outputs
with `harness symbols rewritten <extract-bin> <root> --rows --out <file>` over the same files, `--glob` for a tree.
"""

import argparse
import collections
import random
import re
import sys

ESCAPED = re.compile(r"\\(.)")
UNESCAPE = {"t": "\t", "n": "\n", "r": "\r"}


def rows(path):
    found = collections.Counter()
    with open(path, encoding="utf-8") as source:
        for number, line in enumerate(source, 1):
            columns = line.rstrip("\n").split("\t")
            if len(columns) < 6:
                sys.exit(f"{path}:{number}: not a row of extract --rows")
            file, kind, name, receiver, at, site = columns[:6]
            found[(file, kind, name, at, site, receiver, tuple(columns[6:]))] += 1
    return found


def receiver_bytes(receiver):
    spelled = receiver.partition(":")[2]
    return len(ESCAPED.sub(lambda match: UNESCAPE.get(match[1], match[1]), spelled).encode())


def split(base, head):
    """The rows only one side holds, each removed and added row of one key paired as moved."""
    removed, added = base - head, head - base
    by_key = collections.defaultdict(lambda: ([], []))
    for side, held in enumerate((removed, added)):
        for row, count in held.items():
            by_key[row[:5]][side].extend([row] * count)
    moved, only_base, only_head = [], [], []
    for gone, came in by_key.values():
        gone.sort()
        came.sort()
        moved.extend(zip(gone, came))
        only_base.extend(gone[len(came):])
        only_head.extend(came[len(gone):])
    return moved, only_head, only_base


def tally(kind, base, head, moved, added, removed):
    sides = []
    for held in (base, head):
        kept = [(row, count) for row, count in held.items() if row[1] == kind]
        sides.append((sum(count for _, count in kept),
                      sum(count for row, count in kept if row[5] != "-"),
                      sum(count * receiver_bytes(row[5]) for row, count in kept if row[5] != "-")))
    moves = [(was, now) for was, now in moved if was[1] == kind]
    (rows_base, receivers_base, bytes_base), (rows_head, receivers_head, bytes_head) = sides
    return (f"{kind} rows={rows_base}->{rows_head} added={sum(row[1] == kind for row in added)} "
            f"removed={sum(row[1] == kind for row in removed)} moved={len(moves)} "
            f"moved_receiver={sum(was[5] != now[5] for was, now in moves)} "
            f"moved_fields={sum(was[6] != now[6] for was, now in moves)} "
            f"receivers={receivers_base}->{receivers_head} bytes={bytes_base}->{bytes_head} "
            f"({bytes_head - bytes_base:+d})")


def shown(entry):
    if isinstance(entry[0], tuple):
        (file, kind, name, at, site, was, fields_was), now = entry
        fields = [f"-{field}" for field in fields_was if field not in now[6]]
        fields += [f"+{field}" for field in now[6] if field not in fields_was]
        return " ".join([f"{file}:{at} {kind} {name} [{site}] {was} -> {now[5]}", *fields])
    file, kind, name, at, site, receiver, fields = entry
    return " ".join([f"{file}:{at} {kind} {name} [{site}] {receiver}", *fields])


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("base")
    parser.add_argument("head")
    parser.add_argument("--kind", action="append")
    parser.add_argument("--show", choices=["added", "removed", "moved"])
    parser.add_argument("--sample", type=int, default=30)
    parser.add_argument("--seed", type=int, default=1)
    args = parser.parse_args()
    base, head = rows(args.base), rows(args.head)
    moved, added, removed = split(base, head)
    kinds = sorted({row[1] for row in base} | {row[1] for row in head})
    for kind in kinds:
        if args.kind is None or kind in args.kind:
            print(tally(kind, base, head, moved, added, removed))
    if args.show:
        pool = sorted(
            entry for entry in {"added": added, "removed": removed, "moved": moved}[args.show]
            if args.kind is None or (entry[0] if args.show == "moved" else entry)[1] in args.kind
        )
        picked = sorted(random.Random(args.seed).sample(pool, min(args.sample, len(pool))))
        print(f"-- {args.show}: {len(picked)} of {len(pool)}")
        for entry in picked:
            print(shown(entry))


if __name__ == "__main__":
    main()
