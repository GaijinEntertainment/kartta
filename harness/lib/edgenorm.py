#!/usr/bin/env -S python3 -I
"""An `edges` delta with the lines that only moved set aside.

usage: harness edges edgenorm <base.tsv> <head.tsv> [--root TREE] [--show CLASS] [--sample N] [--seed S] [--out PATH]

`delta.py` and `rehomed.py` key a pair on the caller's and callee's start lines, so a change that moves where a symbol
starts reads as every call of it removed and added. Here a pair is (caller file, caller, site line, callee file,
callee), so a line that moved is no difference, and each site's sides split as:
- caller-renamed: the same callee from the same site under another caller name, a symbol that gained an owner;
- callee-renamed: a callee in the same file at the same definition line under another name;
- relinked: the same callee name in another file;
- rebound: another callee name at that site;
- new-site, gone-site: a pair with no counterpart at its site.
Prints the base and head pair counts, the class sizes and the tier moves on the pairs both sides hold.
"""
import argparse
import collections
import csv
import random
import sys

csv.field_size_limit(10**7)


def load(path):
    rows = {}
    with open(path, newline="", errors="replace") as source:
        for row in csv.reader(source, delimiter="\t", quoting=csv.QUOTE_NONE):
            if len(row) >= 8:
                rows[(row[0], row[1], row[7], row[3], row[4])] = row
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("base")
    parser.add_argument("head")
    parser.add_argument("--root")
    parser.add_argument("--show")
    parser.add_argument("--sample", type=int, default=30)
    parser.add_argument("--seed", type=int, default=7)
    parser.add_argument("--out")
    args = parser.parse_args()
    base, head = load(args.base), load(args.head)
    gone = collections.defaultdict(list)
    new = collections.defaultdict(list)
    for key in base.keys() - head.keys():
        gone[(key[0], key[2])].append(key)
    for key in head.keys() - base.keys():
        new[(key[0], key[2])].append(key)
    classes = collections.defaultdict(list)
    for site in gone.keys() | new.keys():
        olds, news = list(gone.get(site, [])), list(new.get(site, []))
        for test, name in (
            (lambda a, b: a[3] == b[3] and a[4] == b[4], "caller-renamed"),
            (lambda a, b: a[3] == b[3] and base[a][5] == head[b][5], "callee-renamed"),
            (lambda a, b: a[4] == b[4], "relinked"),
        ):
            for old in list(olds):
                match = next((one for one in news if test(old, one)), None)
                if match:
                    classes[name].append((old, match))
                    olds.remove(old)
                    news.remove(match)
        while olds and news:
            classes["rebound"].append((olds.pop(), news.pop()))
        classes["gone-site"].extend((old, None) for old in olds)
        classes["new-site"].extend((None, one) for one in news)
    tiers = collections.Counter()
    for key in base.keys() & head.keys():
        if base[key][6] != head[key][6]:
            tiers[(int(base[key][6]), int(head[key][6]))] += 1
    print("pairs base", len(base), "head", len(head), "both", len(base.keys() & head.keys()))
    for name in ("new-site", "gone-site", "rebound", "relinked", "caller-renamed", "callee-renamed"):
        print(f"{name}: {len(classes[name])}")
    print("tier moved on held pairs", sum(tiers.values()), tiers.most_common(8))
    gone_conf = collections.Counter(int(base[pair[0]][6]) for pair in classes["gone-site"])
    new_conf = collections.Counter(int(head[pair[1]][6]) for pair in classes["new-site"])
    print("new-site by tier", sorted(new_conf.items(), reverse=True))
    print("gone-site by tier", sorted(gone_conf.items(), reverse=True))
    if not args.show:
        return
    pool = sorted(classes[args.show], key=str)
    random.seed(args.seed)
    text = []
    for old, one in random.sample(pool, min(args.sample, len(pool))):
        key = old or one
        line = ""
        if args.root:
            try:
                with open(f"{args.root}/{key[0]}", errors="replace") as source:
                    line = source.read().split("\n")[int(key[2]) - 1].strip()[:150]
            except (OSError, IndexError, ValueError):
                pass
        row_old = base.get(old) if old else None
        row_new = head.get(one) if one else None
        was = f"{row_old[3]}:{row_old[5]} {row_old[4]} @{row_old[6]}" if row_old else "-"
        now = f"{row_new[3]}:{row_new[5]} {row_new[4]} @{row_new[6]}" if row_new else "-"
        text.append(f"{key[0]}:{key[2]} {key[1]}\n  was {was}\n  now {now}\n  | {line}")
    output = "\n".join(text) + "\n"
    if args.out:
        with open(args.out, "w", encoding="utf-8") as sink:
            sink.write(output)
    else:
        sys.stdout.write(output)


if __name__ == "__main__":
    main()
