#!/usr/bin/env -S python3 -I
"""Apply a substitution file in a worktree: one exact run of whole lines in one file becomes another, so the change
still applies after an edit that moves its lines, where a `git diff` patch goes stale.

usage: harness proof substitute [--reverse] <worktree> <file.sub>
       harness proof substitute --check <worktree> <file.sub>...

A substitution file holds a path, the lines to find and the lines that replace them, which may be none:

    path: crates/kartta-lang-rust/src/walk/arguments.rs
    --- find
    if is_capitalised(word) {
    --- replace
    if true {

Prints the path it changed. Exits 2, changing nothing, when the lines occur nowhere or more than once in the file;
give more lines around them to make them unique. --reverse undoes an applied substitution: the replace lines become
the find lines again, so a substitution tried on one's own worktree is taken back; a substitution whose replace block
is empty cannot be undone this way. --check takes one or more substitution files and changes nothing: it names on
stderr each file whose find lines do not occur once, or that it cannot read, and exits 0 when every file would apply,
2 otherwise. A path that is absolute or leads out of the worktree is refused in each mode as a stale file is.
"""

import re
import sys
from pathlib import Path, PurePath


def parse(text):
    lines = text.splitlines()
    if len(lines) < 3 or not lines[0].startswith("path: ") or lines[1] != "--- find" or "--- replace" not in lines:
        raise ValueError(
            "a substitution file starts with 'path: <path>' and '--- find', and holds a '--- replace' line")
    split = lines.index("--- replace")
    find, replace = lines[2:split], lines[split + 1:]
    if not find:
        raise ValueError("the '--- find' block is empty")
    return lines[0][len("path: "):], "".join(f"{line}\n" for line in find), "".join(f"{line}\n" for line in replace)


def locate(worktree, substitution, reverse):
    path, find, replace = parse(substitution.read_text(encoding="utf-8"))
    if PurePath(path).anchor or not (worktree / path).resolve().is_relative_to(worktree.resolve()):
        raise LookupError(f"{path} is absolute or leads out of the worktree")
    if reverse:
        if not replace:
            raise ValueError("the '--- replace' block is empty, so nothing marks where to undo it")
        find, replace = replace, find
    text = (worktree / path).read_text(encoding="utf-8")
    found = list(re.finditer("(?m)^" + re.escape(find), text))
    if len(found) != 1:
        raise LookupError(f"the find lines occur {len(found)} times in {path}, not once")
    return path, text, found[0], replace


def write(worktree, path, text, match, replace):
    (worktree / path).write_text(text[:match.start()] + replace + text[match.end():], encoding="utf-8", newline="\n")


def main():
    arguments = sys.argv[1:]
    reverse = arguments[:1] == ["--reverse"]
    check = arguments[:1] == ["--check"]
    arguments = arguments[reverse or check:]
    if len(arguments) < 2 or len(arguments) > 2 and not check or arguments[0] in ("-h", "--help"):
        sys.exit(__doc__)
    worktree = Path(arguments[0])
    if check:
        stale = False
        for substitution in map(Path, arguments[1:]):
            try:
                locate(worktree, substitution, False)
            except (OSError, ValueError, LookupError) as error:
                print(f"{substitution}: {error}", file=sys.stderr)
                stale = True
        sys.exit(2 if stale else 0)
    substitution = Path(arguments[1])
    try:
        located = locate(worktree, substitution, reverse)
    except ValueError as error:
        sys.exit(f"{substitution}: {error}")
    except LookupError as error:
        print(f"{substitution}: {error}", file=sys.stderr)
        sys.exit(2)
    write(worktree, *located)
    print(located[0])


if __name__ == "__main__":
    main()
