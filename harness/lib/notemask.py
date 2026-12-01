#!/usr/bin/env -S python3 -I
"""notemask.py [--list] <base.jsonl> <tip.jsonl> <tool> <phrase-regex> [<replaced-regex>]

--list prints the tool and arguments of each answer counted as other differing, for `parity.py diffcall --text`.

Undoes a note a change adds to <tool>'s answers, both as a `<note>` line before the records and as the whole inline
text of an otherwise self-closing answer, then reports per tool how many answers still differ, and the bytes the note
adds per answer (min, median, max, and per family named in the phrase). With <replaced-regex>, a tip text that matches
the phrase where the base's text matches <replaced-regex> also counts as the note alone.

The phrase must match the whole inline text or `<note>` line, its tail included, so a statement whose inline form ends
with the caveat's tail and whose note form ends otherwise takes one phrase with an alternation over both tails:
'the \\w+ graph records no use as a type or a value of a type local to a function body(?:, so this does not show that
nothing uses the type; grep finds where code names it|, so every such use is missing from this answer)'.
"""

import json
import re
import statistics
import sys
from collections import defaultdict


def calls(path):
    out = {}
    with open(path) as f:
        for line in f:
            row = json.loads(line)
            if "tool" in row and "text" in row:
                out[(row["tool"], json.dumps(row.get("args"), sort_keys=True))] = (
                    ("ERROR " if row.get("error") else "") + row["text"])
    return out


def main():
    listing = "--list" in sys.argv
    argv = [arg for arg in sys.argv[1:] if arg != "--list"]
    if len(argv) not in (4, 5) or "--help" in argv:
        sys.exit(__doc__)
    base_path, tip_path, tool, phrase = argv[:4]
    note_line = re.compile(r"\n<note>(" + phrase + r")</note>")
    inline = re.compile(r">(" + phrase + r")</" + r"([a-z_]+)>$")
    anywhere = re.compile("(" + phrase + ")")
    replaced = re.compile(argv[4]) if len(argv) == 5 else None
    others = []
    family = re.compile(r"\bthe ([a-z]+) graph")
    base, tip = calls(base_path), calls(tip_path)
    differ = defaultdict(int)
    added = []
    by_family = defaultdict(list)
    for key in sorted(base.keys() ^ tip.keys()):
        differ[key[0]] += 1
        others.append(key)
    for key, text in tip.items():
        before = base.get(key)
        if before is None or before == text:
            continue
        undone = text
        if key[0] == tool:
            undone = note_line.sub("", undone)
            if inline.sub("/>", undone) == before or (
                replaced and anywhere.sub("\0", text) == replaced.sub("\0", before)
            ):
                grown = len(text.encode()) - len(before.encode())
                added.append(grown)
                found = note_line.search(text) or anywhere.search(text)
                name = family.search(found.group(1)) if found else None
                by_family[name.group(1) if name else "?"].append(grown)
                continue
        differ[key[0]] += 1
        others.append(key)
    print(f"{tool}: {len(added)} answers differ only by the note; other differing answers: {dict(differ) or 'none'}")
    if listing:
        for name, args in others:
            print(f"  other: {name} {args[:200]}")
    if added:
        print(f"bytes added: min {min(added)} median {statistics.median(added)} max {max(added)}")
        for name, sizes in sorted(by_family.items()):
            print(f"  {name}: {len(sizes)} answers, {min(sizes)}-{max(sizes)} bytes")


main()
