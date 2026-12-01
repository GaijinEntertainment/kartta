#!/usr/bin/env python3 -I
"""The symbols whose signature differs between two `extract` bins, in the files an `extracts.py --list` run names.

usage: harness symbols extracts <base.tsv> <head.tsv> --field symbols --list |
       sigdiff.py <extract-bin-base> <extract-bin-head> <root> [--sample N --seed S --list]

`symfield.py --field signature` reads only the first line of a field's `Debug` text, which is `Some(` for every
signature, so it sees no move. This reads the whole `Some("...")` value. Prints per language the symbols whose
signature moved, then a sample (or every one with --list): file:line, qualified name, base and head signatures.
A signature whose head is the base with characters removed, in order, is tallied `cut` (a dropped comment, return
clause or bound alike: read the sample to tell them apart); any other move `other`.
"""

import argparse
import ast
import collections
import random
import re
import subprocess
import sys

CHANGED = re.compile(r"^(?P<lang>\S+)\s+(?P<path>.+?)\s+fields:")
HEADER = re.compile(r"^(?P<path>\S.*) \((?P<lang>[^)]+)\):$", re.M)
SYMBOL = re.compile(
    r"qualified_name: (?P<q>\"(?:[^\"\\]|\\.)*\"),.*?\n\s+line: (?P<l>\d+),.*?\n\s+signature: "
    r"(?:None|Some\(\n\s+(?P<v>\"(?:[^\"\\]|\\.)*\"),\n\s+\))",
    re.S,
)
BATCH = 200


def extract(binary, root, paths):
    """Per path, {(qualified name, line): signature or None}."""
    found = {}
    for start in range(0, len(paths), BATCH):
        out = subprocess.run(
            [binary, *paths[start : start + BATCH]], cwd=root, capture_output=True, text=True, check=True
        ).stdout
        heads = list(HEADER.finditer(out))
        for at, head in enumerate(heads):
            end = heads[at + 1].start() if at + 1 < len(heads) else len(out)
            body = out[head.end() : end]
            found[head["path"]] = {
                (literal(m["q"]), int(m["l"])): (literal(m["v"]) if m["v"] else None)
                for m in SYMBOL.finditer(body)
            }
    return found


def literal(text):
    """A Rust `Debug` string literal as text, its `\\u{...}` escapes in Python's spelling."""
    return ast.literal_eval(RUST_ESCAPE.sub(lambda m: "\\U%08x" % int(m[1], 16), text))


RUST_ESCAPE = re.compile(r"(?<!\\)\\u\{([0-9a-f]+)\}")


def cut(base, head):
    """Whether `head` is `base` with some characters removed, keeping order: a cut and not a rewrite."""
    if base is None or head is None or len(head) >= len(base):
        return False
    it = iter(base)
    return all(char in it for char in head)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("base_bin")
    parser.add_argument("head_bin")
    parser.add_argument("root")
    parser.add_argument("--sample", type=int, default=30)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--list", action="store_true")
    args = parser.parse_args()

    langs = {}
    for line in sys.stdin:
        m = CHANGED.match(line)
        if m:
            langs[m["path"]] = m["lang"]
    paths = sorted(langs)
    base = extract(args.base_bin, args.root, paths)
    head = extract(args.head_bin, args.root, paths)

    moved = []
    tally = collections.Counter()
    other_keys = 0
    for path in paths:
        b, h = base.get(path, {}), head.get(path, {})
        other_keys += len(set(b) ^ set(h))
        for key in sorted(set(b) & set(h), key=lambda k: (k[1], k[0])):
            if b[key] != h[key]:
                kind = "cut" if cut(b[key], h[key]) else "other"
                tally[(langs[path], kind)] += 1
                moved.append((path, key, b[key], h[key], kind))

    for (lang, kind), count in sorted(tally.items()):
        print(f"{lang}\t{kind}\t{count}")
    print(f"moved={len(moved)} added-or-removed={other_keys} files={len(paths)}")
    shown = moved if args.list else random.Random(args.seed).sample(moved, min(args.sample, len(moved)))
    for path, (qn, line), b, h, kind in shown:
        print(f"--- {path}:{line} {qn} [{kind}]\n  base: {b!r}\n  head: {h!r}")


if __name__ == "__main__":
    main()
