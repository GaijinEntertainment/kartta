#!/usr/bin/env -S python3 -I
"""Usage: harness answers cutcount <answers.jsonl>

For every read_definitions answer, checks that each <definition> carrying cut_lines="N" holds exactly N body lines
ending with the omitted-bytes mark, and that one without the attribute holds none. Prints the calls, definitions and
marks counted and every mismatch; exits 1 on any mismatch."""
import json
import re
import sys

DEFINITION = re.compile(r'<definition [^>]*?>(.*?)</definition>|<definition [^>]*/>', re.S)
COUNT = re.compile(r'\bcut_lines="(\d+)"')
MARK = re.compile(r' \[\.\.\. omitted (\d+) bytes\]$', re.M)


def main(path):
    calls = moved_calls = definitions = cut_definitions = marks = bad = 0
    omitted = 0
    with open(path, encoding="utf-8") as answers:
        for line in answers:
            record = json.loads(line)
            if record.get("tool") != "read_definitions" or not record.get("text"):
                continue
            calls += 1
            moved = False
            for match in DEFINITION.finditer(record["text"]):
                definitions += 1
                head = match.group(0).split(">", 1)[0]
                count = COUNT.search(head)
                expected = int(count.group(1)) if count else 0
                found = MARK.findall(match.group(1) or "")
                if expected:
                    cut_definitions += 1
                    moved = True
                marks += len(found)
                omitted += sum(int(n) for n in found)
                if len(found) != expected:
                    bad += 1
                    print(f"MISMATCH seq={record.get('seq')} cut_lines={expected} marks={len(found)}: {head[:160]}")
            moved_calls += moved
    print(f"calls={calls} calls_with_cuts={moved_calls} definitions={definitions} cut_definitions={cut_definitions} "
          f"marks={marks} omitted_bytes={omitted} mismatches={bad}")
    return 1 if bad else 0


if __name__ == "__main__":
    if len(sys.argv) != 2 or "--help" in sys.argv:
        sys.exit(__doc__)
    sys.exit(main(sys.argv[1]))
