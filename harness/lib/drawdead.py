#!/usr/bin/env -S python3 -I
"""One random sample of the definitions listdead.py listed, of one kind over several trees, each with its evidence.

usage: harness unused draw <kind> <out.txt> <list.tsv>=<tree>... [--sample 30 --seed 1 --skip-path REGEX --hits 8 --glob G...]

A sample row prints the definition's source line and every word match of its bare name in the tree (at most --hits,
then the count), the definition's own line left out, so that each can be read against the source. The whole pool is
pooled over the trees, so a tree weighs what it lists. Each tree's pool prints first.
"""

import argparse
import random
import re
import subprocess
from pathlib import Path


def source(tree, path, line, around=1):
    try:
        lines = Path(tree, path).read_text(errors="replace").splitlines()
    except OSError:
        return ["<unreadable>"]
    return [f"{index + 1}: {lines[index][:160]}" for index in range(max(0, line - 1 - around),
                                                                     min(len(lines), line + around))]


def hits(tree, path, line, name, globs, limit):
    command = ["rg", "-n", "--no-heading", "-w", "-F", "--max-columns", "160", "--max-columns-preview", name]
    for glob in globs:
        command += ["-g", glob]
    done = subprocess.run(command + ["."], cwd=tree, capture_output=True, text=True, errors="replace", check=False)
    found = []
    for row in done.stdout.splitlines():
        row = row.removeprefix("./")
        if not row.startswith(f"{path}:{line}:"):
            found.append(row)
    same = [row for row in found if row.startswith(f"{path}:")]
    other = [row for row in found if not row.startswith(f"{path}:")]
    return len(same), len(other), (same[:limit] + other[:limit])[:limit]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("kind")
    parser.add_argument("out")
    parser.add_argument("lists", nargs="+")
    parser.add_argument("--sample", type=int, default=30)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--skip-path")
    parser.add_argument("--hits", type=int, default=8)
    parser.add_argument("--glob", action="append", default=[])
    args = parser.parse_args()
    pool = []
    for pair in args.lists:
        listed, tree = pair.split("=", 1)
        rows = 0
        for row in Path(listed).read_text().splitlines():
            if row.startswith("#"):
                continue
            kind, qn, path, line, name, elsewhere = row.split("\t")
            if kind != args.kind or (args.skip_path and re.search(args.skip_path, path)):
                continue
            pool.append((tree, kind, qn, path, int(line), name, elsewhere))
            rows += 1
        print(f"{rows} {tree}")
    print(f"pool {len(pool)}")
    drawn = random.Random(args.seed).sample(pool, min(args.sample, len(pool)))
    with open(args.out, "w") as out:
        for index, (tree, kind, qn, path, line, name, elsewhere) in enumerate(drawn, 1):
            same, other, rows = hits(tree, path, line, name, args.glob, args.hits)
            out.write(f"=== {index} {Path(tree).name} {kind} {qn} {path}:{line} elsewhere={elsewhere}\n")
            out.write("\n".join(source(tree, path, line)) + "\n")
            out.write(f"-- matches same-file={same} other-files={other}\n")
            out.write("\n".join(rows) + "\n")
    print(f"wrote {len(drawn)} to {args.out}")


main()
