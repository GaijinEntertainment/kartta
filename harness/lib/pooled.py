#!/usr/bin/env -S python3 -I
"""One random sample drawn over the added, removed or moved pairs of several trees at once, so a precision figure
covers each tree in proportion to the pairs it moves.

usage: harness edges pooled <base.tsv>=<head.tsv>[@<root>]... [--show added|removed|moved] [--sample N=30] [--seed S]
           [--tier T[,T...]|T+] [--from-tier T[,T...]|T+] [--target REGEX] [--exclude-path REGEX]... [--source REGEX]
           [--target-decl REGEX] [--owners N] [--out FILE] [--verdicts FILE] [--context BIN]
       harness dump many ... <base-side>=<rev> <head-side>=<rev> -- <tree>...
           | rg '^(base-side|head-side|SKIPPED)\t' | harness edges pooled --from - ...

Each argument pairs two `edges` or `sites` dumps of one tree, with the tree's root after `@` to print each sampled
pair's source line. Prints the added, removed and moved pools of each tree and of all of them, each through the same
filters, then N pairs drawn from the union of the --show pools, each tagged
with its tree and, as delta.py prints it, what its line binds on the other side. --from reads the pairs from the lines
of a dump many run, a file or `-`, the first side named being the base, and counts its `SKIPPED` rows, the trees
`--skip-same-extracts` dumped no pair for, as `skipped_trees`. --target keeps the pairs whose target's qualified
name matches (on an `includes` dump, the included file's path), for a pool one target dominates; --tier keeps the pairs
at a confidence of the side the pool reads, the base for removed pairs and the head otherwise, and --from-tier those at
a base confidence, as the pairs a demotion moved from one tier, each a set of confidences, `95,90`, or a floor, `85+`;
--exclude-path, repeatable, drops the pairs whose caller's file matches any of its patterns; --source keeps those
whose source line matches, for a rare shape, which needs each tree's root, and --target-decl those whose target's
declaration line matches, as an enum or an extension method, which reads the line in the same root. --owners N
prints the --show pool's N most-bound target owners. --sample 0 prints the counts alone. --verdicts carries the
verdicts of earlier classified lines, each a sampled line of this script or of delta.py with ` => <verdict>` at its end,
to the sampled pairs they name: the same tree, where the line carries one, the same kind, which its tail shows (an
added, removed or renamed line of `delta --brief` names none and carries nothing), and the same caller, site, access,
target and target file, whatever the confidence and the target's line. A carried verdict ends the sampled line in the
same form, so the output, once classified, is the next run's verdicts file. --context BIN, which needs each tree's root,
prints under each sampled pair what the `extract` bin BIN reads of its call and its target, as delta.py's --context
does, running the bin per tree on 200 of the tree's sampled files at a time.
"""

import argparse
import collections
import random
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from delta import by_site, context, extracted, fmt, load, pair_line, targets  # noqa: E402 -- a sibling script


def tiers(spec):
    """The confidences a `--tier` spec keeps, `T[,T...]` or the floor `T+`, as a test of one confidence."""
    if spec.endswith("+"):
        floor = int(spec[:-1])
        return lambda confidence: confidence >= floor
    return {int(tier) for tier in spec.split(",")}.__contains__


def whose_line_matches(items, root, place, pattern):
    """The items whose line in the tree at `root` matches `pattern`, `place(item)` naming the line as `(path, number)`,
    and the count of items whose file or line cannot be read, which are dropped. The items keep their order. Each file
    is read once, up to the last line asked of it, and the whole stripped line is searched."""
    placed = [(item, place(item)) for item in items]
    by_path = collections.defaultdict(set)
    for _, (path, number) in placed:
        by_path[path].add(number)
    read = {}
    for path, wanted in by_path.items():
        try:
            with open(f"{root}/{path}", encoding="utf-8", errors="replace") as handle:
                for number, text in enumerate(handle, 1):
                    if number in wanted:
                        read[path, number] = bool(pattern.search(text.strip()))
                        wanted.discard(number)
                        if not wanted:
                            break
        except OSError:
            pass
    return [item for item, at in placed if read.get(at)], sum(at not in read for _, at in placed)


SAMPLED = re.compile(
    r"^(?:\[(?P<tree>.+?)\] )?\s*\d+ (?P<file>.+?):(?P<line>\d+) (?P<caller>.+?)"
    r" -> (?P<called>.+?) @ (?P<at>.+?):\d+(?P<tail>(?:  .*)?)$"
)
KIND_MARKS = (("  was:", "added"), ("  now:", "removed"), ("  (was ", "moved"))


def sampled_pair(text):
    """The tree, kind and pair a sampled line names, the tree and kind None where the line does not carry them."""
    found = SAMPLED.match(text)
    if not found:
        return None
    kind = next((kind for mark, kind in KIND_MARKS if found["tail"].startswith(mark)), None)
    pair = (found["file"], found["line"], found["caller"], found["called"], found["at"])
    return found["tree"], kind, pair


def earlier_verdicts(path):
    """The verdict of each classified line of a file, by the tree, kind and pair `sampled_pair` reads."""
    verdicts = {}
    with open(path, encoding="utf-8") as lines:
        for line in lines:
            text, separator, verdict = line.rstrip("\n").rpartition(" => ")
            verdict = verdict.strip()
            named = sampled_pair(text) if separator and verdict else None
            if named and named[1]:
                verdicts[named] = verdict
    return verdicts


def listed_pairs(listing):
    """The `<base>=<head>@<root>` pairs of a dump many listing, whose lines are tab-separated `<side> <tree> <dump>`,
    and the number of its `SKIPPED` rows, the trees `--skip-same-extracts` dumped no pair for."""
    sides, trees, skipped = [], {}, 0
    with (sys.stdin if listing == "-" else open(listing, encoding="utf-8")) as lines:
        for line in lines:
            words = line.rstrip("\n").split("\t")
            if words[0] == "SKIPPED" and len(words) == 4:
                skipped += 1
            if len(words) != 3:
                continue
            side, tree, dump = words
            if side not in sides:
                sides.append(side)
            trees.setdefault(tree, {})[side] = dump
    return [f"{dumps[sides[0]]}={dumps[sides[1]]}@{tree}" for tree, dumps in trees.items()], skipped


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("pairs", nargs="*", metavar="BASE=HEAD[@ROOT]")
    parser.add_argument("--from", dest="listing", metavar="FILE", help="the lines of a dump many run, or - for stdin")
    parser.add_argument("--show", default="added", choices=["added", "removed", "moved"])
    parser.add_argument("--sample", type=int, default=30)
    parser.add_argument("--seed", type=int, default=203)
    parser.add_argument("--tier", type=tiers, metavar="T[,T...]|T+",
                        help="keep only the pairs at these confidences on the sampled side")
    parser.add_argument("--from-tier", type=tiers, metavar="T[,T...]|T+",
                        help="keep only the pairs the base holds at these confidences")
    parser.add_argument("--target", metavar="REGEX",
                        help="keep only the pairs whose target's qualified name, or included path, matches")
    parser.add_argument("--exclude-path", action="append", default=[], metavar="REGEX",
                        help="drop the pairs whose caller's file matches; repeatable")
    parser.add_argument("--source", metavar="REGEX", help="keep only the pairs whose source line matches")
    parser.add_argument("--target-decl", metavar="REGEX",
                        help="keep only the pairs whose target's declaration line in the root matches")
    parser.add_argument("--owners", type=int, default=0, metavar="N", help="print the N most-bound target owners")
    parser.add_argument("--out", metavar="FILE", help="also write the sampled pairs to FILE, to classify and keep")
    parser.add_argument("--verdicts", metavar="FILE", help="carry the verdicts of earlier classified lines in FILE")
    parser.add_argument("--context", metavar="BIN",
                        help="print what the extract bin BIN reads of each sampled pair's call and target")
    args = parser.parse_args()
    target = re.compile(args.target) if args.target else None
    written = re.compile(args.source) if args.source is not None else None
    declared = re.compile(args.target_decl) if args.target_decl is not None else None
    excluded = [re.compile(pattern) for pattern in args.exclude_path]
    listed, skipped = listed_pairs(args.listing) if args.listing else ([], 0)
    pairs = args.pairs + listed
    if not pairs and skipped:
        print(f"no pairs: --from lists {skipped} SKIPPED trees and no dumps, each skipped by dump many "
              "--skip-same-extracts because its sides' extracts dumps are equal")
        return
    if not pairs:
        parser.error("no pairs: pass BASE=HEAD arguments or --from")

    pool, totals = [], {"added": 0, "removed": 0, "moved": 0}
    for pair in pairs:
        dumps, _, root = pair.partition("@")
        base_path, separator, head_path = dumps.partition("=")
        if not separator:
            parser.error(f"not a BASE=HEAD pair: {pair}")
        if args.context and not root:
            parser.error(f"--context needs a root: {pair}")
        base, head = load(base_path), load(head_path)
        added, moved = [], []
        for key, (confidence, _) in head.items():
            if key not in base:
                added.append(key)
            elif base[key][0] != confidence:
                moved.append(key)
        counts, unread = {}, 0
        for kind, keys in (("added", added), ("removed", [key for key in base if key not in head]), ("moved", moved)):
            source = base if kind == "removed" else head
            if args.tier is not None:
                keys = [key for key in keys if args.tier(source[key][0])]
            if args.from_tier is not None:
                keys = [key for key in keys if key in base and args.from_tier(base[key][0])]
            if target:
                keys = [key for key in keys if target.search(key[3] if key[1] == "includes" else key[4])]
            if excluded:
                keys = [key for key in keys if not any(pattern.search(key[0]) for pattern in excluded)]
            if written:
                if not root:
                    parser.error(f"--source needs a root: {pair}")
                lines = {key: pair_line(root, key, 0) for key in keys if key[1] == "includes"}
                unread += sum(text == "?" for text in lines.values())
                included = [key for key, text in lines.items() if text != "?" and written.search(text)]
                called = [key for key in keys if key[1] != "includes"]
                matched, missed = whose_line_matches(called, root, lambda key: (key[0], source[key][1]), written)
                keys, unread = included + matched, unread + missed
            if declared:
                if not root:
                    parser.error(f"--target-decl needs a root: {pair}")
                declarations = [key for key in keys if key[1] != "includes"]
                keys, missed = whose_line_matches(declarations, root, lambda key: (key[3], int(key[5])), declared)
                unread += missed
            counts[kind] = len(keys)
            totals[kind] += len(keys)
            if kind == args.show:
                shown = keys
        del added, moved
        source = base if args.show == "removed" else head
        other = {"added": lambda: by_site(base), "removed": lambda: by_site(head)}.get(args.show, dict)()
        tree = Path(root).name if root else Path(head_path).stem
        print(f"{tree}: " + " ".join(f"{kind}={count}" for kind, count in counts.items())
              + (f" unread={unread}" if unread else ""))
        pool.extend((tree, key, source, base, other, root) for key in sorted(shown))
    print("all: " + " ".join(f"{kind}={count}" for kind, count in totals.items())
          + (f" skipped_trees={skipped}" if skipped else ""))
    owners = collections.Counter(re.sub(r"(::|\.|#)[^.:#]*$", "", entry[1][4]) for entry in pool)
    for owner, count in owners.most_common(args.owners):
        print(f"{count:>7} {owner}")

    verdicts = earlier_verdicts(args.verdicts) if args.verdicts else {}
    sampled, carried = [], 0
    picked = random.Random(args.seed).sample(pool, min(args.sample, len(pool)))
    rows = {}
    if args.context:
        files = collections.defaultdict(list)
        for _, key, _, _, _, root in picked:
            if key[1] != "includes":
                files[root] += (key[0], key[3])
        rows = {root: extracted(args.context, root, paths) for root, paths in sorted(files.items())}
    for tree, key, source, base, other, root in picked:
        confidence, line = source[key]
        if args.show == "moved":
            extra = f"  (was {base[key][0]})"
        else:
            there = other.get((key[0], line), [])
            label = "now" if args.show == "removed" else "was"
            extra = f"  {label}: {targets(there)}"
        text = f"[{tree}] {fmt(key, confidence, line)}{extra}"
        if verdicts:
            pair = (key[0], str(line), key[1], f"{key[7]} {key[4]}" if len(key) == 8 else key[4], key[3])
            nearest = ((tree, args.show, pair), (None, args.show, pair))
            verdict = next((verdicts[named] for named in nearest if named in verdicts), None)
            if verdict is not None:
                text, carried = f"{text} => {verdict}", carried + 1
        sampled.append(text)
        if root:
            sampled.append(f"      | {pair_line(root, key, line)}")
        if args.context:
            sampled.extend(f"      > {said}" for said in context(rows.get(root, {}), key, line))
    if args.verdicts and args.sample:
        print(f"verdicts carried: {carried} of {min(args.sample, len(pool))}")
    print("\n".join(sampled))
    if args.out:
        Path(args.out).write_text("\n".join(sampled) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
