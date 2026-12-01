#!/usr/bin/python3 -I
"""Usage: check.py <checkout> <dir of <artifact>.json>. For each artifact, compares the crates cargo-about's JSON lists
with the union of `cargo tree -e normal,no-proc-macro --target T` over the support matrix, and prints what each side
holds alone."""
import json
import os
import subprocess
import sys

root, out = sys.argv[1:3]
TARGETS = [
    "aarch64-apple-darwin",
    "aarch64-unknown-linux-gnu",
    "aarch64-unknown-linux-musl",
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "x86_64-unknown-linux-musl",
]
ARTIFACTS = ("kartta-mcp", "kartta-ffi", "kartta-node")
for art in ARTIFACTS:
    linked = set()
    per = {}
    for t in TARGETS:
        r = subprocess.run(
            ["cargo", "tree", "--locked", "--offline", "-e", "normal,no-proc-macro", "-p", art, "--target", t]
            + ["--prefix", "none", "-f", "{p}"],
            cwd=root,
            capture_output=True,
            text=True,
        )
        if r.returncode:
            sys.exit(f"cargo tree -p {art} --target {t} failed: {r.stderr.strip()[:300]}")
        s = set()
        for line in r.stdout.splitlines():
            parts = line.split()
            if parts and "/" not in line.split(" (")[-1]:
                s.add((parts[0], parts[1].lstrip("v")))
        per[t] = len(s)
        linked |= s
    d = json.load(open(os.path.join(out, art + ".json")))
    listed = set()
    for c in d["crates"]:
        k = c["package"]
        listed.add((k["name"], k["version"]))
    linked = {x for x in linked if not x[0].startswith("kartta")}
    listed = {x for x in listed if not x[0].startswith("kartta")}
    print(art, "linked", len(linked), "listed", len(listed), per)
    print("  listed only:", sorted(listed - linked))
    print("  linked only:", sorted(linked - listed))
