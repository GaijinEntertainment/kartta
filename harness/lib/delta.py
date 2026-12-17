#!/usr/bin/env -S python3 -I
"""Compare two dumps of `edges` or `sites`: pairs added, removed, and moved between confidences; sample each kind.

usage: harness edges delta <base.tsv> <head.tsv> [--show POOL[,POOL...]|all] [--sample N] [--tier T] [--root TREE]
                [--brief] [--by-target N] [--by-caller N] [--caller-path REGEX] [--caller-skip REGEX]
                [--callee-path REGEX] [--target REGEX]
                [--unbound] [--seed S]

An `edges` row ends with its target's kind in a ninth column, and a `sites` row with the use's access and the target's
kind in a ninth and a tenth; an `implementors` or `includes` row holds eight, and a `sites` dump written before the
kind column is refused. A `sites` row is keyed by its line and access as well, so each site compares on its own; the
kind keys no row. An `edges` pair is keyed without its call line, so the first line counts the rows, each a pair at
one line of its dump, beside the pairs: a call line dropped from a pair that keeps another is a removed row alone.
A sampled removed pair lists what its line binds in head, an added one what its line bound in
base, under any caller of that file, so a pair whose caller was renamed shows its new caller. --root prints each
sampled pair's source line from the tree; an `includes` pair, which records no line, prints the first line of the
including file that names the included file's name, with its number. --sample N with N past the pool prints all of it.
--unbound narrows the removed pool, for --by-target and --sample, to the pairs whose line binds nothing in head.
A renamed pair is an added pair that takes a removed pair's place: at one call line, under a caller and a target that
each kept its file and definition line, one name or both changed; it counts in added and removed as well, and a
sampled one shows the removed pair it replaces unless --brief.
--sample, --by-target and --by-caller draw from each --show pool in turn: `added`, `removed`, `moved` or `renamed`,
a comma-separated list of them, or `all`, `added` by default. Each pool's sample opens with a line naming that pool, its
size and how many it drew, and draws as a call with that pool alone would.
"""

import argparse
import random
import re
import sys
from collections import Counter

# constraint: a `sites` row of nine columns holds its access last, which no kind label but `type` spells
ACCESSES = ("read", "write", "update")


def load(path, rows=None):
    """The pairs of a dump, each with its confidence and one of its lines; `rows`, if given, gains each (pair, line)
    of an `edges` dump, whose key holds no line."""
    edges = {}
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            parts = line.rstrip("\n").split("\t")
            if len(parts) == 9 and parts[8] in ACCESSES:
                sys.exit(f"{path}: a `sites` dump without the kind column, written before it; dump it again")
            if len(parts) in (8, 9):
                key = tuple(parts[:6])
            elif len(parts) == 10:
                key = (*parts[:6], parts[7], parts[8])
            else:
                continue
            at = int(parts[7])
            edges[key] = (int(parts[6]), at)
            if rows is not None and len(key) == 6:
                rows.add((key, at))
    return edges


def fmt(key, confidence, line):
    caller_file, caller, _, callee_file, callee, callee_line = key[:6]
    access = f" {key[7]}" if len(key) == 8 else ""
    return f"{confidence:>3} {caller_file}:{line} {caller} ->{access} {callee} @ {callee_file}:{callee_line}"


def by_site(edges):
    """Each call line's pairs, by the caller's file and the line, so a pair whose caller was renamed still shows."""
    sites = {}
    for key, (confidence, line) in edges.items():
        sites.setdefault((key[0], line), []).append(fmt(key, confidence, line))
    return sites


def targets(there):
    """What a site binds on the other side, five at most: a minified bundle's one line binds thousands."""
    if not there:
        return "nothing at that line"
    return " | ".join(there[:5]) + (f" | ({len(there) - 5} more)" if len(there) > 5 else "")


def source_line(root, path, line):
    try:
        with open(f"{root}/{path}", encoding="utf-8", errors="replace") as handle:
            for number, text in enumerate(handle, 1):
                if number == line:
                    return text.strip()[:160]
    except OSError:
        pass
    return "?"


INCLUDE_WORD = re.compile(r"\b(include|require|import|use)")


def pair_line(root, key, line):
    """The source line a sampled pair names. An `includes` pair records no line (the engine keeps none), so it is the
    first line of the including file that names the included file's name, a line with an include word first, as
    `<number>: <text>`."""
    if key[1] != "includes":
        return source_line(root, key[0], line)
    name, named = key[3].rsplit("/", 1)[-1], None
    try:
        with open(f"{root}/{key[0]}", encoding="utf-8", errors="replace") as handle:
            for number, text in enumerate(handle, 1):
                if name in text:
                    found = f"{number}: {text.strip()[:160]}"
                    if INCLUDE_WORD.search(text):
                        return found
                    named = named or found
    except OSError:
        pass
    return named or "?"


POOLS = ("added", "removed", "moved", "renamed")


def place(key, line):
    """Where a row sits with its names left out: the caller's file and definition line, the target's, and the call."""
    return (key[0], key[2], key[3], key[5], *key[7:], line)


def renames(base_rows, head_rows, base, head):
    """Each added pair that takes the place of a removed one: at one call line, its caller and its target each kept
    their file and definition line, and one name or both changed. Maps the added pair to the removed one and the line
    they share."""
    gained = {}
    for key, line in head_rows:
        if key not in base:
            gained.setdefault(place(key, line), []).append(key)
    if not gained:
        return {}
    for candidates in gained.values():
        candidates.sort(reverse=True)
    found, taken = {}, set()
    for key, line in sorted(row for row in base_rows if row[0] not in head):
        candidates = gained.get(place(key, line))
        if key in taken or not candidates:
            continue
        while candidates and candidates[-1] in found:
            candidates.pop()
        if candidates:
            found[candidates.pop()] = (key, line)
            taken.add(key)
    return found


def pools_named(text):
    names = POOLS if text == "all" else text.split(",")
    unknown = [name for name in names if name not in POOLS]
    if unknown:
        raise argparse.ArgumentTypeError(f"no pool {', '.join(unknown)}; pass all or a list of {', '.join(POOLS)}")
    return list(dict.fromkeys(names))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("base")
    parser.add_argument("head")
    parser.add_argument("--sample", type=int, default=0)
    parser.add_argument("--seed", type=int, default=203)
    parser.add_argument("--show", default=["added"], type=pools_named, metavar="POOL[,POOL...]|all",
                        help=f"the pools to tally and sample, of {', '.join(POOLS)} (default added)")
    parser.add_argument("--tier", type=int)
    parser.add_argument("--root", help="the dumped tree, to print each sampled pair's source line")
    parser.add_argument("--brief", action="store_true", help="print each sampled pair alone, not the other side's")
    parser.add_argument("--by-target", type=int, metavar="N", default=0,
                        help="tally the --show pool by target file and by target, the N largest of each")
    parser.add_argument("--by-caller", type=int, metavar="N", default=0,
                        help="tally the --show pool by caller file and by caller, the N largest of each")
    parser.add_argument("--caller-path", metavar="REGEX", help="keep only the pairs whose caller's file matches")
    parser.add_argument("--caller-skip", metavar="REGEX", help="drop the pairs whose caller's file matches")
    parser.add_argument("--callee-path", metavar="REGEX", help="keep only the pairs whose target's file matches")
    parser.add_argument("--target", metavar="REGEX", help="keep only the pairs whose target's qualified name matches")
    parser.add_argument("--unbound", action="store_true",
                        help="with --show removed, keep only the pairs whose line binds nothing in head")
    args = parser.parse_args()

    base_rows, head_rows = set(), set()
    base, head = load(args.base, base_rows), load(args.head, head_rows)
    unfiltered = head
    for flag, column in ((args.caller_path, 0), (args.callee_path, 3), (args.target, 4)):
        if flag:
            pattern = re.compile(flag)
            base = {key: value for key, value in base.items() if pattern.search(key[column])}
            head = {key: value for key, value in head.items() if pattern.search(key[column])}
    if args.caller_skip:
        pattern = re.compile(args.caller_skip)
        base = {key: value for key, value in base.items() if not pattern.search(key[0])}
        head = {key: value for key, value in head.items() if not pattern.search(key[0])}
    if args.caller_path or args.callee_path or args.target or args.caller_skip:
        base_rows = {row for row in base_rows if row[0] in base}
        head_rows = {row for row in head_rows if row[0] in head}
    added = [key for key in head if key not in base]
    removed = [key for key in base if key not in head]
    moved = [key for key in head if key in base and head[key][0] != base[key][0]]
    if base_rows or head_rows:
        rows = (len(base_rows), len(head_rows), sum(row not in base_rows for row in head_rows),
                sum(row not in head_rows for row in base_rows))
    else:
        rows = (len(base), len(head), len(added), len(removed))
    print(
        f"pairs base={len(base)} head={len(head)} added={len(added)} removed={len(removed)} moved={len(moved)}; "
        "rows (pair and line) base={} head={} added={} removed={}".format(*rows)
    )
    print("added by tier", sorted(Counter(head[key][0] for key in added).items(), reverse=True))
    print("removed by tier", sorted(Counter(base[key][0] for key in removed).items(), reverse=True))
    print(
        "moved",
        sorted(Counter((base[key][0], head[key][0]) for key in moved).items(), key=lambda item: -item[1])[:12],
    )
    # a removed pair whose caller gained a pair at the same line is a rebinding, not a loss
    head_sites = {(key[0], key[1], key[2], head[key][1]) for key in added}
    rebound = sum(1 for key in removed if (key[0], key[1], key[2], base[key][1]) in head_sites)
    print(f"removed pairs whose line now binds another target: {rebound}")
    # a removed pair whose line binds the same target under another caller name is the same call, renamed
    head_targets = {(key[0], head[key][1], *key[3:]) for key in added}
    renamed = sum(1 for key in removed if (key[0], base[key][1], *key[3:]) in head_targets)
    print(f"removed pairs whose line binds the same target under another caller: {renamed}")
    renamed_from = renames(
        base_rows or [(key, base[key][1]) for key in removed],
        head_rows or [(key, head[key][1]) for key in added],
        base,
        head,
    )
    kinds = Counter(
        "both" if old[1] != new[1] and old[4] != new[4] else "caller" if old[1] != new[1] else "target"
        for new, (old, _) in renamed_from.items()
    )
    print(
        "removed pairs whose caller or target kept its file and definition line under another name (renamed): "
        f"{len(renamed_from)} (caller {kinds['caller']}, target {kinds['target']}, both {kinds['both']})"
    )

    if args.unbound:
        if "removed" not in args.show:
            parser.error("--unbound narrows the removed pairs; pass --show removed")
        bound = {(key[0], line) for key, (_, line) in unfiltered.items()}
        removed = [key for key in removed if (key[0], base[key][1]) not in bound]
        print(f"removed pairs whose line binds nothing in head: {len(removed)}")

    pools = {"added": added, "removed": removed, "moved": moved, "renamed": list(renamed_from)}
    for show in args.show:
        pool = pools[show]
        source = base if show == "removed" else head
        if args.tier is not None:
            pool = [key for key in pool if source[key][0] == args.tier]
        tallies = (
            (args.by_caller, "caller file", lambda key: key[0]),
            (args.by_caller, "caller", lambda key: f"{key[1]} @ {key[0]}"),
            (args.by_target, "target file", lambda key: key[3]),
            (args.by_target, "target", lambda key: f"{key[4]} @ {key[3]}"),
        )
        for largest, label, part in tallies:
            if largest:
                print(f"{show} by {label}:")
                for name, count in Counter(part(key) for key in pool).most_common(largest):
                    print(f"  {count:>6} {name}")
        if not args.sample:
            continue
        other = by_site(base) if show == "added" else by_site(head) if show == "removed" else None
        picked = random.Random(args.seed).sample(sorted(pool), min(args.sample, len(pool)))
        at_tier = f" at tier {args.tier}" if args.tier is not None else ""
        print(f"{show} sample: {len(picked)} of {len(pool)} pairs{at_tier}")
        for key in picked:
            confidence, line = source[key]
            extra = ""
            if show == "moved":
                extra = f"  (was {base[key][0]})"
            elif show == "renamed":
                old, line = renamed_from[key]
                extra = "" if args.brief else f"  was: {fmt(old, base[old][0], line)}"
            elif not args.brief:
                there = other.get((key[0], line), [])
                label = "now" if show == "removed" else "was"
                extra = f"  {label}: {targets(there)}"
            print(fmt(key, confidence, line) + extra)
            if args.root:
                print(f"      | {pair_line(args.root, key, line)}")


if __name__ == "__main__":
    main()
