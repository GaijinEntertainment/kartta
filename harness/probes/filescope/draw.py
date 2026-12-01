#!/usr/bin/env python3 -I
"""Draw file-scope listings from `filescope` census dumps, pooled by row count, and show each with its source.

usage: draw.py <n> <seed> <filter: all|noncall|member|free> <tree>=<census.tsv>=<root>...
Each draw prints the definition's line, then every line of the user file that spells the name as a word, at most 8.
"""
import random
import re
import sys
from pathlib import Path


def main() -> None:
    n, seed, kind = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
    rows = []
    for arg in sys.argv[4:]:
        tree, census, root = arg.split("=")
        for line in Path(census).read_text().splitlines():
            cols = line.split("\t")
            if kind == "noncall" and cols[2] != "false":
                continue
            if kind == "member" and cols[3] != "true":
                continue
            if kind == "free" and cols[3] != "false":
                continue
            rows.append((tree, root, cols))
    print(f"pool={len(rows)}")
    for at, (tree, root, cols) in enumerate(random.Random(seed).sample(rows, min(n, len(rows))), 1):
        graph, kind_, target, member, def_file, qn, def_line, user, confidence = cols
        name = re.split(r"::|\.|#", qn)[-1]
        print(f"\n#{at} {tree} {graph} {kind_} target={target} member={member} {def_file}:{def_line} {qn} "
              f"-> {user} @{confidence}")
        try:
            lines = Path(root, def_file).read_text(errors="replace").splitlines()
            print(f"  def: {lines[int(def_line) - 1].strip()[:160]}")
            text = Path(root, user).read_text(errors="replace").splitlines()
        except (OSError, IndexError) as error:
            print(f"  unreadable: {error}")
            continue
        word = re.compile(rf"(?<![\w$]){re.escape(name)}(?![\w$])")
        hits = [(i, t) for i, t in enumerate(text, 1) if word.search(t)]
        print(f"  {len(hits)} lines spell {name}")
        for i, t in hits[:8]:
            print(f"  {i}: {t.rstrip()[:160]}")


main()
