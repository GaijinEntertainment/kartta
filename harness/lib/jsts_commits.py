#!/usr/bin/env -S python3 -I
"""Of the commits touching a jsts configuration, how many change a key the jsts resolver derives from."""
import re
import subprocess
import sys

repo, names_file = sys.argv[1], sys.argv[2]
rules = {
    "package.json": (
        re.compile(r"(^|/)package\.json$"),
        re.compile(r'^[+-]\s*"(name|exports|imports|main|module|@vue/cli-service)"\s*:'),
    ),
    "tsconfig": (
        re.compile(r"(^|/)(tsconfig[^/]*|jsconfig)\.json$"),
        re.compile(r'^[+-]\s*"(paths|baseUrl|extends|references|path)"\s*:'),
    ),
}
by_commit = {}
for line in open(names_file):
    commit, _, path = line.strip().partition(" ")
    if "/node_modules/" in f"/{path}" or "/vendor/" in f"/{path}":
        continue
    by_commit.setdefault(commit, []).append(path)
for label, (name, key) in rules.items():
    commits = [commit for commit, paths in by_commit.items() if any(name.search(path) for path in paths)]
    derived = 0
    for commit in commits:
        paths = [path for path in by_commit[commit] if name.search(path)]
        diff = subprocess.run(["git", "-C", repo, "diff", f"{commit}^", commit, "--", *paths], capture_output=True, text=True).stdout
        if any(key.search(line) for line in diff.splitlines()):
            derived += 1
    print(f"{label}: {len(commits)} commits, {derived} change a key the resolver derives from (by key name; an edit inside a derived object counts only when its key line changed)")
