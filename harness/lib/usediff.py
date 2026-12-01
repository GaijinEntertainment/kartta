#!/usr/bin/env -S python3 -I
"""Count and diff the raw use records two `extract` bins give for one language's files of a tree.

usage: harness symbols usediff <extract-bin-base> <extract-bin-head> <root> [--glob '*.lua'] [--sample N] [--seed S]

Prints the use records per side, the records added and removed (keyed by file, name, line, access, receiver), and a
sample of each with the source line. The bins are `dumpcache.py <rev> --bin extract --print-bin`.
"""

import argparse
import collections
import random
import re
import subprocess

USE = re.compile(
    r"UseRef \{\s*site_of: SymbolId\(\s*(\d+),?\s*\),\s*name: \"((?:[^\"\\]|\\.)*)\",\s*receiver: (\w+).*?,"
    r"\s*access: (\w+),\s*line: (\d+),",
    re.S,
)
HEADER = re.compile(r"^(\S.*) \((\w+)\):$", re.M)


def uses(binary, root, files):
    found = collections.Counter()
    for start in range(0, len(files), 200):
        out = subprocess.run(
            [binary, *files[start : start + 200]], cwd=root, capture_output=True, text=True, check=True
        ).stdout
        heads = list(HEADER.finditer(out))
        for i, head in enumerate(heads):
            end = heads[i + 1].start() if i + 1 < len(heads) else len(out)
            for use in USE.finditer(out, head.end(), end):
                found[(head.group(1), use.group(2), int(use.group(5)), use.group(4), use.group(3))] += 1
    return found


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("base")
    parser.add_argument("head")
    parser.add_argument("root")
    parser.add_argument("--glob", default="*.lua")
    parser.add_argument("--sample", type=int, default=30)
    parser.add_argument("--seed", type=int, default=1)
    args = parser.parse_args()
    listed = subprocess.run(
        ["rg", "--files", "-0", "-g", args.glob], cwd=args.root, capture_output=True, text=True, check=True
    ).stdout
    files = sorted(path for path in listed.split("\0") if path)
    base = uses(args.base, args.root, files)
    head = uses(args.head, args.root, files)
    added = head - base
    removed = base - head
    print(
        f"files={len(files)} base={sum(base.values())} head={sum(head.values())} "
        f"added={sum(added.values())} removed={sum(removed.values())} "
        f"files_changed={len({k[0] for k in added} | {k[0] for k in removed})}"
    )
    rng = random.Random(args.seed)
    texts = {}
    for label, pool in (("added", added), ("removed", removed)):
        keys = sorted(pool)
        named_function = 0
        for file, name, line, _, _ in keys:
            if file not in texts:
                with open(f"{args.root}/{file}", encoding="utf-8", errors="replace") as source:
                    texts[file] = source.read()
            pattern = rf"function\s+{re.escape(name)}\s*\(|\b{re.escape(name)}\s*=\s*function\b"
            if re.search(pattern, texts[file]):
                named_function += 1
                print(f"   names a function: {file}:{line} {name}")
        print(f"-- {label}: {named_function} of {len(keys)} name a function the same file writes as the name")
        picked = sorted(rng.sample(keys, min(args.sample, len(keys))))
        print(f"-- {label} sample {len(picked)} of {len(keys)}")
        for file, name, line, access, receiver in picked:
            with open(f"{args.root}/{file}", encoding="utf-8", errors="replace") as source:
                text = source.read().splitlines()
            print(f"{file}:{line} {name} {access} {receiver}\n      | {text[line - 1].strip()[:150]}")


if __name__ == "__main__":
    main()
