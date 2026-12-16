#!/usr/bin/env -S python3 -I
"""Reduce a fixture: delete lines of a file while a command still passes on it, so the shape a real file shows ends in
the few lines that keep it.

usage: harness proof reduce <file> -- <command> [<arg>...]

The command is the predicate: it reads the file at its path and exits 0 while the shape holds, with any other status
once it is gone. Its output is discarded, and it runs in the caller's directory. The file is reduced in place, so copy
it first to keep it whole.

It runs the command on the file as it is first, and exits 2, changing nothing, when the command fails there. Then it
deletes runs of lines, from half the file down to one line, keeping each deletion after which the command still exits
0, and repeats the one-line pass until a pass deletes nothing, so no single line of the result can go. A line on
stderr per pass counts the lines left and the command's runs so far; the last line on stdout reads
`reduced <file>: <before> -> <after> lines, <runs> runs`. An interrupted run leaves the file holding the smallest
text the command passed on.

A predicate on the walk's output runs the `extract` bin (`harness dump one <checkout> --bin extract --print-bin`) on
the file and matches its `Debug` form:

    harness proof reduce shape.c -- sh -c '"$0" shape.c | rg -q "argument_types: Some"' <extract-bin>
"""

import subprocess
import sys
from pathlib import Path


def main():
    arguments = sys.argv[1:]
    if len(arguments) < 3 or arguments[1] != "--" or arguments[0] in ("-h", "--help"):
        sys.exit(__doc__)
    path, command = Path(arguments[0]), arguments[2:]
    try:
        lines = path.read_bytes().splitlines(keepends=True)
    except OSError as error:
        sys.exit(f"{path}: {error}")
    before, runs = len(lines), 0

    def passes():
        nonlocal runs
        runs += 1
        return subprocess.run(command, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                              stderr=subprocess.DEVNULL).returncode == 0

    try:
        held = passes()
    except OSError as error:
        sys.exit(f"{command[0]}: {error}")
    if not held:
        print(f"{path}: the command fails on the file as it is, so it holds no shape to keep", file=sys.stderr)
        sys.exit(2)
    try:
        chunk = max(len(lines) // 2, 1)
        while True:
            start, deleted = 0, False
            while start < len(lines):
                candidate = lines[:start] + lines[start + chunk:]
                path.write_bytes(b"".join(candidate))
                if passes():
                    lines, deleted = candidate, True
                else:
                    start += chunk
            print(f"pass of {chunk}-line runs: {len(lines)} lines left, {runs} runs", file=sys.stderr)
            if chunk == 1 and not deleted:
                break
            chunk = max(chunk // 2, 1)
    finally:
        path.write_bytes(b"".join(lines))
    print(f"reduced {path}: {before} -> {len(lines)} lines, {runs} runs")


if __name__ == "__main__":
    main()
