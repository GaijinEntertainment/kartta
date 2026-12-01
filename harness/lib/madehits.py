#!/usr/bin/env -S python3 -I
"""Count the find_symbols answers that list a made-up class, and those with one in the last slot of a capped answer.

usage: harness answers madehits <base.jsonl> <tip.jsonl>   (parity.py answers files)
"""
import sys

if "--help" in sys.argv[1:] or "-h" in sys.argv[1:]:
    print(__doc__)
    sys.exit(0)

import json


def tally(path):
    answers = {}
    for line in open(path):
        record = json.loads(line)
        if record.get("tool") == "find_symbols":
            answers[record["key"]] = record.get("text") or ""
    return answers


def made(text):
    return [line for line in text.splitlines() if line.startswith('<hit name="{')]


def main():
    base, tip = (tally(path) for path in sys.argv[1:3])
    shared = base.keys() & tip.keys()
    for name, side in (("base", base), ("tip", tip)):
        counts = [len(made(side[key])) for key in shared]
        listing = sum(1 for count in counts if count)
        hits = sum(counts)
        last = 0
        for key in shared:
            lines = side[key].splitlines()
            rows = [line for line in lines if line.startswith("<hit ")]
            if 'truncated="true"' in lines[0] and rows and rows[-1].startswith('<hit name="{'):
                last += 1
        print(f"{name}: answers={len(shared)} listing-a-made-class={listing} made-class-hits={hits} in-last-capped-slot={last}")


main()
