#!/usr/bin/env python3 -I
"""Usage: flagged.py <wireprobe output> <sample> <seed> <graph>=<root>...

Draws <sample> rows the data flag marks, evenly weighted over all rows, and prints each with the lines of its own file,
past the declaration, that name it as a word. The tail counts how many of the sample's rows name it again, and lists
every flagged row that has sites.
"""

import random
import re
import sys
from pathlib import Path


def main() -> None:
    out, sample, seed, *roots = sys.argv[1:]
    roots = dict(pair.split("=", 1) for pair in roots)
    rows = []
    for line in Path(out).read_text().splitlines():
        cells = line.split("\t")
        if len(cells) == 8:
            rows.append(cells)
    flagged = [row for row in rows if row[6] == "true"]
    print(f"rows={len(rows)} flagged={len(flagged)} flagged_with_sites={sum(row[5] != '0' for row in flagged)}")
    for row in flagged:
        if row[5] != "0":
            print("SITES", *row)
    random.seed(int(seed))
    named_again = 0
    drawn = random.sample(flagged, int(sample))
    for graph, kind, file, line, name, total, *_ in drawn:
        text = (Path(roots[graph]) / file).read_text(errors="replace").splitlines()
        word = re.compile(r"(?<![\w$])\$?" + re.escape(name) + r"(?!\w)")
        others = [
            (number, source.strip()[:90])
            for number, source in enumerate(text, 1)
            if number != int(line) and word.search(source)
        ]
        named_again += bool(others)
        print(f"{graph} {kind} {file}:{line} {name} total={total} others={len(others)} first={others[:1]}")
    print(f"named_again={named_again}/{sample}")
    Path(__file__).with_name("sample.tsv").write_text("".join("\t".join(row) + "\n" for row in drawn))
    Path(__file__).with_name("rows.tsv").write_text("".join("\t".join(row) + "\n" for row in rows))


main()
