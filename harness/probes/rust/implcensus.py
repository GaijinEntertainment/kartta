#!/usr/bin/env python3 -I
"""Rust trait impls of a tree by what kartta's implementors dump does with them, read by text.

usage: implcensus.py <tree-root> <implementors.tsv> [--list CLASS] [--cap N]

One impl head per line of source: a head that spans lines is missed, a floor. Classes:
  own              the file declares a type of the target's last name (a parent, not this unit's shape)
  primitive        the target is a primitive
  param            the target is a type parameter of the impl
  no-type          no file of the tree declares a type of the target's last name
  no-trait         no file of the tree declares a trait of the trait's last name
  listed           the dump holds the (type, trait) pair by last names
  missed           both names lie in the tree and the dump does not hold the pair
"""
import collections
import pathlib
import random
import re
import sys

HEAD = re.compile(
    r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:unsafe\s+)?impl\b(?P<gen><[^{]*?>)?\s+(?P<tr>!?(?:::)?[A-Za-z_][\w:]*)"
    r"(?:<.*>)?\s+for\s+(?P<ty>[^{]+?)\s*(?:where\b.*|\{.*|;)?$"
)
DECL = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:unsafe\s+)?(struct|enum|union|type|trait)\s+([A-Za-z_]\w*)", re.M)
PRIMS = set("u8 u16 u32 u64 u128 usize i8 i16 i32 i64 i128 isize f32 f64 bool char str".split())


def base(ty):
    ty = ty.strip()
    while True:
        new = re.sub(r"^(&\s*('\w+\s+)?(mut\s+)?|\*(const|mut)\s+)", "", ty).strip()
        if new.startswith("[") and new.endswith("]"):
            new = new[1:-1].split(";")[0].strip()
        if new == ty:
            break
        ty = new
    return re.split(r"[<\s]", ty, maxsplit=1)[0]


def params(gen):
    if not gen:
        return set()
    return {m.group(1) for m in re.finditer(r"(?:^<|,)\s*(?:const\s+)?([A-Z]\w*)", gen)}


def main():
    args = sys.argv[1:]
    only, cap = None, 30
    if "--list" in args:
        at = args.index("--list")
        only = args[at + 1]
        del args[at : at + 2]
    if "--cap" in args:
        at = args.index("--cap")
        cap = int(args[at + 1])
        del args[at : at + 2]
    root, dump = pathlib.Path(args[0]), args[1]
    files = [p for p in root.rglob("*.rs") if ".git" not in p.parts and "target" not in p.parts]
    types, traits, per_file = set(), set(), {}
    texts = {}
    for path in files:
        text = path.read_text(errors="replace")
        texts[path] = text
        declared = set()
        for kind, name in DECL.findall(text):
            declared.add(name)
            (traits if kind == "trait" else types).add(name)
        per_file[path] = declared
    listed = set()
    for row in open(dump):
        cols = row.rstrip("\n").split("\t")
        listed.add((cols[1].rsplit("::", 1)[-1], cols[4].rsplit("::", 1)[-1]))
    tally = collections.Counter()
    rows = collections.defaultdict(list)
    for path, text in texts.items():
        for number, line in enumerate(text.split("\n"), 1):
            match = HEAD.match(line)
            if not match:
                continue
            trait = match["tr"].lstrip("!").rsplit("::", 1)[-1]
            target = base(match["ty"])
            last = target.rsplit("::", 1)[-1]
            if target in PRIMS:
                kind = "primitive"
            elif target in params(match["gen"]):
                kind = "param"
            elif last in per_file[path] and "::" not in target:
                kind = "own"
            elif last not in types and last not in traits:
                kind = "no-type"
            elif trait not in traits:
                kind = "no-trait"
            elif (last, trait) in listed:
                kind = "listed"
            else:
                kind = "missed"
            tally[kind] += 1
            rows[kind].append(f"{path.relative_to(root)}:{number}: {line.strip()[:110]}")
    print(root.name, dict(sorted(tally.items())))
    if only:
        random.seed(1)
        chosen = rows[only] if len(rows[only]) <= cap else random.sample(rows[only], cap)
        print("\n".join(sorted(chosen)))


main()
