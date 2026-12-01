#!/usr/bin/env python3 -I
"""Per sampled implementor pair of a pooled.py feed, the impl heads that write it and the file's lines naming each side.

usage: pooled.py ... --sample N | implsites.py <tree>=<root>...
Each pair prints its `[tree] type -> trait`, then each `impl` head with both last names, with the `use` lines of its
file that spell either name, and the declarations of the target's name in the tree, so a namesake shows.
"""
import pathlib
import re
import subprocess
import sys

ROOTS = dict(arg.split("=", 1) for arg in sys.argv[1:])
PAIR = re.compile(r"^\[(?P<tree>[^\]]+)\]\s+\d+\s+(?P<file>\S+):(?P<line>\d+)\s+(?P<ty>\S+)\s+->\s+(?P<tr>\S+)\s+@\s+(?P<at>\S+)")


def rg(pattern, root, *extra):
    done = subprocess.run(
        ["rg", "--no-config", "-n", "--no-heading", "-g", "*.rs", *extra, pattern, "."],
        cwd=root,
        capture_output=True,
        text=True,
    )
    return [line.removeprefix("./") for line in done.stdout.splitlines()]


for raw in sys.stdin:
    match = PAIR.match(raw)
    if not match:
        continue
    root = ROOTS[match["tree"]]
    ty = match["ty"].rsplit("::", 1)[-1]
    tr = match["tr"].rsplit("::", 1)[-1]
    print(f"== [{match['tree']}] {match['file']}:{match['line']} {match['ty']} -> {match['tr']} @ {match['at']}")
    heads = rg(rf"impl\b.*\b{tr}\b.*\bfor\b.*\b{ty}\b", root)
    for head in heads[:4]:
        print("   impl", head[:150])
        path = head.split(":", 1)[0]
        text = (pathlib.Path(root) / path).read_text(errors="replace").split("\n")
        for number, line in enumerate(text, 1):
            if re.search(rf"^\s*(pub(\([^)]*\))?\s+)?use\b.*\b({ty}|{tr})\b", line) or re.match(
                rf"^\s*(pub(\([^)]*\))?\s+)?(struct|enum|trait|type)\s+({ty}|{tr})\b", line
            ):
                print(f"        {number}: {line.strip()[:120]}")
    if not heads:
        print("   NO SINGLE-LINE HEAD")
        for head in rg(rf"\bfor\s+\S*\b{ty}\b", root)[:3]:
            print("   for ", head[:150])
    decls = rg(rf"^\s*(pub(\([^)]*\))?\s+)?(struct|enum|union|type)\s+{ty}\b", root)
    print(f"   decls of {ty}: {len(decls)}", "; ".join(d.split(':', 1)[0] for d in decls[:5]))
    decls = rg(rf"^\s*(pub(\([^)]*\))?\s+)?(unsafe\s+)?trait\s+{tr}\b", root)
    print(f"   decls of {tr}: {len(decls)}", "; ".join(d.split(':', 1)[0] for d in decls[:5]))
