"""usage: harness answers classify <base.jsonl> <tip.jsonl>
Per tool, sorts the calls whose answers differ: `added` when the tip holds every base line once counts are dropped and
only adds lines, `through` when every added line is a through= caller, `lost` when a base line is gone; prints the
lost lines' calls."""
import collections
import json
import re
import sys

COUNTS = re.compile(
    r' (callers|callees|reach|reach_files|reach_band|shown|of|count|footprint|footprint_files|unexpanded|hops|'
    r'truncated|omitted|more|consumers|tests|entries|generated|passed_over|ambiguous|at_depth_bound|found|'
    r'passed_over_from|confidence|total|turned_away|below_confidence|excluded|unresolved|one_edit)="[^"]*"'
)
ITEM = ("<ref", "<seed", "<symbol", "<hop", "<step")


def load(path):
    answers = {}
    for line in open(path):
        row = json.loads(line)
        if "key" in row:
            answers[row["key"]] = (row["tool"], row.get("text", ""), bool(row.get("error")))
    return answers


base, tip = load(sys.argv[1]), load(sys.argv[2])
tally = collections.Counter()
lost = []
for key, (tool, text, error) in base.items():
    if key not in tip:
        tally[tool, "one-sided"] += 1
        continue
    other, other_error = tip[key][1:]
    if text == other:
        if error != other_error:
            tally[tool, "error"] += 1
        continue
    a = collections.Counter(COUNTS.sub("", line).removesuffix("/>").removesuffix(">") for line in text.splitlines())
    b = collections.Counter(COUNTS.sub("", line).removesuffix("/>").removesuffix(">") for line in other.splitlines())
    gone, new = a - b, b - a
    gone = collections.Counter({line: n for line, n in gone.items() if line.startswith(ITEM)})
    if gone:
        tally[tool, "lost"] += 1
        lost.append((tool, key, list(gone)[:4], len(gone), len(new)))
    elif not new:
        tally[tool, "counts"] += 1
    elif all("through=" in line or line.startswith(("</", "<callers", "<callees", "<seed", "<path", "<hop"))
             for line in new):
        tally[tool, "through"] += 1
    else:
        tally[tool, "added"] += 1
for key, (tool, _, _) in tip.items():
    if key not in base:
        tally[tool, "one-sided"] += 1
for (tool, kind), n in sorted(tally.items()):
    print(f"{tool:20} {kind:10} {n}")
for tool, key, lines, gone, new in lost:
    print(f"== {tool} gone={gone} new={new} {key[:160]}")
    for line in lines:
        print("   ", line[:220])
