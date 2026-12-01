#!/usr/bin/env -S python3 -I
"""Diff the symbols two extract bins hold for the files two `extracts` dumps show as changed.

usage: harness symbols symdiff <extract-bin-base> <extract-bin-head> <root> <base.tsv> <head.tsv> [--sample N] [--seed S]
                  [--show added|removed|renamed] [--list added|removed|renamed] [--unexplained]

A symbol is (qualified name, kind, line). Per changed file: the symbols only the base holds, only the head holds, and
the ones whose line stayed and whose qualified name or kind moved (renamed). Prints counts per kind of change, the
files whose symbols did not change (another field moved), and samples each side with the source line. `--list` prints
every symbol of one change instead, as `path:line qualified kind` alone on its line, for a tally through a pipe.
"""

import argparse
import random
import re
import subprocess
import sys
from collections import Counter
from pathlib import Path

SYMBOL = re.compile(
    r'Symbol \{\s*name: "(?P<name>[^"]*)",\s*qualified_name: "(?P<qualified>[^"]*)",.*?'
    r"line: (?P<line>\d+),\s*end_line: (?P<end>\d+),\s*kind: (?P<kind>\w+),",
    re.S,
)
FILE_HEAD = re.compile(r"^(?P<path>/.*) \((?P<lang>\w+)\):$", re.M)


def changed(base, head):
    def rows(path):
        out = {}
        for line in Path(path).read_text().splitlines():
            parts = line.split("\t")
            if len(parts) >= 4:
                out[parts[0]] = parts[2]
        return out

    a, b = rows(base), rows(head)
    return sorted(path for path in a if path in b and a[path] != b[path])


def symbols(binary, root, paths):
    result = {}
    for start in range(0, len(paths), 64):
        batch = [str(root / path) for path in paths[start : start + 64]]
        out = subprocess.run([binary, *batch], capture_output=True, text=True, check=True).stdout
        heads = list(FILE_HEAD.finditer(out))
        for index, head in enumerate(heads):
            end = heads[index + 1].start() if index + 1 < len(heads) else len(out)
            block = out[head.end() : end]
            path = str(Path(head.group("path")).relative_to(root))
            result[path] = Counter(
                (m.group("qualified"), m.group("kind"), int(m.group("line"))) for m in SYMBOL.finditer(block)
            )
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("base_bin")
    parser.add_argument("head_bin")
    parser.add_argument("root")
    parser.add_argument("base")
    parser.add_argument("head")
    parser.add_argument("--sample", type=int, default=0)
    parser.add_argument("--seed", type=int, default=402)
    parser.add_argument("--show", choices=("added", "removed", "renamed"))
    parser.add_argument("--list", choices=("added", "removed", "renamed"))
    parser.add_argument("--unexplained", action="store_true", help="list changed files with no word spelled as a "
                        "macro or starting with `_` right before a name and its `(`")
    args = parser.parse_args()
    root = Path(args.root).resolve()
    paths = changed(args.base, args.head)
    if args.unexplained:
        word = re.compile(r"\b(?:[A-Z][A-Z0-9_]{2,}|_\w+)[ \t]+[*&]*~?[A-Za-z_]\w*[ \t]*\(|[A-Z][A-Z0-9_]{2,}[ \t]*\n[ \t]*\w+\(")
        rest = [path for path in paths if not word.search((root / path).read_text(errors="replace"))]
        print(f"changed {len(paths)}; without the shape {len(rest)}", *rest, sep="\n  ")
        return
    a = symbols(args.base_bin, root, paths)
    b = symbols(args.head_bin, root, paths)
    added, removed, renamed, same = [], [], [], []
    for path in paths:
        only_a = a[path] - b[path]
        only_b = b[path] - a[path]
        if not only_a and not only_b:
            same.append(path)
        lines_a = {line: (q, k) for q, k, line in only_a}
        lines_b = {line: (q, k) for q, k, line in only_b}
        for q, k, line in only_a:
            if line in lines_b:
                renamed.append((path, line, f"{q} {k} -> {lines_b[line][0]} {lines_b[line][1]}"))
            else:
                removed.append((path, line, f"{q} {k}"))
        for q, k, line in only_b:
            if line not in lines_a:
                added.append((path, line, f"{q} {k}"))
    if args.list:
        rows = {"added": added, "removed": removed, "renamed": renamed}[args.list]
        print(*(f"{path}:{line} {text}" for path, line, text in sorted(rows)), sep="\n")
        return
    print(f"changed files {len(paths)}; files whose symbols did not move {len(same)}")
    for label, rows in (("added", added), ("removed", removed), ("renamed", renamed)):
        files = len({path for path, _, _ in rows})
        kinds = Counter(text.split()[1] for _, _, text in rows)
        print(f"{label}: {len(rows)} symbols in {files} files {dict(kinds)}")
    if args.show:
        rows = {"added": added, "removed": removed, "renamed": renamed}[args.show]
        random.Random(args.seed).shuffle(rows)
        for path, line, text in sorted(rows[: args.sample] if args.sample else rows):
            source = (root / path).read_text(errors="replace").splitlines()
            print(f"{path}:{line} {text}\n    {source[line - 1].strip()[:160] if line <= len(source) else ''}")
    if same and not args.show:
        print("unmoved symbols:", *same[:20], sep="\n  ")


if __name__ == "__main__":
    sys.exit(main())
