#!/usr/bin/env -S python3 -I
"""One seeded sample of the matches a change moved, drawn over the answers files of several trees at once.

usage: harness answers sample (--pair <base.jsonl> <tip.jsonl> [<root>])... [--tool T]... [--show added|removed]
           [--sample N] [--seed S] [--out FILE]

Each `--pair` names the two answers files of one tree, with the tree's root third to print the source line of each
record sampled. A match is one `<match>` element of an answer, keyed by its `lang=` and its `loc=` (a call
path's `from_loc=` and `to_loc=`), so the matches of a multi-family answer stay apart; in a `grep` answer, one
matched line, keyed by its file and line, with the `<in/>` record that holds it; an answer with neither is one match.
A match's records are its lines but its own `<match>` line and its `<file>` lines, each read with the file it is
listed under; every line of an answer with neither is a record. A match moved when the records of one side are not
those of the other: `--show added`, the default, pools the matches the tip gains a record in, `removed` those it
loses one in. A tree's match pools once per tool, at the first call that moves it, so a symbol the plan asks twice
weighs once; an answer with neither pools once per call. A tree is named by its root, else by the `tree` of the tip's
meta line. Attribute values are read with the escapes an answer writes undone.

Prints each tree's pool per tool, then the whole pool, then N matches (`--sample`, 30 by default) drawn from it with
`--seed` (203 by default): each with its tree, tool and call, its header (its `<match>` line, a `grep` line's
`<file>`, or an answer's first line), and the records it gained or lost. Under a root, each record is followed by the
source line its `at=` names, or the first line of its `loc=` or `lines=`; without one, a record listed under a
`<file>` is followed by that file's path. An `at=` is read in the file of its `caller_loc=` or `path=`, then of
the `<file>` it is listed under, then, on a record of `find_callees` or one with no `loc=`, in the match's file,
else in its `loc=`'s file. A source line past 220 characters ends with ` [cut]`. `--tool`, repeatable, keeps the
calls of those tools; `--sample 0` prints the counts alone; `--out` also writes the sample, an empty file when none
is drawn.
"""

import argparse
import collections
import json
import random
import re
from pathlib import Path

ATTR = re.compile(r'([a-z_]+)="((?:[^"\\]|\\.)*)"')
ESCAPE = re.compile(r"\\(u\{[0-9a-f]+\}|.)")
CONTROL = {"n": "\n", "r": "\r", "t": "\t", "0": "\0"}
GREP_LINE = re.compile(r"(\d+):")


def answers(path):
    """The calls of one answers file by key, in plan order, and the tree its meta line names."""
    calls, tree = {}, None
    with open(path, encoding="utf-8") as lines:
        for line in lines:
            row = json.loads(line)
            if "meta" in row:
                tree = row["meta"].get("tree")
            elif "key" in row and "text" in row:
                calls[row["key"]] = (row["tool"], row["text"])
    return calls, tree


def attributes(line):
    """The attributes of one answer line, each value read back from the escaped form an answer writes it in."""
    return {key: ESCAPE.sub(unescape, value) for key, value in ATTR.findall(line)}


def unescape(found):
    code = found.group(1)
    return chr(int(code[2:-1], 16)) if code.startswith("u{") else CONTROL.get(code, code)


def path_of(loc):
    return loc.rpartition(":")[0]


def first_line(span):
    start = span.rpartition(":")[2].split("-")[0]
    return int(start) if start.isdigit() else None


def matches(tool, text):
    """The matches of one answer by key, in order: the match's own line, its file, and its records, each record a
    line with the path of the `<file>` it is listed under."""
    found = {}
    lines = text.split("\n")
    listed_in = None
    if any(line.startswith("<match ") for line in lines):
        current = None
        for line in lines:
            if line.startswith("<match "):
                attrs = attributes(line)
                ends = attrs.get("loc") or f"{attrs.get('from_loc')}->{attrs.get('to_loc')}"
                current, listed_in = (attrs.get("lang"), ends), None
                found.setdefault(current, [line, path_of(attrs.get("loc") or attrs.get("from_loc") or ""), []])
                if line.endswith("/>"):
                    current = None
            elif line == "</match>":
                current = None
            elif line.startswith("<file "):
                listed_in = attributes(line).get("path")
            elif line == "</file>":
                listed_in = None
            elif current is not None:
                found[current][2].append((listed_in, line))
        return found
    if tool == "grep":
        holder = None
        for line in lines:
            if line.startswith("<file "):
                opened, listed_in, holder = line, attributes(line).get("path"), None
            elif line.startswith("<in "):
                holder = line
            elif listed_in and (number := GREP_LINE.match(line)):
                records = [(listed_in, holder)] if holder else []
                found[(listed_in, number.group(1))] = [opened, listed_in, records + [(listed_in, line)]]
        return found
    found[(None, None)] = [lines[0], "", [(None, line) for line in lines]]
    return found


def moved(gainer, loser):
    """The records of `gainer` that `loser` lacks, counted as a multiset, in `gainer`'s order."""
    left = collections.Counter(loser)
    out = []
    for record in gainer:
        if left[record]:
            left[record] -= 1
        else:
            out.append(record)
    return out


def sources(tool, match_file, record):
    """The (file, line) pairs whose source lines show a record."""
    listed_in, line = record
    attrs = attributes(line)
    at, loc = attrs.get("at"), attrs.get("loc")
    if at:
        file = (path_of(attrs.get("caller_loc", "")) or attrs.get("path") or listed_in
                or (match_file if tool == "find_callees" or not loc else path_of(loc)))
        return [(file, int(n)) for n in at.split(",") if n.isdigit()]
    span = loc or (attrs.get("lines") if listed_in else None)
    start = first_line(span) if span else None
    return [(path_of(loc) if loc else listed_in, start)] if start else []


class Source:
    """The lines of a tree's files, each file read once."""

    def __init__(self, root):
        self.root, self.files = Path(root), {}

    def line(self, file, number):
        if file not in self.files:
            try:
                self.files[file] = (self.root / file).read_text(encoding="utf-8", errors="replace").splitlines()
            except OSError:
                self.files[file] = None
        lines = self.files[file]
        if lines is None:
            return "(no such file under the root)"
        if not 0 < number <= len(lines):
            return f"(past the file's {len(lines)} lines)"
        line = lines[number - 1].strip()
        return line if len(line) <= 220 else line[:220] + " [cut]"


def main():
    parser = argparse.ArgumentParser(usage=__doc__.split("\n\n")[1].removeprefix("usage: "), add_help=False)
    parser.add_argument("--pair", action="append", nargs="+", required=True)
    parser.add_argument("--tool", action="append", default=[])
    parser.add_argument("--show", default="added", choices=["added", "removed"])
    parser.add_argument("--sample", type=int, default=30)
    parser.add_argument("--seed", type=int, default=203)
    parser.add_argument("--out")
    args = parser.parse_args()
    if args.sample < 0:
        parser.error(f"--sample takes 0 or more, not {args.sample}")
    pool, seen, trees = [], set(), []
    for pair in args.pair:
        if len(pair) not in (2, 3):
            parser.error(f"--pair takes <base.jsonl> <tip.jsonl> [<root>], not {len(pair)} paths")
        base_path, tip_path, root = (*pair, None)[:3]
        base, _ = answers(base_path)
        tip, tree = answers(tip_path)
        gainer, loser = (tip, base) if args.show == "added" else (base, tip)
        tree = root or tree or tip_path
        trees.append(tree)
        source = Source(root) if root else None
        for key, (tool, text) in gainer.items():
            if args.tool and tool not in args.tool:
                continue
            if key in loser and loser[key][1] == text:
                continue
            other = matches(tool, loser[key][1]) if key in loser else {}
            for unit, (head, match_file, records) in matches(tool, text).items():
                lines = moved(records, other.get(unit, ["", "", []])[2])
                held = (tree, tool, key if unit == (None, None) else unit)
                if lines and held not in seen:
                    seen.add(held)
                    pool.append((tree, tool, key, head, match_file, lines, source))
    tally = collections.Counter((tree, tool) for tree, tool, *_ in pool)
    for tree in trees:
        counts = " ".join(f"{tool}={n}" for (name, tool), n in sorted(tally.items()) if name == tree)
        print(f"[{tree}] {args.show}: {sum(n for (name, _), n in tally.items() if name == tree)} {counts}".rstrip())
    by_tool = collections.Counter()
    for (_, tool), n in tally.items():
        by_tool[tool] += n
    print(f"pool {args.show}: {len(pool)} " + " ".join(f"{tool}={n}" for tool, n in sorted(by_tool.items())))
    drawn = random.Random(args.seed).sample(pool, min(args.sample, len(pool)))
    if drawn:
        print(f"sample {len(drawn)} of {len(pool)}, seed {args.seed}")
    mark = "+" if args.show == "added" else "-"
    out = []
    for tree, tool, key, head, match_file, lines, source in drawn:
        out += ["", f"[{tree}] {key}", f"  {head}"]
        for record in lines:
            out.append(f"  {mark} {record[1]}")
            if source:
                out += [f"      {file}:{n}: {source.line(file, n)}" for file, n in sources(tool, match_file, record)]
            elif record[0]:
                out.append(f"      in {record[0]}")
    report = "\n".join(out)
    if report:
        print(report)
    if args.out:
        Path(args.out).write_text(report.lstrip("\n") + "\n" if report else "", encoding="utf-8")


if __name__ == "__main__":
    main()
