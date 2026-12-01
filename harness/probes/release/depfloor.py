#!/usr/bin/env python3 -I
"""Per workspace crate: the highest `rust-version` a third-party crate of its normal and build closure declares.

Usage: depfloor.py <workspace-root>
Prints one line per crate, floor first, then the dependency that sets it. Dev dependencies are left out: a consumer of
a published crate never builds them.
"""

import json
import subprocess
import sys


def vkey(version):
    return tuple(int(part) for part in version.split("."))


def main():
    meta = json.loads(
        subprocess.check_output(
            ["cargo", "metadata", "--locked", "--format-version", "1", "--all-features"],
            cwd=sys.argv[1],
        )
    )
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    rows = []
    for root in meta["workspace_members"]:
        seen, stack = set(), [root]
        while stack:
            current = stack.pop()
            if current in seen:
                continue
            seen.add(current)
            for dep in nodes[current]["deps"]:
                if any(kind["kind"] != "dev" for kind in dep["dep_kinds"]):
                    stack.append(dep["pkg"])
        third = [packages[i] for i in seen if packages[i]["source"]]
        declared = [p for p in third if p["rust_version"]]
        top = max(declared, key=lambda p: vkey(p["rust_version"]), default=None)
        floor = top["rust_version"] if top else "-"
        rows.append((vkey(floor) if top else (0,), floor, packages[root]["name"], top["name"] if top else "-", len(third)))
    for _, floor, name, dep, count in sorted(rows, reverse=True):
        print(f"{floor}\t{name}\t{dep}\t{count} third-party crates")


main()
