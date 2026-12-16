#!/usr/bin/env python3
"""Tally the rows an edges delta adds or removes by the caller's owner and the field of `self` or `this` their call
line reads, and name the owners several files declare as a type, whose field a same-named type could have answered.

usage: harness edges fields <base.tsv> <head.tsv> <root> [--show added|removed] [--field REGEX] [--top N]

A row is a pair at one call line of an `edges` dump, and the pool is the rows `edges delta` counts `added` (head
alone holds the pair at that line), or `removed` with --show removed. <root> is the tree of the pool's side: head's
for `added`, base's for `removed`. The caller's owner is its name up to the last `::` or `.`, `-` where it has none.
The field is the last match of --field (group 1; by default the word after `self.`, `self->`, `this.` or `this->`)
before a spelling of the target's last word on the line, where only a receiver chain (`.name`, `.name(...)`) lies
between them. A row whose line reads none counts as `no_field`, one whose spellings of the target do not all read one
field as `mixed`, and one whose file <root> does not hold as `unread`; none of them keys anything. An owner is
declared where a line spells `struct`, `enum`, `union`, `class`, `trait`, `interface`, `type` or `record` and then
its last word, in the files the pool side's dump names as a caller's or a target's: a file no pair names is not read,
so a count is a floor. Each key prints its rows, the files declaring its owner and up to three target names; --top N
(30 by default) caps the keys listed and the last line says how many it left out.
"""

import argparse
import re
from collections import Counter, defaultdict

from delta import load

MIXED = object()
CHAIN = re.compile(r"(?:\s*(?:\.|->|::)\s*[\w$]+\s*(?:\([^;{}]*\))?)*\s*(?:\.|->|::)\s*")
DECLARES = r"\b(?:struct|enum|union|class|trait|interface|type|record)\s+({})\b"


def owner_of(caller):
    """The caller's name up to its last `::` or `.`, and that owner's last word."""
    cut = max(caller.rfind("::"), caller.rfind("."))
    if cut <= 0:
        return "-", None
    owner = caller[:cut]
    return owner, re.split(r"::|\.", owner)[-1].split("<")[0] or None


def text_of(root, path):
    try:
        with open(f"{root}/{path}", encoding="utf-8", errors="replace") as handle:
            return handle.read()
    except OSError:
        return None


def field_of(text, target, field):
    """The field each spelling of the target's last word reads, the last field match before it when only a receiver
    chain lies between them: that field where every spelling reads it, None where none reads one, MIXED where they
    differ."""
    word = re.split(r"::|\.", target)[-1]
    fields = list(field.finditer(text))
    read = set()
    for at in re.finditer(rf"(?<![\w$]){re.escape(word)}(?![\w$])", text):
        found = [match for match in fields if match.end() <= at.start()]
        chained = found and CHAIN.fullmatch(text, found[-1].end(), at.start())
        read.add(found[-1].group(1) if chained else None)
    return MIXED if len(read) > 1 else next(iter(read), None)


def declared(root, paths, names):
    """Each name's files among `paths` that declare it as a type."""
    files = defaultdict(set)
    if not names:
        return files
    spelled = re.compile(DECLARES.format("|".join(map(re.escape, sorted(names)))))
    for path in sorted(paths):
        for match in spelled.finditer(text_of(root, path) or ""):
            files[match.group(1)].add(path)
    return files


def main():
    parser = argparse.ArgumentParser(usage=__doc__.split("usage: ")[1].split("\n")[0])
    parser.add_argument("base")
    parser.add_argument("head")
    parser.add_argument("root")
    parser.add_argument("--show", choices=("added", "removed"), default="added")
    parser.add_argument("--field", default=r"\b(?:self|this)\s*(?:\.|->)\s*(\w+)")
    parser.add_argument("--top", type=int, default=30)
    args = parser.parse_args()
    if args.top < 0:
        parser.error("--top takes 0 or more")
    field = re.compile(args.field)
    base_rows, head_rows = set(), set()
    load(args.base, base_rows)
    load(args.head, head_rows)
    there, rows = (base_rows, head_rows) if args.show == "added" else (head_rows, base_rows)
    pool = sorted(row for row in rows if row not in there)
    path, text, keys, targets, apart = None, None, Counter(), defaultdict(Counter), Counter()
    for key, line in pool:
        if key[0] != path:
            path, text = key[0], text_of(args.root, key[0])
            text = None if text is None else text.splitlines()
        if text is None:
            apart["unread"] += 1
            continue
        read = field_of(text[line - 1], key[4], field) if 0 < line <= len(text) else None
        if read is None or read is MIXED:
            apart["no_field" if read is None else "mixed"] += 1
            continue
        owner = owner_of(key[1])
        keys[(owner, read)] += 1
        targets[(owner, read)][re.split(r"::|\.", key[4])[-1]] += 1
    names = {bare for (_, bare), _ in keys if bare}
    files = declared(args.root, {key[0] for key, _ in rows} | {key[3] for key, _ in rows}, names)
    print(f"{args.show} pairs={len({key for key, _ in pool})} rows={len(pool)} read_a_field={sum(keys.values())} "
          f"keys={len(keys)} no_field={apart['no_field']} mixed={apart['mixed']} unread={apart['unread']}")
    shared = [item for item in keys.items() if len(files.get(item[0][0][1], ())) > 1]
    print(f"keys whose owner two or more files declare: {len(shared)}, rows={sum(count for _, count in shared)}")
    listed = sorted(keys.items(), key=lambda item: (-item[1], item[0][0][0], item[0][1]))
    for ((owner, bare), read), count in listed[:args.top]:
        named = targets[((owner, bare), read)]
        more = f" (+{len(named) - 3})" if len(named) > 3 else ""
        shown = ", ".join(name for name, _ in named.most_common(3))
        print(f"{count:>8} {owner} .{read} declared_in={len(files.get(bare, ()))} -> {shown}{more}")
    if len(listed) > args.top:
        print(f"({len(listed) - args.top} more keys, rows={sum(count for _, count in listed[args.top:])})")


if __name__ == "__main__":
    main()
