#!/usr/bin/env -S python3 -I
"""Survey Cargo manifests of a tree: package and lib names against the directory name, duplicates, path deps.

usage: manifests.py <tree>
"""

import os
import re
import sys
from collections import Counter, defaultdict

SECTION = re.compile(r"^\s*\[\[?\s*([^\]]+?)\s*\]\]?\s*(#.*)?$")
NAME = re.compile(r'^\s*name\s*=\s*"([^"]*)"')
PATHDEP = re.compile(r'path\s*=\s*"([^"]*)"')


def manifests(root):
    for directory, dirs, files in os.walk(root):
        dirs[:] = [d for d in dirs if d not in (".git", "target", "node_modules")]
        if "Cargo.toml" in files:
            yield os.path.join(directory, "Cargo.toml")


def read(path):
    package = lib = None
    section = None
    path_deps = 0
    with open(path, encoding="utf-8", errors="replace") as handle:
        for line in handle:
            found = SECTION.match(line)
            if found:
                section = found.group(1).strip()
                continue
            named = NAME.match(line)
            if named and section == "package" and package is None:
                package = named.group(1)
            if named and section == "lib" and lib is None:
                lib = named.group(1)
            if section and "dependencies" in section and PATHDEP.search(line):
                path_deps += 1
    return package, lib, path_deps


def main():
    if len(sys.argv) != 2 or sys.argv[1] in ("-h", "--help"):
        raise SystemExit(__doc__)
    root = sys.argv[1]
    by_crate = defaultdict(list)
    mismatched = []
    libs = []
    total = packages = virtual = with_path_deps = 0
    for manifest in manifests(root):
        total += 1
        package, lib, path_deps = read(manifest)
        directory = os.path.relpath(os.path.dirname(manifest), root)
        if package is None:
            virtual += 1
            continue
        packages += 1
        with_path_deps += path_deps > 0
        crate = (lib or package).replace("-", "_")
        by_crate[crate].append(directory)
        base = os.path.basename(os.path.abspath(os.path.join(root, directory)))
        stem = re.sub(r"-\d+\.\d+\.\d+.*$", "", base)
        if stem.replace("-", "_") != crate:
            mismatched.append((directory, package, lib))
        if lib and lib.replace("-", "_") != package.replace("-", "_"):
            libs.append((directory, package, lib))
    duplicated = {crate: dirs for crate, dirs in by_crate.items() if len(dirs) > 1}
    print(f"manifests={total} packages={packages} virtual={virtual} with_path_deps={with_path_deps}")
    print(f"crate names={len(by_crate)} duplicated={len(duplicated)} in {sum(map(len, duplicated.values()))} packages")
    print(f"dir name != crate name: {len(mismatched)}")
    for entry in mismatched[:15]:
        print("   ", *entry)
    print(f"[lib] name differs from package: {len(libs)}")
    for entry in libs[:15]:
        print("   ", *entry)
    sizes = Counter(len(dirs) for dirs in duplicated.values())
    print("duplicate sizes", sorted(sizes.items()))
    for crate, dirs in list(duplicated.items())[:8]:
        print("   ", crate, dirs)


main()
