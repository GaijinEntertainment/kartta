#!/usr/bin/env -S python3 -I
"""Check that every list a limit cut ends with the limit line, and no other list does.

Usage: harness audit limitcut <tip.jsonl>

Per tool of find_symbols, find_unused, read_definitions and impact_of_change: the answers, the lists the limit cut, the
lists that end with the line, and the mismatches, each named by its sequence number.
"""

import json
import re
import sys

LINE = "the limit cut this list - a higher limit lists the rest"
LISTED = 300  # impact_of_change's cap on seeds and hotspots
DEFAULTS = {"impact_of_change": 20}


def expected_and_found(tool, args, text):
    """Pairs of (cut by the limit, ends with the line), one per list of the answer."""
    pairs = []
    if tool in ("find_symbols", "find_unused"):
        tag = "symbols" if tool == "find_symbols" else "unused"
        cut = 'truncated="true"' in text.split("\n", 1)[0]
        pairs.append((cut, text.endswith("\n%s\n</%s>" % (LINE, tag))))
    elif tool == "read_definitions":
        lines = text.split("\n")
        for at, line in enumerate(lines):
            if not line.startswith("<name ") or line.endswith("</name>"):
                continue
            end = lines.index("</name>", at)
            pairs.append(('shown="' in line, lines[end - 1] == LINE))
    elif tool == "impact_of_change":
        limit = args.get("limit") or DEFAULTS[tool]
        for block in re.finditer(r'<(seeds|hotspots) shown="(\d+)" of="(\d+)">(.*?)</\1>', text, re.S):
            listed = min(int(block.group(3)), LISTED)
            pairs.append((listed > limit, block.group(4).endswith("\n%s\n" % LINE)))
    return pairs


def main():
    if len(sys.argv) != 2 or sys.argv[1] == "--help":
        sys.exit(__doc__)
    tally = {}
    for raw in open(sys.argv[1]):
        record = json.loads(raw)
        tool = record.get("tool")
        if tool not in ("find_symbols", "find_unused", "read_definitions", "impact_of_change"):
            continue
        text = record.get("text") or ""
        row = tally.setdefault(tool, {"answers": 0, "cut_answers": 0, "cut": 0, "lined": 0, "lines": 0, "bad": []})
        row["answers"] += 1
        pairs = expected_and_found(tool, record.get("args") or {}, text)
        row["cut"] += sum(cut for cut, _ in pairs)
        row["cut_answers"] += any(cut for cut, _ in pairs)
        row["lined"] += sum(lined for _, lined in pairs)
        row["lines"] += text.count(LINE)
        if any(cut != lined for cut, lined in pairs) or text.count(LINE) != sum(lined for _, lined in pairs):
            row["bad"].append(record.get("seq"))
    for tool, row in sorted(tally.items()):
        print(
            f"{tool}: answers {row['answers']} cut-answers {row['cut_answers']} cut-lists {row['cut']} "
            f"lists-with-line {row['lined']} lines {row['lines']} mismatches {len(row['bad'])} {row['bad'][:10]}"
        )


main()
