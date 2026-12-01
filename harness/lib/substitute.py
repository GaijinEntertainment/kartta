#!/usr/bin/env -S python3 -I
"""Apply a substitution file in a worktree: one exact run of whole lines in one file becomes another, so the change
still applies after an edit that moves its lines, where a `git diff` patch goes stale.

usage: harness proof substitute [--reverse | --check] <worktree> <file.sub>

A substitution file holds a path, the lines to find and the lines that replace them, which may be none:

    path: crates/kartta-lang-rust/src/walk/arguments.rs
    --- find
    if is_capitalised(word) {
    --- replace
    if true {

Prints the path it changed. Exits 2, changing nothing, when the lines occur nowhere or more than once in the file;
give more lines around them to make them unique. --reverse undoes an applied substitution: the replace lines become
the find lines again, so a substitution tried on one's own worktree is taken back; a substitution whose replace block
is empty cannot be undone this way. --check changes nothing and exits as the substitution would: 0 when its find lines
occur once, 2 otherwise.
"""

import re
import sys
from pathlib import Path


def parse(text):
    lines = text.splitlines()
    if len(lines) < 3 or not lines[0].startswith("path: ") or lines[1] != "--- find" or "--- replace" not in lines:
        sys.exit("a substitution file starts with 'path: <path>' and '--- find', and holds a '--- replace' line")
    split = lines.index("--- replace")
    find, replace = lines[2:split], lines[split + 1:]
    if not find:
        sys.exit("the '--- find' block is empty")
    return lines[0][len("path: "):], "".join(f"{line}\n" for line in find), "".join(f"{line}\n" for line in replace)


def main():
    arguments = sys.argv[1:]
    reverse = arguments[:1] == ["--reverse"]
    check = arguments[:1] == ["--check"]
    arguments = arguments[reverse or check:]
    if len(arguments) != 2 or arguments[0] in ("-h", "--help"):
        sys.exit(__doc__)
    worktree, substitution = Path(arguments[0]), Path(arguments[1])
    path, find, replace = parse(substitution.read_text(encoding="utf-8"))
    if reverse:
        if not replace:
            sys.exit(f"{substitution}: the '--- replace' block is empty, so nothing marks where to undo it")
        find, replace = replace, find
    target = worktree / path
    text = target.read_text(encoding="utf-8")
    found = [match.start() for match in re.finditer("(?m)^" + re.escape(find), text)]
    if len(found) != 1:
        print(f"{substitution}: the find lines occur {len(found)} times in {path}, not once", file=sys.stderr)
        sys.exit(2)
    if check:
        return
    target.write_text(text[:found[0]] + replace + text[found[0] + len(find):], encoding="utf-8")
    print(path)


if __name__ == "__main__":
    main()
