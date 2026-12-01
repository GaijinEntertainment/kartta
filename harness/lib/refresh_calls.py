#!/usr/bin/env -S python3 -I
"""Per-language medians of a follow log's CALL lines: refresh ms and resolver rebuild ms."""
import re
import statistics
import sys

by = {}
for path in sys.argv[1:]:
    for line in open(path):
        if not line.startswith("CALL"):
            continue
        fields = dict(re.findall(r"(\w+)=(\S+)", line))
        entry = by.setdefault(fields["language"], {"ms": [], "resolver_ms": [], "held": set(), "reads": set(), "again": []})
        entry["ms"].append(float(fields["ms"]))
        entry["resolver_ms"].append(float(fields["resolver_ms"]))
        entry["held"].add(fields["resolver_held"])
        entry["reads"].add(fields["reads"])
        entry["again"].append(int(fields["resolved_again"]))


def span(values):
    return f"p50 {statistics.median(values):.2f} ({min(values):.2f}-{max(values):.2f})"


for language, entry in sorted(by.items()):
    print(
        f"{language:11} n={len(entry['ms'])} refresh {span(entry['ms'])} | resolver {span(entry['resolver_ms'])} "
        f"| held {sorted(entry['held'])} reads {sorted(entry['reads'])} resolved_again max {max(entry['again'])}"
    )
