#!/usr/bin/env -S python3 -I
"""Compare two `extracts` dumps: which files' extractions changed, per language and per field; sample the files.

usage: harness symbols extracts <base.tsv> <head.tsv> [--field F] [--sample N | --list] [--seed S]

A change meant to move one field shows only that field's column changing, in the files it should; every other field
and every other file stays the same. --field limits the sample to files whose F changed; --list prints every such file
in path order instead of a sample.
"""

import argparse
import random
from collections import Counter


def load(path):
    files = {}
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            parts = line.rstrip("\n").split("\t")
            if len(parts) != 4:
                continue
            fields = dict(pair.split("=", 1) for pair in parts[3].split(",") if "=" in pair)
            files[parts[0]] = (parts[1], parts[2], fields)
    return files


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("base")
    parser.add_argument("head")
    parser.add_argument("--field")
    sampling = parser.add_mutually_exclusive_group()
    sampling.add_argument("--sample", type=int, default=0)
    sampling.add_argument("--list", action="store_true")
    parser.add_argument("--seed", type=int, default=203)
    args = parser.parse_args()

    base, head = load(args.base), load(args.head)
    only_base, only_head = sorted(set(base) - set(head)), sorted(set(head) - set(base))
    changed, by_language, by_field = {}, Counter(), Counter()
    for path in sorted(set(base) & set(head)):
        (language, whole, fields), (_, head_whole, head_fields) = base[path], head[path]
        if whole == head_whole:
            continue
        moved = sorted(name for name in set(fields) | set(head_fields) if fields.get(name) != head_fields.get(name))
        changed[path] = moved
        by_language[language] += 1
        by_field.update(moved)
    print(f"base={len(base)} head={len(head)} changed={len(changed)} only-base={len(only_base)} "
          f"only-head={len(only_head)}")
    print("changed by language", sorted(by_language.items(), key=lambda item: -item[1]))
    print("changed by field", sorted(by_field.items(), key=lambda item: -item[1]))
    for path in only_base[:5] + only_head[:5]:
        print(f"one side only: {path}")
    if args.sample or args.list:
        pool = sorted(path for path, moved in changed.items() if args.field is None or args.field in moved)
        shown = pool if args.list else random.Random(args.seed).sample(pool, min(args.sample, len(pool)))
        for path in shown:
            print(f"{base[path][0]:8} {path}  fields: {','.join(changed[path])}")


if __name__ == "__main__":
    main()
