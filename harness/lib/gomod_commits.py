#!/usr/bin/env -S python3 -I
"""Classify the go.mod changes of a repository's history: which commits change only require lines."""
import subprocess
import sys

repo, rev, count = sys.argv[1], sys.argv[2], int(sys.argv[3])


def git(*args):
    return subprocess.run(["git", "-C", repo, *args], capture_output=True, text=True, check=True).stdout


commits = git("rev-list", "--first-parent", f"-n{count}", rev).split()
touching = 0
kinds = {"require-only": [], "module-or-replace": [], "other-directive": []}
for commit in commits:
    names = git("diff-tree", "--no-commit-id", "--name-only", "-r", "-m", "--first-parent", commit).split()
    mods = [name for name in names if name == "go.mod" or name.endswith("/go.mod")]
    mods = [name for name in mods if not name.startswith("vendor/") and "/vendor/" not in name]
    if not mods:
        continue
    touching += 1
    diff = git("diff", f"{commit}^", commit, "--", *mods)
    block = None
    kind = "require-only"
    for line in diff.splitlines():
        if line.startswith(("+++", "---", "diff ", "index ", "new file", "deleted file")):
            continue
        if line.startswith("@@"):
            header = line.split("@@")[-1].strip()
            block = header.split()[0] if header else None
            continue
        body = line[1:].strip()
        if line[:1] == " ":
            if body.endswith("("):
                block = body.split()[0]
            elif body == ")":
                block = None
            continue
        if line[:1] not in "+-" or not body or body.startswith("//"):
            continue
        if body.endswith("("):
            directive = block = body.split()[0]
        elif body == ")":
            block = None
            continue
        else:
            directive = body.split()[0] if block is None else block
        if directive in ("module", "replace"):
            kind = "module-or-replace"
            break
        if directive != "require":
            kind = "other-directive"
    others = [name for name in names if not name.endswith(("go.mod", "go.sum"))]
    vendored = [name for name in others if name.startswith("vendor/") or "/vendor/" in name]
    kinds[kind].append((commit[:10], len(mods), len(others), len(vendored)))
print(f"{len(commits)} first-parent commits, {touching} touch a go.mod outside vendor")
for kind, found in kinds.items():
    pure = sum(1 for _, _, others, _ in found if others == 0)
    print(f"{kind}: {len(found)}, of which {pure} touch nothing but go.mod and go.sum")
    for commit, mods, others, vendored in found[:12]:
        print(f"  {commit} go.mod={mods} other_files={others} vendored={vendored}")
