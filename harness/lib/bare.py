#!/usr/bin/env python3
"""bare.py <base.tsv> <head.tsv> <root> [--sample N --seed S --bundle-only]

Splits an edges delta by the pair with owners stripped from both ends (file, bare caller, bare callee). A pair whose
bare form stands on both sides is an owner move (`rehomed`); the rest are real gains and losses. Then, per sampled pair,
finds the caller's class and method in the source by balanced braces and prints what the method spells around the
callee's name, so a pair on a one-line bundle can be read by eye.
"""
import random
import re
import sys


def rows(path):
    with open(path, newline="") as handle:
        return [line.rstrip("\n").split("\t") for line in handle]


def bare(name):
    return name.rsplit(".", 1)[-1]


def balanced(text, start):
    depth = 0
    at = start
    quote = None
    while at < len(text):
        char = text[at]
        if quote:
            if char == "\\":
                at += 1
            elif char == quote:
                quote = None
        elif char in "\"'`":
            quote = char
        elif char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
            if depth == 0:
                return at + 1
        at += 1
    return len(text)


def class_bodies(text, owner):
    pattern = r"(?:[\w$.]\.|\b)" + re.escape(owner) + r"\s*(?:=|:)\s*class\b|\bclass\s+" + re.escape(owner) + r"\b"
    for match in re.finditer(pattern, text):
        brace = text.find("{", match.end())
        if brace >= 0:
            yield match.start(), text[brace : balanced(text, brace)]


def method_bodies(body, method):
    head = r"(?:^|[{};,\s])(?:static\s+|async\s+|get\s+|set\s+)*"
    for match in re.finditer(head + re.escape(method) + r"\s*(?::\s*function[^(]*)?\(", body):
        brace = body.find("{", match.end())
        if brace >= 0:
            yield body[brace : balanced(body, brace)]


def show(text, caller, callee):
    owner, _, method = caller.rpartition(".")
    name = bare(callee)
    spelled = re.compile(r"[\w$.\]\)]*\b" + re.escape(name) + r"\s*\(")
    scopes = []
    if owner:
        for _, body in class_bodies(text, owner):
            scopes.extend(method_bodies(body, method))
    else:
        scopes.extend(method_bodies(text, method))
    found = []
    for scope in scopes:
        found.extend(hit.group(0) for hit in spelled.finditer(scope))
    return len(scopes), sorted(set(found))[:6]


def main():
    args = sys.argv[1:]
    base, head, root = args[:3]
    count = int(args[args.index("--sample") + 1]) if "--sample" in args else 0
    seed = int(args[args.index("--seed") + 1]) if "--seed" in args else 665
    full = lambda row: (row[0], row[1], row[3], row[4])
    plain = lambda row: (row[0], bare(row[1]), row[3], bare(row[4]))
    old, new = rows(base), rows(head)
    old_full, new_full = {full(row) for row in old}, {full(row) for row in new}
    old_plain, new_plain = {plain(row) for row in old}, {plain(row) for row in new}
    added = [row for row in new if full(row) not in old_full]
    removed = [row for row in old if full(row) not in new_full]
    pools = {
        "added-rehomed": [row for row in added if plain(row) in old_plain],
        "added-new": [row for row in added if plain(row) not in old_plain],
        "removed-rehomed": [row for row in removed if plain(row) in new_plain],
        "removed-gone": [row for row in removed if plain(row) not in new_plain],
    }
    def callers(row):
        return "bundle" if re.search(r"\.min\.|/vendor/|kokoro\.web", row[0]) else "hand"
    for name, pool in pools.items():
        hand = [row for row in pool if callers(row) == "hand"]
        print(f"{name}={len(pool)} hand-written-caller={len(hand)}")
    random.seed(seed)
    for name, pool in pools.items():
        chosen = random.sample(pool, min(count, len(pool)))
        print(f"== {name} sample {len(chosen)}")
        for row in chosen:
            try:
                with open(f"{root}/{row[0]}", encoding="utf-8", errors="replace") as handle:
                    text = handle.read()
            except OSError:
                text = ""
            scopes, spelled = show(text, row[1], row[4])
            tag = row[0].rsplit("/", 1)[-1]
            print(f"{row[6]} {tag} {row[1]} -> {row[4]} @{row[3].rsplit('/', 1)[-1]}:{row[5]} scopes={scopes} {spelled}")


if __name__ == "__main__":
    main()
