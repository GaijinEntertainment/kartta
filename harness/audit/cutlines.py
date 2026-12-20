#!/usr/bin/env -S python3 -I
"""cutlines.py <answers.jsonl> [<base.jsonl>]

Counts, per tool, the answers that hold each fixed-cap closing line of #1038 and the lines themselves, with the bytes
the lines add. Given a base answers file, also counts the base answers whose cut each line should name: a direct-call
list with shown < of, a seed list past 10, an implementations total, candidates past 5, file_scope_shown, a body
truncated without resized, and a (+N more) line.
"""

import json
import re
import sys
from collections import Counter, defaultdict

PHRASES = {
    "impact-callers": re.compile(r"\na fixed cap cut this list - find_callers of this symbol [^\n]*"),
    "impact-users": re.compile(r"\na fixed cap cut this list - find_references of this symbol [^\n]*"),
    "impact-callees": re.compile(r"\na fixed cap cut this list - find_callees of this symbol [^\n]*"),
    "seed-callers": re.compile(r"\na fixed cap cut this list - find_callers of this seed [^\n]*"),
    "seed-users": re.compile(r"\na fixed cap cut this list - find_references of this seed [^\n]*"),
    "implementors": re.compile(
        r"\na fixed cap cut this list - (?:no parameter or call lists the rest|types_under, or a narrower one, lists "
        r"the first 500 under a path)(?=\n</impl)"
    ),
    "candidates": re.compile(r"\na fixed cap cut these candidates - [^\n]*"),
    "suggestions": re.compile(r"\na fixed cap cut these suggestions - [^\n]*"),
    "file-scope": re.compile(r"\na fixed cap cut these file_scope records - [^\n]*"),
    "body": re.compile(r"\na fixed cap cut this body - [^\n]*"),
    "more": re.compile(r" a fixed cap cut this list - (?:no parameter or call|grep with narrower includes) lists the rest"),
}

BASE = {
    "impact-direct": re.compile(r'<(?:callers|callees|users) shown="50" of="(\d+)"'),
    "seed-list": re.compile(r'<(?:callers|users|caller_dirs|user_dirs) shown="10" of="(\d+)"'),
    "implementors": re.compile(r'<implementations [^>]*total="'),
    "file-scope": re.compile(r'file_scope_shown="'),
    "more": re.compile(r"\n\(\+\d+ more\)"),
}


def rows(path):
    with open(path) as f:
        for line in f:
            row = json.loads(line)
            if "tool" in row and "text" in row:
                yield row["tool"], row["text"]


def tip(path):
    answers = defaultdict(Counter)
    lines = defaultdict(Counter)
    size = defaultdict(int)
    for tool, text in rows(path):
        for name, phrase in PHRASES.items():
            found = phrase.findall(text)
            if found:
                answers[name][tool] += 1
                lines[name][tool] += len(found)
                size[name] += sum(len(line.encode()) for line in found)
    for name in PHRASES:
        print(f"{name}: answers {dict(answers[name])} lines {dict(lines[name])} bytes {size[name]}")


def base(path):
    answers = defaultdict(Counter)
    for tool, text in rows(path):
        for name, pattern in BASE.items():
            found = pattern.findall(text)
            if name in ("impact-direct", "seed-list"):
                found = [of for of in found if int(of) > (50 if name == "impact-direct" else 10)]
            if found:
                answers[name][tool] += 1
        bodies = re.findall(r"<definition [^>]*>", text) if tool == "read_definitions" else []
        cut = [head for head in bodies if 'truncated="true"' in head and 'resized="true"' not in head]
        if cut:
            answers["body-truncated"][tool] += 1
    for name, counts in answers.items():
        print(f"base {name}: answers {dict(counts)}")


def main():
    if len(sys.argv) not in (2, 3) or "--help" in sys.argv:
        sys.exit(__doc__)
    tip(sys.argv[1])
    if len(sys.argv) == 3:
        base(sys.argv[2])


main()
