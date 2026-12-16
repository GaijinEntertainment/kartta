#!/usr/bin/env python3
"""Compare two `unbound` lists of one tree: the call sites that miss on one side alone, and the reason each site moved
between.

usage: harness edges unbound <base.tsv> <tip.tsv> [--show added|removed|moved] [--reason REGEX] [--sample N] [--seed S]
                             [--root TREE]

A row is `reason, path:line, caller, callee, receiver`, each field escaped as the `unbound` bin's header says. A site is
keyed by its path, line, callee and receiver, so a renamed caller keeps its site, and the calls of one key on one line
pair up by caller, then by reason. Counts the sites each side holds, those that kept their reason, moved to another
reason, added (they miss in tip alone) and removed (they miss in base alone), then the count of each move
`base -> tip`, where `-` is the side on which the site misses nothing: it binds, or no call is recorded there.

--show picks the pool, `added` by default, that --reason narrows to the moves it matches (as `Ambiguous -> -`) and
--sample N draws from, seeded, every site when N is past the pool; the sample's first line names its pool and size.
--root adds each sampled site's source line.
"""

import argparse
import random
import re
from collections import Counter, defaultdict

from delta import source_line

UNESCAPES = {"\\\\": "\\", "\\t": "\t", "\\n": "\n", "\\r": "\r"}
NONE = "-"


def unescaped(field):
    return re.sub(r"\\[\\tnr]", lambda match: UNESCAPES[match.group()], field)


def sites(path):
    """Each site's reasons and callers, by path, line, callee and receiver."""
    held = defaultdict(list)
    with open(path, encoding="utf-8", errors="replace") as handle:
        for row in handle:
            fields = row.rstrip("\n").split("\t")
            if len(fields) != 5:
                continue
            reason, site, caller, callee, receiver = fields
            place, line = site.rsplit(":", 1)
            held[(place, int(line), callee, receiver)].append((reason, caller))
    return held


def unmatched(rows, matched):
    """The rows left once each reason drops as many rows as `matched` counts of it."""
    left, out = Counter(matched), []
    for row in rows:
        if left[row[0]]:
            left[row[0]] -= 1
        else:
            out.append(row)
    return out


def paired(gone, came, key, moves):
    """Adds a move for each row of `gone` and `came` in turn, `-` on the side that runs out first."""
    for index in range(max(len(gone), len(came))):
        old = gone[index] if index < len(gone) else (NONE, None)
        new = came[index] if index < len(came) else (NONE, None)
        moves.append((old[0], new[0], key, new[1] or old[1]))


def compared(base, tip):
    """Every site that is not kept as `(from, to, key, caller)`, and the count kept. A call kept with its caller
    pairs first, then the other calls of a caller both sides hold, each a move, then a call kept under a renamed
    caller, so a move names the caller whose reason moved."""
    moves, kept = [], 0
    for key in base.keys() | tip.keys():
        before, after = Counter(base.get(key, ())), Counter(tip.get(key, ()))
        same = before & after
        before, after = before - same, after - same
        stable = {caller for _, caller in before} & {caller for _, caller in after}
        for caller in sorted(stable):
            paired(sorted(row for row in before.elements() if row[1] == caller),
                   sorted(row for row in after.elements() if row[1] == caller), key, moves)
        before = [row for row in sorted(before.elements()) if row[1] not in stable]
        after = [row for row in sorted(after.elements()) if row[1] not in stable]
        renamed = Counter(reason for reason, _ in before) & Counter(reason for reason, _ in after)
        kept += sum(same.values()) + sum(renamed.values())
        paired(unmatched(before, renamed), unmatched(after, renamed), key, moves)
    return moves, kept


def ranked(tally):
    return sorted(tally.items(), key=lambda item: (-item[1], item[0]))


def pool_of(move):
    return "added" if move[0] == NONE else "removed" if move[1] == NONE else "moved"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("base")
    parser.add_argument("tip")
    parser.add_argument("--show", default="added", choices=["added", "removed", "moved"])
    parser.add_argument("--reason", metavar="REGEX", help="keep the --show pool's moves that match, as `A -> B`")
    parser.add_argument("--sample", type=int, default=0)
    parser.add_argument("--seed", type=int, default=203)
    parser.add_argument("--root", help="the listed tree, to print each sampled site's source line")
    args = parser.parse_args()

    base, tip = sites(args.base), sites(args.tip)
    moves, kept = compared(base, tip)
    pools = Counter(pool_of(move) for move in moves)
    print(f"sites base={sum(map(len, base.values()))} tip={sum(map(len, tip.values()))} kept={kept} "
          f"moved={pools['moved']} added={pools['added']} removed={pools['removed']}")
    print("moves base -> tip:")
    for (before, after), count in ranked(Counter(move[:2] for move in moves)):
        print(f"  {count:>6} {before} -> {after}")

    if not args.sample:
        return
    pool = sorted(move for move in moves if pool_of(move) == args.show)
    if args.reason:
        pattern = re.compile(args.reason)
        pool = [move for move in pool if pattern.search(f"{move[0]} -> {move[1]}")]
    drawn = sorted(random.Random(args.seed).sample(pool, min(args.sample, len(pool))), key=lambda move: move[2])
    matching = f" matching {args.reason}" if args.reason else ""
    print(f"sampled {len(drawn)} of {len(pool)} {args.show}{matching}, seed {args.seed}")
    for before, after, (place, line, callee, receiver), caller in drawn:
        on = "" if receiver == "<none>" else f" on {receiver}"
        print(f"{before} -> {after} {place}:{line} {caller} calls {callee}{on}")
        if args.root:
            print(f"    | {source_line(args.root, unescaped(place), line)}")


if __name__ == "__main__":
    main()
