#!/usr/bin/env -S python3 -I
"""Check that every answer two parity runs share and that differs is a cap's cut of the base answer.

usage: harness answers capcheck <base.jsonl> <tip.jsonl>
For each differing call of file_outline, find_callers, find_references and impact_of_edit, checks that the base answer
held more than the cap, that the tip keeps every count the base carries, that the tip lists the base's first records up
to the cap, in order, and that the tip carries the line of each cut list. Prints per tool the differing calls, those
that pass, and the first failures; exit 1 when any differing call is not a cut. Prints no name or path.
"""
import json
import re
import sys

OUTLINE, CALLERS, FILE_SCOPE, IMPACT = 100, 100, 50, 10
CUT_LINE = "the limit cut this list - a higher limit lists the rest"
FILE_SCOPE_CUT = "a fixed cap cut these file_scope records"
ADDED = re.compile(r' (shown|file_scope_shown)="\d+"')


def load(path):
    calls = {}
    for line in open(path):
        record = json.loads(line)
        if "key" in record:
            calls[record["key"]] = record
    return calls


def strip(line):
    return ADDED.sub("", line)


def check_outline(base, tip):
    records = [line for line in base.splitlines() if line.startswith("<symbol ")]
    kept = [line for line in tip.splitlines() if line.startswith("<symbol ")]
    head_base, head_tip = base.splitlines()[0], tip.splitlines()[0]
    return (len(records) > OUTLINE and strip(head_tip) == head_base and kept == records[:OUTLINE]
            and CUT_LINE in tip)


def matches(text):
    return [chunk.split("\n</match>")[0] for chunk in text.split("\n<match ")[1:]]


def check_callers(base, tip, tool):
    old_matches, new_matches = matches(base), matches(tip)
    if len(old_matches) != len(new_matches):
        return False
    for old, new in zip(old_matches, new_matches):
        old_lines, new_lines = old.splitlines(), new.splitlines()
        if strip(new_lines[0]) != old_lines[0]:
            return False
        refs = [line for line in old_lines if line.startswith("<ref ")]
        scope = [line for line in old_lines if line.startswith("<file_scope ")]
        new_refs = [line for line in new_lines if line.startswith("<ref ")]
        new_scope = [line for line in new_lines if line.startswith("<file_scope ")]
        if tool == "find_callers" and new_refs != refs[:CALLERS]:
            return False
        if tool == "find_references" and new_refs != refs:
            return False
        if new_scope != scope[:FILE_SCOPE]:
            return False
    refs_cut = tool == "find_callers" and any(
        len([line for line in old.splitlines() if line.startswith("<ref ")]) > CALLERS for old in old_matches)
    scope_cut = any(len([line for line in old.splitlines() if line.startswith("<file_scope ")]) > FILE_SCOPE
                    for old in old_matches)
    return ((refs_cut or scope_cut) and (not refs_cut or CUT_LINE in tip)
            and (not scope_cut or FILE_SCOPE_CUT in tip))


def symbol_blocks(text):
    blocks = []
    for chunk in text.split("\n<symbol ")[1:]:
        for end in ("\n</symbol>", "\n" + CUT_LINE, "\n<includes "):
            chunk = chunk.split(end)[0]
        blocks.append(chunk)
    return blocks


def file_lists(text):
    found = {}
    for tag in ("includes", "included-by"):
        match = re.search(rf'<{tag} count="(\d+)"[^>]*?(/?)>(.*?)(?:</{tag}>|$)', text, re.S)
        if match:
            files = re.findall(r'<file path="[^"]*"/>', match.group(3)) if not match.group(2) else []
            found[tag] = (int(match.group(1)), files)
    return found


def check_impact(base, tip):
    if strip(tip.splitlines()[0]) != base.splitlines()[0]:
        return False
    old_blocks = symbol_blocks(base)
    if symbol_blocks(tip) != old_blocks[:IMPACT]:
        return False
    old_lists, new_lists = file_lists(base), file_lists(tip)
    for tag, (count, files) in old_lists.items():
        new_count, new_files = new_lists.get(tag, (None, None))
        if new_count != count or new_files != files[:IMPACT]:
            return False
    cut = len(old_blocks) > IMPACT or any(count > IMPACT for count, _ in old_lists.values())
    return cut and CUT_LINE in tip


def main():
    if len(sys.argv) != 3 or "--help" in sys.argv:
        sys.exit("usage: harness answers capcheck <base.jsonl> <tip.jsonl>\n" + __doc__)
    base, tip = load(sys.argv[1]), load(sys.argv[2])
    tally = {}
    for key, old in base.items():
        new = tip.get(key)
        tool = old.get("tool")
        if new is None or (new["text"], bool(new.get("error"))) == (old["text"], bool(old.get("error"))):
            continue
        if bool(new.get("error")) != bool(old.get("error")):
            passed = False
        elif tool == "file_outline":
            passed = check_outline(old["text"], new["text"])
        elif tool in ("find_callers", "find_references"):
            passed = check_callers(old["text"], new["text"], tool)
        elif tool == "impact_of_edit":
            passed = check_impact(old["text"], new["text"])
        else:
            passed = False
        differ, good, failed = tally.get(tool, (0, 0, []))
        tally[tool] = (differ + 1, good + passed, failed if passed else failed + [old["seq"]])
    for tool, (differ, good, failed) in sorted(tally.items()):
        print(f"{tool:16} differ={differ} cut_only={good} other={differ - good} first_seqs={failed[:5]}")
    sys.exit(1 if any(failed for _, _, failed in tally.values()) else 0)


main()
