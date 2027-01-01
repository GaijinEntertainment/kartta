"""usage: harness answers classify <base.jsonl> <tip.jsonl> [<base.jsonl> <tip.jsonl>...]
                                 [--delta <base.tsv> <tip.tsv>]... [--symbols]
Per tool, sorts the calls whose answers differ: `added` when the tip holds every base line once counts are dropped and
only adds lines, `through` when every added line is a through= caller, `lost` when a base line is gone; prints the
lost lines' calls. Several answers pairs, one per tree, add up; a call is matched only inside its own pair.

--delta reads an `edges` or `sites` dump of each side, the two files `edges delta` takes, and sorts a call `delta`
when each line it gains or loses, counts dropped, is a closing tag, a record that names an added pair, or a lost
`<unresolved/>` record an added pair replaces. A pair is added when the tip dump holds it and the base does not, keyed
as `edges delta` keys it, so a moved `edges` call line adds no pair. A record names a pair when its loc= starts at
either end's file and line and one of its at= lines is the pair's call line; a lines= record, which names no file,
matches by its start, an at= line and its name. An `<unresolved/>` record is replaced when an added `edges` pair's call
line is its at= and its name ends the callee's qualified name, and the caller is the one its caller_loc starts at or,
without one, the one whose name ends as the answer's of= does. Pass one --delta per family and tree: they pool, so a
pair of one tree can mark a record of another that names the same file, lines and name. The calls the delta leaves
print their other lines, in place of the lost lines' calls.

--symbols prints, in place of the table, each symbol a call asks about (its name or names, find_symbols' query, and
find_call_path's from and to) whose answer gained a line in any pair, a line the delta does not mark under --delta, as
`<symbol> <answers> <tools>`, tab-separated; <answers> counts the answers, one per call and pair, that gained one."""
import argparse
import collections
import json
import re
import sys

from delta import cells

COUNTS = re.compile(
    r' (callers|callees|reach|reach_files|reach_band|shown|of|count|footprint|footprint_files|unexpanded|hops|'
    r'truncated|omitted|more|consumers|tests|entries|generated|passed_over|ambiguous|at_depth_bound|found|'
    r'passed_over_from|confidence|total|turned_away|below_confidence|excluded|unresolved|one_edit)="[^"]*"'
)
ITEM = ("<ref", "<seed", "<symbol", "<hop", "<step")
ATTRIBUTE = re.compile(r' (\w+)="([^"]*)"')
NAME_PART = re.compile(r"[^\W\d]\w*|\$\w*")


def load(path):
    answers = {}
    for line in open(path):
        row = json.loads(line)
        if "key" in row:
            answers[row["key"]] = (row["tool"], row.get("text", ""), bool(row.get("error")))
    return answers


def last_name(qualified):
    """The last name of a qualified name, past the template arguments it ends with: `f` of `ns::f<int>`."""
    depth = 0
    for at in range(len(qualified) - 1, -1, -1) if qualified.endswith(">") else ():
        depth += {">": 1, "<": -1}.get(qualified[at], 0)
        if not depth:
            qualified = qualified[:at]
            break
    parts = NAME_PART.findall(qualified)
    return parts[-1] if parts else qualified


def start(span):
    """The file and first line of a `file:start[-end]` span."""
    file, _, lines = span.rpartition(":")
    return file, lines.partition("-")[0]


class Delta:
    """The added pairs of every dump pair, keyed as the answer records that name them."""

    def __init__(self, dumps):
        self.ends, self.local, self.calls = set(), set(), collections.defaultdict(set)
        self.added = 0
        for base, tip in dumps:
            held = {key for key, _ in self.rows(base)}
            added = {key: line for key, line in self.rows(tip) if key not in held}
            self.added += len(added)
            for key, line in added.items():
                caller_file, caller, caller_line, callee_file, callee, callee_line = key[:6]
                for file, name, first in ((caller_file, caller, caller_line), (callee_file, callee, callee_line)):
                    self.ends.add((file, first, line))
                    self.local.add((first, line, last_name(name)))
                if len(key) == 6:
                    self.calls[line, last_name(callee)].add((caller_file, caller_line, last_name(caller)))

    @staticmethod
    def rows(path):
        """Each row's key as `edges delta` keys it (a `sites` row's with its line and access) and its call line."""
        with open(path, encoding="utf-8") as handle:
            for line in handle:
                parts = cells(line)
                if len(parts) == 9 and parts[8] in ("read", "write", "update"):
                    sys.exit(f"{path}: a `sites` dump without the kind column, written before it; dump it again")
                if len(parts) in (8, 9):
                    yield tuple(parts[:6]), parts[7]
                elif len(parts) == 10:
                    yield (*parts[:6], parts[7], parts[8]), parts[7]

    def gained(self, line):
        """Whether a line the tip gained is a closing tag or a record that names an added pair."""
        if line.startswith("</"):
            return True
        attributes = dict(ATTRIBUTE.findall(line))
        ats = attributes.get("at", "").split(",")
        if "loc" in attributes:
            file, first = start(attributes["loc"])
            return any((file, first, at) in self.ends for at in ats)
        if "lines" in attributes:
            first, name = attributes["lines"].partition("-")[0], last_name(attributes.get("name", ""))
            return any((first, at, name) in self.local for at in ats)
        return False

    def lost(self, line, root):
        """Whether a line the tip lost is a closing tag or an `<unresolved/>` record an added pair replaces, in an
        answer whose of= names `root`."""
        if line.startswith("</"):
            return True
        if not line.startswith("<unresolved "):
            return False
        attributes = dict(ATTRIBUTE.findall(line))
        callers = self.calls.get((attributes.get("at"), last_name(attributes.get("name", ""))), ())
        if "caller_loc" not in attributes:
            return any(name == root for _, _, name in callers)
        return any((file, first) == start(attributes["caller_loc"]) for file, first, _ in callers)


def record_lines(text):
    return collections.Counter(COUNTS.sub("", line).removesuffix("/>").removesuffix(">") for line in text.splitlines())


def symbols(tool, args):
    named = {"find_call_path": ("from", "to"), "find_symbols": ("query",)}.get(tool, ("name",))
    return [args[side] for side in named if side in args] + list(args.get("names", []))


parser = argparse.ArgumentParser(prog="harness answers classify")
parser.add_argument("answers", nargs="+", metavar="<base.jsonl> <tip.jsonl>")
parser.add_argument("--delta", action="append", nargs=2, default=[], metavar=("<base.tsv>", "<tip.tsv>"))
parser.add_argument("--symbols", action="store_true")
options = parser.parse_args()
if len(options.answers) % 2:
    parser.error("answers files come in pairs: <base.jsonl> <tip.jsonl>")
delta = Delta(options.delta) if options.delta else None
tally = collections.Counter()
lost = []
left = []
marked = collections.Counter()
gainers = collections.defaultdict(lambda: [0, set()])
for base_path, tip_path in zip(options.answers[::2], options.answers[1::2]):
    base, tip = load(base_path), load(tip_path)
    for key, (tool, text, error) in base.items():
        if key not in tip:
            tally[tool, "one-sided"] += 1
            continue
        other, other_error = tip[key][1:]
        if text == other:
            if error != other_error:
                tally[tool, "error"] += 1
            continue
        a, b = record_lines(text), record_lines(other)
        new = b - a
        if options.symbols:
            if any(not (delta and delta.gained(line)) for line in new):
                for symbol in dict.fromkeys(symbols(tool, json.loads(key.partition(" ")[2]))):
                    gainers[symbol][0] += 1
                    gainers[symbol][1].add(tool)
            continue
        gone = a - b
        if delta:
            root = last_name(dict(ATTRIBUTE.findall(text.partition("\n")[0])).get("of", ""))
            gains = {line: delta.gained(line) for line in new}
            losses = {line: delta.lost(line, root) for line in gone}
            unmarked = [f"+ {line}" for line, held in gains.items() if not held]
            unmarked += [f"- {line}" for line, held in losses.items() if not held]
            marked["gained"] += sum(held and not line.startswith("</") for line, held in gains.items())
            marked["unresolved"] += sum(held and line.startswith("<unresolved ") for line, held in losses.items())
            if unmarked:
                left.append((tool, key, len(unmarked), unmarked[:4]))
            elif gone or new:
                tally[tool, "delta"] += 1
                continue
        gone = collections.Counter({line: n for line, n in gone.items() if line.startswith(ITEM)})
        if gone:
            tally[tool, "lost"] += 1
            if not delta:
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
if options.symbols:
    for symbol, (answers, tools) in sorted(gainers.items()):
        print(f"{symbol}\t{answers}\t{','.join(sorted(tools))}")
    raise SystemExit(0)
for (tool, kind), n in sorted(tally.items()):
    print(f"{tool:20} {kind:10} {n}")
if delta:
    print(f"delta: {delta.added} added pairs; lines marked: gained={marked['gained']} "
          f"unresolved={marked['unresolved']}; calls left={len(left)}")
    for tool, key, count, unmarked in left:
        print(f"== {tool} left={count} {key[:160]}")
        for line in unmarked:
            print("   ", line[:220])
else:
    for tool, key, lines, gone, new in lost:
        print(f"== {tool} gone={gone} new={new} {key[:160]}")
        for line in lines:
            print("   ", line[:220])
