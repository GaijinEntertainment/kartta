#!/usr/bin/env python3 -I
"""Draw a seeded sample per language from outside.rs census files, with source lines to judge each listing.

usage: draw.py <n> <seed> <tree>=<census.tsv>=<root>... [--family F] [--counts]

A listing is one (ask, implementor) pair, kept once. Each sampled pair prints the implementor's line and the lines of
the writing file that hold the written parent, at most three.
"""

import random
import sys
from collections import defaultdict
from pathlib import Path


def main() -> None:
    args = sys.argv[1:]
    family_only = None
    counts_only = "--counts" in args
    args = [a for a in args if a != "--counts"]
    if "--family" in args:
        at = args.index("--family")
        family_only = args[at + 1]
        del args[at : at + 2]
    n, seed, trees = int(args[0]), int(args[1]), args[2:]
    pools = defaultdict(dict)
    for spec in trees:
        name, census, root = spec.split("=", 2)
        for line in Path(census).read_text().splitlines():
            ask, form, family, file, qn, impl_line, written, writing = line.split("\t")[:8]
            key = (name, ask, family, file, qn, impl_line)
            pools[family].setdefault(key, (root, written, writing, form))
    for family in sorted(pools):
        pool = pools[family]
        asks = {key[1] for key in pool}
        print(f"== {family}: listings={len(pool)} asks={len(asks)}")
        if counts_only or (family_only and family != family_only):
            continue
        keys = sorted(pool)
        random.Random(seed).shuffle(keys)
        for key in keys[:n]:
            name, ask, _, file, qn, impl_line = key
            root, written, writing, form = pool[key]
            print(f"-- [{name}] ask={ask} ({form}) -> {qn} @ {file}:{impl_line} written={written!r} in {writing}")
            source = Path(root, file)
            try:
                lines = source.read_text(errors="replace").splitlines()
                print(f"   impl: {lines[int(impl_line) - 1].strip()[:200]}")
            except (OSError, IndexError) as error:
                print(f"   impl: <{error}>")
            try:
                text_lines = Path(root, writing).read_text(errors="replace").splitlines()
                held = [(i + 1, text.strip()) for i, text in enumerate(text_lines) if written in text]
                if not held:
                    last = written.replace("::", ".").split(".")[-1].split("\\")[-1]
                    held = [(i + 1, text.strip()) for i, text in enumerate(text_lines) if last in text]
                for number, text in held[:3]:
                    print(f"   {writing}:{number}: {text[:200]}")
            except OSError as error:
                print(f"   writing: <{error}>")


if __name__ == "__main__":
    main()
