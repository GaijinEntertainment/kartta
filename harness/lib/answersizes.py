#!/usr/bin/env -S python3 -I
"""Answer sizes of file_outline, impact_of_edit and find_callers in one parity answers file, by record count.

usage: harness answers sizes <answers.jsonl> [--against <other.jsonl>]
Prints, per tool, the answers' byte quantiles, the largest answer's bytes and record count, and how many answers hold
more records than each candidate cap. With --against, prints instead, for every tool either file answers, the summed
answer bytes of each side, the change from the first file to the other in bytes and in percent, and the largest answer
of each side, then the totals; a tool error's text counts there as the answer it is. Prints no name or path, so a
private tree's facts stay out of what it quotes.
"""
import json
import re
import sys

CAPS = (20, 50, 100, 200, 300, 500, 1000)


def quantiles(sizes):
    sizes = sorted(sizes)
    if not sizes:
        return "none"
    pick = lambda q: sizes[min(len(sizes) - 1, int(q * len(sizes)))]
    return f"n={len(sizes)} p50={pick(0.5)} p90={pick(0.9)} p99={pick(0.99)} max={sizes[-1]}"


def sizes(path):
    """Per tool, the byte size of each answer, a tool error's text included."""
    found = {}
    for line in open(path):
        record = json.loads(line)
        if record.get("tool"):
            found.setdefault(record["tool"], []).append(len((record.get("text") or "").encode()))
    return found


def against(path, other_path):
    a, b = sizes(path), sizes(other_path)
    print(f"{'tool':22} {'calls':>11} {'bytes':>11} {'other':>11} {'change':>11} {'%':>7} {'max':>9} {'other max':>9}")
    rows = [(tool, a.get(tool, []), b.get(tool, [])) for tool in sorted(a.keys() | b.keys())]
    rows.append(("total", [size for _, x, _ in rows for size in x], [size for _, _, y in rows for size in y]))
    for tool, x, y in rows:
        change = sum(y) - sum(x)
        percent = f"{100 * change / sum(x):+.1f}%" if sum(x) else "-"
        print(f"{tool:22} {f'{len(x)}/{len(y)}':>11} {sum(x):>11} {sum(y):>11} {change:>+11} {percent:>7} "
              f"{max(x, default=0):>9} {max(y, default=0):>9}")


def main():
    if "--help" in sys.argv:
        print(__doc__.split("\n")[2] + "\n" + __doc__)
        return
    if len(sys.argv) == 4 and sys.argv[2] == "--against":
        against(sys.argv[1], sys.argv[3])
        return
    if len(sys.argv) != 2:
        sys.exit(__doc__.split("\n")[2] + "\n" + __doc__)
    rows = {"file_outline": [], "impact_of_edit": [], "find_callers": [], "find_references": []}
    file_scope = {"find_callers": [], "find_references": []}
    for line in open(sys.argv[1]):
        record = json.loads(line)
        tool = record.get("tool")
        if tool not in rows or record.get("error"):
            continue
        text = record["text"]
        size = len(text.encode())
        if tool == "file_outline":
            count = text.count("\n<symbol ")
        elif tool == "impact_of_edit":
            count = text.count("\n<symbol ")
        elif tool == "find_callers":
            count = max((chunk.count("\n<ref ") for chunk in text.split("\n<match ")[1:]), default=0)
        else:
            count = 0
        rows[tool].append((size, count))
        if tool in file_scope:
            for match in re.findall(r'<match [^>]*?file_scope="(\d+)"', text):
                file_scope[tool].append(int(match))
    for tool, found in rows.items():
        print(tool, quantiles([size for size, _ in found]))
        if tool == "find_references":
            continue
        largest = max(found, default=(0, 0))
        print("  largest bytes", largest[0], "records", largest[1])
        print("  most records", max((count for _, count in found), default=0))
        print("  answers over cap:", " ".join(f"{cap}:{sum(count > cap for _, count in found)}" for cap in CAPS))
    for tool, counts in file_scope.items():
        print(tool, "file_scope matches", len(counts), "max", max(counts, default=0),
              "over:", " ".join(f"{cap}:{sum(count > cap for count in counts)}" for cap in (20, 50, 100)))


main()
