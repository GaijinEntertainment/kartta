#!/usr/bin/env python3
"""Count the grep answers of two parity answers files that still differ once the content index's own attributes go.

usage: harness audit grepmask <a.jsonl> <b.jsonl> [--show N]

Strips ` ruled_out="N"` from every grep answer and ` unsearched="N"` too, since the files an index rules out never
count as unsearched, then prints the calls, the answers that differ before and after, and the first N diffs left.
"""
import argparse
import difflib
import json
import re

STRIP = re.compile(r' (ruled_out|unsearched)="\d+"')


def load(path):
    calls = {}
    with open(path, encoding="utf-8") as lines:
        for line in lines:
            record = json.loads(line)
            if record.get("tool") == "grep":
                calls[record["key"]] = ("ERROR " if record.get("error") else "") + record["text"]
    return calls


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("a")
    parser.add_argument("b")
    parser.add_argument("--show", type=int, default=3)
    args = parser.parse_args()
    a, b = load(args.a), load(args.b)
    raw = [key for key in a if a[key] != b.get(key)]
    left = [key for key in raw if STRIP.sub("", a[key]) != STRIP.sub("", b.get(key, ""))]
    print(f"grep calls={len(a)} differ={len(raw)} differ_once_masked={len(left)} one_sided={len(set(a) ^ set(b))}")
    for key in left[:args.show]:
        print(f"=== {key}")
        diff = difflib.unified_diff(STRIP.sub("", a[key]).splitlines(), STRIP.sub("", b.get(key, "")).splitlines(), n=1,
                                    lineterm="")
        for line in list(diff)[:16]:
            print(line[:300])


if __name__ == "__main__":
    main()
