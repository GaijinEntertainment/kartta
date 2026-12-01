#!/usr/bin/env -S python3 -I
"""Checks that every attribute two parity answers files differ in moved by a stated rule.

usage: harness answers attrmove <base.jsonl> <tip.jsonl> --rule [SCOPE:]ATTR=REGEX->TEMPLATE [--rule ...] [--show N] [--quote]
       (a rule may also be [SCOPE:]+ATTR=TEMPLATE, [SCOPE:]-ATTR or <OLD>NEW, below)

The two files are parity.py answers of one plan on two binaries. Calls pair by key, records inside a pair of answers
pair by line (aligned on the attributes no rule names where the line counts differ), and every attribute whose value
differs on a pair is checked against the rules in order; the first rule that accepts it counts it.

A rule:
  ATTR      the attribute, or OLD>NEW for a rename (line>lines: base line="4138", tip lines="4138-5078"); several,
            comma-separated, share one rule (loc,from_loc,to_loc=...).
  SCOPE     optional: the record's element path, as a glob over its tags joined by / and matched at its end
            (callees/match/ref, self_call, impact/*/callees/ref). Without it the rule holds for every record.
  REGEX     must match the whole base value. {@attr} inserts the record's own base attribute, {^tag.attr} that
            attribute of its nearest enclosing <tag>, each as a literal; a :file suffix ({@loc:file}) strips a trailing
            :N or :N-M, leaving the path.
  TEMPLATE  must equal the whole tip value: {1} or {name} is a group of REGEX, {>1} any integer greater than that
            group, and {@attr}, {^tag.attr} and :file as in REGEX. The rule splits at its last ->, so a template holds
            no ->, and every { in a template opens a placeholder.

Three more forms state what a rename does besides moving values:
  [SCOPE:]+ATTR=TEMPLATE  the tip adds ATTR, which the base record lacks, with a value equal to TEMPLATE; TEMPLATE takes
            {@attr} and {^tag.attr} of the base record as above (+truncated=true, +total={@count}). ATTR may be a
            comma-separated list.
  [SCOPE:]-ATTR  the tip drops ATTR, whatever its base value (-reach_band). ATTR may be a comma-separated list.
  <OLD>NEW  the tip names the element OLD as NEW (<excluded>unjudged): each base record and closing tag of OLD is read
            as NEW before the lines are aligned, so a SCOPE names the tip's tags. A text line that quotes the old tag is
            not rewritten and moves outside the rules; compare --mask-text covers it.

Prints the calls paired, per rule how many values it moved (per attribute), and how many values moved outside the
rules: a value no rule accepts, an attribute only one side holds, an attribute order, a record line or a text line
only one side holds, a changed error. The first --show of those are listed by tool, the seq of each side, the element
path and the attribute, with each value as its shape (every run of letters written as a), so no name or path of a
measured tree is printed; --quote prints the call key and the values as they are instead. A call only one side asked
counts as a move outside the rules too. Exit 0 when nothing moved outside the rules, 1 otherwise, 64 on bad usage.
"""
import argparse
import difflib
import fnmatch
import functools
import json
import re
import sys
from collections import Counter

ATTR = re.compile(r'([a-z_]+)="((?:[^"\\]|\\.)*)"')
ELEMENT = re.compile(r'<([A-Za-z_][\w-]*)((?:\s+[a-z_]+="(?:[^"\\]|\\.)*")*)\s*(/?>.*)\Z', re.S)
RULE = re.compile(r"(?:([\w/*]+):)?([a-z_]+(?:>[a-z_]+)?(?:,[a-z_]+(?:>[a-z_]+)?)*)=(.*)\Z", re.S)
PRESENCE = re.compile(r"(?:([\w/*]+):)?([+-])([a-z_]+(?:,[a-z_]+)*)(?:=(.*))?\Z", re.S)
TAG_RULE = re.compile(r"<([A-Za-z_][\w-]*)>([A-Za-z_][\w-]*)\Z")
CONTEXT = r"\{(?:@([a-z_]+)|\^([A-Za-z_][\w-]*)\.([a-z_]+))(:file)?\}"
REGEX_CONTEXT = re.compile(CONTEXT)
TEMPLATE_PART = re.compile(r"\{(?:@([a-z_]+)|\^([A-Za-z_][\w-]*)\.([a-z_]+)|(>?)(\w+))(:file)?\}")
SPAN = re.compile(r":\d+(?:-\d+)?\Z")
LETTERS = re.compile(r"[^\W\d]+")


def context(own, tag, name, path_only, record, ancestors):
    if own:
        value = record.get(own)
    else:
        value = next((attrs[name] for element, attrs in reversed(ancestors) if element == tag and name in attrs), None)
    return SPAN.sub("", value) if value is not None and path_only else value


@functools.lru_cache(maxsize=65536)
def compiled(pattern):
    return re.compile(pattern, re.S)


class Rule:
    """One --rule. `kind` is "value" (ATTR=REGEX->TEMPLATE), "added" (+ATTR=TEMPLATE), "dropped" (-ATTR) or "tag"
    (<OLD>NEW)."""

    def __init__(self, text):
        self.text = text
        self.moved = Counter()
        tag = TAG_RULE.match(text)
        if tag:
            self.kind, self.scope, self.names = "tag", None, [(tag[1], tag[2])]
            return
        presence = PRESENCE.match(text)
        if presence:
            sign, template = presence[2], presence[4]
            if (sign == "+") != (template is not None):
                raise ValueError(f"+ATTR takes =TEMPLATE and -ATTR takes none: {text}")
            self.kind, self.scope = ("added" if sign == "+" else "dropped"), presence[1]
            self.names = [(name, name) for name in presence[3].split(",")]
            # An added value is checked as a value rule whose base value is empty.
            self.regex, self.template = "", template or ""
            for part in TEMPLATE_PART.finditer(self.template):
                if part[5] is not None:
                    raise ValueError(f"+ATTR's template takes only {{@attr}} and {{^tag.attr}}: {text}")
            return
        self.kind = "value"
        match = RULE.match(text)
        if not match or "->" not in match[3]:
            raise ValueError(f"not [SCOPE:]ATTR=REGEX->TEMPLATE: {text}")
        self.scope = match[1]
        self.names = [tuple(name.split(">")) if ">" in name else (name, name) for name in match[2].split(",")]
        self.regex, self.template = match[3].rsplit("->", 1)
        groups = re.compile(REGEX_CONTEXT.sub("x", self.regex))
        for part in TEMPLATE_PART.finditer(self.template):
            group = part[5]
            if group is not None and not (group.isdigit() and int(group) <= groups.groups or group in groups.groupindex):
                raise ValueError(f"template group {{{part[4]}{group}}} names no group of the regex: {text}")
            if part[4] and part[6]:
                raise ValueError(f"{{>{group}}} takes no :file: {text}")

    def holds(self, path):
        return not self.scope or fnmatch.fnmatchcase(path, self.scope) or fnmatch.fnmatchcase(path, "*/" + self.scope)

    def accepts(self, base, tip, record, ancestors):
        def literal(part):
            value = context(part[1], part[2], part[3], part[4], record, ancestors)
            if value is None:
                raise LookupError
            return re.escape(value)

        try:
            pattern = REGEX_CONTEXT.sub(literal, self.regex)
        except LookupError:
            return False
        found = compiled(pattern).fullmatch(base)
        if not found:
            return False
        pieces, bounds, at = [], [], 0
        for part in TEMPLATE_PART.finditer(self.template):
            pieces.append(re.escape(self.template[at:part.start()]))
            at = part.end()
            if part[1] or part[2]:
                value = context(part[1], part[2], part[3], part[6], record, ancestors)
            else:
                value = found[int(part[5]) if part[5].isdigit() else part[5]]
                value = SPAN.sub("", value) if value is not None and part[6] else value
            if value is None:
                return False
            if part[4]:
                if not value.isdigit():
                    return False
                pieces.append(r"(\d+)")
                bounds.append(int(value))
            else:
                pieces.append(re.escape(value))
        pieces.append(re.escape(self.template[at:]))
        tip_found = compiled("".join(pieces)).fullmatch(tip)
        return bool(tip_found) and all(int(value) > bound for value, bound in zip(tip_found.groups(), bounds))


def lines(text, ruled, tags=None):
    """Each line of an answer as (alignment key, tag, attributes, tail, ancestors); a text line has no tag. `tags` maps
    an element name to the one it is read as, for the base side of a tag rename."""
    out, stack = [], []
    for line in text.split("\n"):
        if tags and line.startswith("</") and line[2:-1] in tags and line.endswith(">"):
            line = f"</{tags[line[2:-1]]}>"
        if line.startswith("</"):
            if stack:
                stack.pop()
            out.append(((None, line), None, None, line, ()))
            continue
        element = ELEMENT.match(line) if line.startswith("<") else None
        if not element:
            out.append(((None, line), None, None, line, ()))
            continue
        tag, attrs, tail = element[1], ATTR.findall(element[2]), element[3]
        tag = tags.get(tag, tag) if tags else tag
        key = (tag, tuple(pair for pair in attrs if pair[0] not in ruled), tail)
        out.append((key, tag, attrs, tail, tuple(stack)))
        if tail == ">":
            stack.append((tag, dict(attrs)))
    return out


def load(path):
    calls, seen = {}, Counter()
    for raw in open(path):
        record = json.loads(raw)
        if "key" not in record or "tool" not in record:
            continue
        seen[record["key"]] += 1
        calls[(record["key"], seen[record["key"]])] = record
    return calls


class Report:
    def __init__(self, rules, show, quote):
        self.rules, self.show, self.quote = rules, show, quote
        self.outside = 0
        self.kinds = Counter()

    def other(self, call, what, base, tip, path=""):
        self.outside += 1
        self.kinds[what.split(" ")[0]] += 1
        if self.outside > self.show:
            return
        a, b = call
        where = a["key"] if self.quote else f"seq={a.get('seq')}/{b.get('seq')}"
        shape = (lambda value: value) if self.quote else (lambda value: LETTERS.sub("a", value))
        values = f": {'-' if base is None else shape(base)} -> {'-' if tip is None else shape(tip)}"
        print("  " + " ".join(part for part in (a["tool"], where, path, what) if part) + values)

    def pair(self, call, base_line, tip_line):
        _, tag, base_attrs, base_tail, ancestors = base_line
        _, tip_tag, tip_attrs, tip_tail, _ = tip_line
        if tag is None or tip_tag is None or tag != tip_tag or base_tail != tip_tail:
            if base_line[0] != tip_line[0] or base_tail != tip_tail:
                self.other(call, "line", base_tail if tag is None else tag, tip_tail if tip_tag is None else tip_tag)
            return
        path = "/".join([element for element, _ in ancestors] + [tag])
        base, tip = dict(base_attrs), dict(tip_attrs)
        renamed = {}
        for name, value in base_attrs:
            if tip.get(name) == value:
                continue
            target = self.accepted(name, value, base, tip, renamed, path, ancestors)
            if target:
                renamed[name] = target
            elif name in tip:
                self.other(call, f"value {name}", value, tip[name], path)
            elif not self.present("dropped", name, None, base, path, ancestors):
                self.other(call, f"removed {name}", value, None, path)
        targets = set(renamed.values())
        for name, value in tip_attrs:
            if name not in base and name not in targets and not self.present("added", name, value, base, path,
                                                                              ancestors):
                self.other(call, f"added {name}", None, value, path)
        mapped = [renamed.get(name, name) for name, _ in base_attrs]
        if [name for name in mapped if name in tip] != [name for name, _ in tip_attrs if name in mapped]:
            self.other(call, "order", " ".join(name for name, _ in base_attrs), " ".join(n for n, _ in tip_attrs), path)

    def present(self, kind, name, value, base, path, ancestors):
        """Whether an "added" or "dropped" rule accepts an attribute only one side holds, counting it on that rule."""
        for rule in self.rules:
            if rule.kind != kind or not rule.holds(path) or (name, name) not in rule.names:
                continue
            if kind == "dropped" or rule.accepts("", value, base, ancestors):
                rule.moved[("+" if kind == "added" else "-") + name] += 1
                return True
        return False

    def accepted(self, name, value, base, tip, renamed, path, ancestors):
        """The tip attribute the first rule that accepts the base value moved it to, or None."""
        for rule in self.rules:
            if rule.kind != "value" or not rule.holds(path):
                continue
            for old, new in rule.names:
                if old != name:
                    continue
                if new == name:
                    held = name in tip
                else:
                    held = name not in tip and new in tip and new not in base and new not in renamed.values()
                if held and rule.accepts(value, tip[new], base, ancestors):
                    rule.moved[name if new == name else f"{name}>{new}"] += 1
                    return new
        return None

    def answers(self, call, ruled, tags):
        a, b = call
        if a.get("error") != b.get("error"):
            self.other(call, "error", str(a.get("error")), str(b.get("error")))
        base, tip = lines(a.get("text") or "", ruled, tags), lines(b.get("text") or "", ruled)
        if tags:
            for rule in self.rules:
                if rule.kind == "tag":
                    (old, new), = rule.names
                    rule.moved[f"<{old}>{new}"] += sum(line.startswith("<" + old) and line[len(old) + 1:len(old) + 2]
                                                       in (" ", ">", "/") for line in (a.get("text") or "").split("\n"))
        if len(base) == len(tip) and all(x[0] == y[0] for x, y in zip(base, tip)):
            for x, y in zip(base, tip):
                self.pair(call, x, y)
            return
        matcher = difflib.SequenceMatcher(None, [x[0] for x in base], [y[0] for y in tip], autojunk=False)
        for op, i1, i2, j1, j2 in matcher.get_opcodes():
            if op == "equal" or (op == "replace" and i2 - i1 == j2 - j1):
                for x, y in zip(base[i1:i2], tip[j1:j2]):
                    self.pair(call, x, y)
                continue
            for x in base[i1:i2]:
                self.other(call, "line only-base", x[3] if x[1] is None else x[1], None)
            for y in tip[j1:j2]:
                self.other(call, "line only-tip", None, y[3] if y[1] is None else y[1])


def main():
    if "--help" in sys.argv or "-h" in sys.argv:
        print(__doc__.split("\n\n", 2)[1] + "\n\n" + __doc__.split("\n\n", 2)[2])
        return 0
    parser = argparse.ArgumentParser(usage=__doc__.split("\n\n")[1].removeprefix("usage: "), add_help=False)
    parser.add_argument("base")
    parser.add_argument("tip")
    parser.add_argument("--rule", action="append", required=True)
    parser.add_argument("--show", type=int, default=20)
    parser.add_argument("--quote", action="store_true")
    args = parser.parse_args()
    try:
        rules = [Rule(text) for text in args.rule]
    except (ValueError, re.error) as error:
        print(f"attrmove.py: {error}", file=sys.stderr)
        return 64
    ruled = {name for rule in rules if rule.kind != "tag" for pair in rule.names for name in pair}
    tags = {old: new for rule in rules if rule.kind == "tag" for old, new in rule.names}
    base, tip = load(args.base), load(args.tip)
    report = Report(rules, args.show, args.quote)
    print("outside the rules, first", args.show)
    differing = 0
    for key in base.keys() & tip.keys():
        a, b = base[key], tip[key]
        if a.get("text") == b.get("text") and a.get("error") == b.get("error"):
            continue
        differing += 1
        report.answers((a, b), ruled, tags)
    only_base, only_tip = len(base.keys() - tip.keys()), len(tip.keys() - base.keys())
    report.outside += only_base + only_tip
    if only_base or only_tip:
        report.kinds["one-sided-call"] = only_base + only_tip
    print(f"calls paired={len(base.keys() & tip.keys())} differing={differing} only-base={only_base} "
          f"only-tip={only_tip}")
    for number, rule in enumerate(rules, 1):
        detail = " ".join(f"{name}={count}" for name, count in sorted(rule.moved.items()))
        print(f"rule {number} {rule.text}: moved={sum(rule.moved.values())}" + (f" ({detail})" if detail else ""))
    kinds = " ".join(f"{kind}={count}" for kind, count in sorted(report.kinds.items()))
    print(f"outside the rules: {report.outside}" + (f" ({kinds})" if kinds else ""))
    return 1 if report.outside else 0


sys.exit(main())
