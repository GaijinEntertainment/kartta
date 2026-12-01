#!/usr/bin/env python3
"""readpool.py <pooled.stdout> <head-or-base.tsv>... -- <tree>=<root>...

Each sampled pair of a `pooled.py` listing with what the caller's method spells at the callee's name, the first write
of the field a `this.<field>.<name>(` call goes through, and, with the opposite side's dumps, whether the same bare
pair stands there (`rehomed`) or not (`gone`/`new`).
"""
import importlib.util
import os
import re
import sys

here = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("bare", os.path.join(here, "bare.py"))
bare_module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bare_module)
bare, show, class_bodies = bare_module.bare, bare_module.show, bare_module.class_bodies


def main():
    args = sys.argv[1:]
    split = args.index("--")
    listing, dumps, trees = args[0], args[1:split], dict(item.split("=", 1) for item in args[split + 1 :])
    other = set()
    for dump in dumps:
        with open(dump) as handle:
            for line in handle:
                row = line.rstrip("\n").split("\t")
                other.add((row[0], bare(row[1]), row[3], bare(row[4])))
    pattern = re.compile(r"^\[(\w+)\]\s+(\d+) (.+?):\d+ (.+?) -> (.+?) @ (.+?):(\d+)\s")
    for line in open(listing):
        match = pattern.match(line)
        if not match:
            continue
        tree, tier, file, caller, callee, target, _ = match.groups()
        with open(os.path.join(trees[tree], file), encoding="utf-8", errors="replace") as handle:
            text = handle.read()
        scopes, spelled = show(text, caller, callee)
        fields = []
        owner = caller.rpartition(".")[0]
        for call in spelled:
            field = re.search(r"this\.([\w$]+)\.[\w$]+\s*\($", call)
            if field and owner:
                for _, body in class_bodies(text, owner):
                    write = re.search(r"this\." + re.escape(field.group(1)) + r"=[^=][^,;]{0,50}", body)
                    if write:
                        fields.append(write.group(0))
                        break
        state = "rehomed" if (file, bare(caller), target, bare(callee)) in other else "alone"
        short = lambda path: path.rsplit("/", 1)[-1]
        print(f"{tier} {short(file)} {caller} -> {callee} @{short(target)} [{state}] scopes={scopes} {spelled[:4]} {fields[:2]}")


if __name__ == "__main__":
    main()
