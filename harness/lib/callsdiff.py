#!/usr/bin/env -S python3 -I
"""Compare two `calls` dumps of one tree: the calls that gained a binding, lost one or moved to another definition, and
a sample of each.

usage: harness edges calls <base.tsv> <tip.tsv> [--sample N] [--seed S] [--root TREE]

A call is the same call in both dumps by its first seven cells (the caller's file, name and line, the call's line, the
callee as written, the receiver and whether it is bare), and among calls equal in all of them by its place in the dump.
A call left without a pair then pairs, in the order of the dump, by the same cells but its receiver, which a change to
the extraction respells. The first line counts the calls of each side, those that pair, the respelled ones among them,
and those that one side alone holds, which are compared no further. Then each kind of pair prints its count and, per
move from the base's state to the tip's, the count of that move. The state of a call is the confidence it binds at, or
the reason it binds nothing for:
  gained      bound nothing in base and binds a definition in tip
  lost        bound a definition in base and binds nothing in tip
  moved       binds another definition, by its file, qualified name and line, in tip
  confidence  binds the same definition at another confidence
  reason      binds nothing in either, for another reason
  kept        binds the same definition at the same confidence, or nothing for the same reason
--sample N draws N calls of each of gained, lost and moved by the seed, every one when N is past them, and prints each
with its receiver in tip and what it binds on both sides; --root adds its source line.
"""

import argparse
import random
import sys
from collections import Counter, defaultdict, deque

from delta import CONTROLS, source_line, unescaped

SAMPLED = ("gained", "lost", "moved")
KINDS = (*SAMPLED, "confidence", "reason", "kept")
UNBOUND = "-"


def calls(path):
    """Each row of a `calls` dump as the cells that name the call, in one text, and the four that say what it binds."""
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            call, *binding = line.rstrip("\n").rsplit("\t", 4)
            if call.count("\t") != 6:
                sys.exit(f"{path}: a row without the 11 cells of a `calls` dump; pass two dumps of `--bin calls`")
            yield call, tuple(binding)


def without_receiver(call):
    cells = call.split("\t")
    return (*cells[:5], cells[6])


def paired(base, tip):
    """Each call, a base call without a pair as None, with its bindings in base and in tip, None on a side without it,
    and whether the two sides spell its receiver apart."""
    held, unmatched, respelled = defaultdict(deque), [], defaultdict(deque)
    for place, (call, binding) in enumerate(calls(base)):
        held[call].append((place, binding))
    for call, binding in calls(tip):
        if held.get(call):
            yield call, held[call].popleft()[1], binding, False
        else:
            unmatched.append((call, binding))
    for _, call, binding in sorted((place, call, binding) for call, left in held.items() for place, binding in left):
        respelled[without_receiver(call)].append(binding)
    for call, binding in unmatched:
        left = respelled[without_receiver(call)]
        if left:
            yield call, left.popleft(), binding, True
        else:
            yield call, None, binding, False
    for left in respelled.values():
        for binding in left:
            yield None, binding, None, False


def kind_of(before, after):
    if before == after:
        return "kept"
    bound_before, bound_after = before[2] != UNBOUND, after[2] != UNBOUND
    if bound_before != bound_after:
        return "gained" if bound_after else "lost"
    if not bound_after:
        return "reason"
    return "confidence" if before[:3] == after[:3] else "moved"


def bound(binding):
    path, name, line, state = binding
    return state if line == UNBOUND else f"{state} {name} @ {path}:{line}"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("base")
    parser.add_argument("tip")
    parser.add_argument("--sample", type=int, default=0)
    parser.add_argument("--seed", type=int, default=203)
    parser.add_argument("--root", help="the dumped tree, to print each sampled call's source line")
    args = parser.parse_args()
    if args.sample < 0:
        parser.error("--sample takes a count of 0 or more")

    alone, respelled, moves, pools = Counter(), 0, {kind: Counter() for kind in KINDS}, {kind: [] for kind in SAMPLED}
    for call, before, after, is_respelled in paired(args.base, args.tip):
        respelled += is_respelled
        if before is None or after is None:
            alone["tip" if before is None else "base"] += 1
            continue
        kind = kind_of(before, after)
        moves[kind][before[3], after[3]] += 1
        if kind in pools:
            pools[kind].append((call, before, after))
    pairs = sum(count.total() for count in moves.values())
    print(f"calls base={pairs + alone['base']} tip={pairs + alone['tip']} paired={pairs} "
          f"respelled={respelled} only_base={alone['base']} only_tip={alone['tip']}")
    for kind, count in moves.items():
        ranked = sorted(count.items(), key=lambda item: (-item[1], item[0]))
        listed = ", ".join(f"{before} -> {after}: {number}" for (before, after), number in ranked)
        print(f"{kind}={count.total()}" + (f" ({listed})" if listed and kind != "kept" else ""))
    if not args.sample:
        return
    for kind, pool in pools.items():
        drawn = random.Random(args.seed).sample(pool, min(args.sample, len(pool)))
        print(f"{kind} sample: {len(drawn)} of {len(pool)} calls, seed {args.seed}")
        for call, before, after in drawn:
            path, caller, _, line, callee, receiver, bare = call.split("\t")
            on = "" if bare == "true" else f" on {receiver}"
            text = f"{path}:{line} {caller} calls {callee}{on}: {bound(before)} -> {bound(after)}"
            print(unescaped(text).translate(CONTROLS))
            if args.root:
                print(f"    | {source_line(args.root, unescaped(path), int(line))}")


if __name__ == "__main__":
    main()
