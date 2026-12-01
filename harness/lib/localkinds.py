#!/usr/bin/env -S python3 -I
"""Count the body-local symbols by language and kind in the pretty `Debug` output of the harness `extract` bin.

usage: extract <file>... | localkinds.py [--list KIND]

Reads stdin. Prints `<language> <kind> <count>` per local kind, and with `--list KIND` each local of that kind as
`<file>:<line> <name>`.
"""

import re
import sys
from collections import Counter

HEADER = re.compile(r"^(\S.*) \((\w+)\):$")
SYMBOL_KIND = re.compile(r"^            kind: (\w+),$")
SYMBOL_NAME = re.compile(r'^            name: "(.*)",$')
SYMBOL_LINE = re.compile(r"^            line: (\d+),$")
ID = re.compile(r"^            (\d+),$")


def main() -> None:
    listed = sys.argv[2] if len(sys.argv) > 2 and sys.argv[1] == "--list" else None
    counts: Counter = Counter()
    files: Counter = Counter()
    state = {"file": None, "lang": None, "symbols": [], "in_locals": False, "locals": []}

    def flush() -> None:
        if state["file"] is None:
            return
        kinds = state["symbols"]
        seen = False
        for index in state["locals"]:
            if index < len(kinds):
                kind, name, line = kinds[index]
                counts[(state["lang"], kind)] += 1
                if kind == listed:
                    print(f"{state['file']}:{line} {name}")
                    seen = True
        if seen:
            files[state["lang"]] += 1

    section = None
    current = {}
    for raw in sys.stdin:
        line = raw.rstrip("\n")
        header = HEADER.match(line)
        if header:
            flush()
            state = {"file": header.group(1), "lang": header.group(2), "symbols": [], "locals": []}
            section = None
            continue
        if line.startswith("    ") and not line.startswith("     "):
            section = line.strip().split(":")[0]
            continue
        if section == "symbols":
            if m := SYMBOL_NAME.match(line):
                current = {"name": m.group(1)}
            elif m := SYMBOL_LINE.match(line):
                current["line"] = m.group(1)
            elif m := SYMBOL_KIND.match(line):
                state["symbols"].append((m.group(1), current.get("name"), current.get("line")))
        elif section == "local_symbols":
            if m := ID.match(line):
                state["locals"].append(int(m.group(1)))
    flush()
    for (lang, kind), count in sorted(counts.items()):
        print(f"{lang} {kind} {count}", file=sys.stderr if listed else sys.stdout)
    if listed:
        for lang, count in sorted(files.items()):
            print(f"{lang} files-with-{listed} {count}", file=sys.stderr)


if __name__ == "__main__":
    main()
