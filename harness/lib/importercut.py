#!/usr/bin/env -S python3 -I
"""Check that every find_importers answer two parity runs differ on is the limit's cut of the base answer.

usage: harness answers importercut <base.jsonl> <tip.jsonl> [limit]
For each call both runs share, counts the calls per tool that differ. For find_importers, checks that the base held
more than <limit> (default 200) <file/> records, that the tip's envelope is the base's plus shown="<limit>", that the
note lines stay, that the tip lists the base's first <limit> records in order, and that the cut line closes the list.
Prints counts and the keys of failures, no name or path.
"""
import json
import re
import sys
from collections import Counter

CUT_LINE = "the limit cut this list - a higher limit lists the rest"


def load(path):
    calls = {}
    for line in open(path):
        record = json.loads(line)
        if "key" in record:
            calls[record["key"]] = record
    return calls


def pure_cut(base, tip, limit):
    old, new = base.splitlines(), tip.splitlines()
    records = [line for line in old if line.startswith("<file ")]
    kept = [line for line in new if line.startswith("<file ")]
    notes = [line for line in old if line.startswith("<note>")]
    new_notes = [line for line in new if line.startswith("<note>")]
    head = re.sub(rf' shown="{limit}"', "", new[0], count=1)
    return (
        len(records) > limit
        and f' shown="{limit}"' in new[0]
        and head == old[0]
        and notes == new_notes
        and kept == records[:limit]
        and new[-2:] == [CUT_LINE, "</importers>"]
    )


def main():
    if len(sys.argv) not in (3, 4) or "--help" in sys.argv:
        sys.exit(__doc__)
    limit = int(sys.argv[3]) if len(sys.argv) > 3 else 200
    base, tip = load(sys.argv[1]), load(sys.argv[2])
    differing, passed, past, failures = Counter(), 0, 0, []
    shared = base.keys() & tip.keys()
    for key in shared:
        old, new = base[key], tip[key]
        if old["tool"] == "find_importers" and old.get("text", "").count("\n<file ") > limit:
            past += 1
        if old.get("text") == new.get("text") and old.get("error") == new.get("error"):
            continue
        differing[old["tool"]] += 1
        if (old["tool"] == "find_importers" and old.get("error") == new.get("error")
                and pure_cut(old["text"], new["text"], limit)):
            passed += 1
        else:
            failures.append(key)
    print(f"shared={len(shared)} only_base={len(base.keys() - tip.keys())} only_tip={len(tip.keys() - base.keys())}")
    print(f"find_importers base answers past {limit}: {past}")
    for tool, count in sorted(differing.items()):
        print(f"differ {tool}: {count}")
    print(f"pure cuts: {passed}; failures: {len(failures)}")
    for key in failures[:10]:
        print("  fail", key)
    sys.exit(1 if failures or past != passed else 0)


main()
