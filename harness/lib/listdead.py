#!/usr/bin/env -S python3 -I
"""What find_unused lists on a tree, one TSV row per listed definition.

usage: harness unused list <kartta-mcp> <tree> <language,language...> <out.tsv> [--threads N]

Columns: kind, qn, path, line, name, used_elsewhere. The first row is `#` and the answer's <unused> and <excluded> lines.
"""

import argparse
import html
import os
import re
import subprocess
import sys

PARITY = [os.environ["HARNESS"], "parity"]
ATTR = re.compile(r'([a-z_]+)="([^"]*)"')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("tree")
    parser.add_argument("languages")
    parser.add_argument("out")
    parser.add_argument("--threads", default="4")
    args = parser.parse_args()
    query = '{"languages":[%s],"limit":10000000}' % ",".join(f'"{name}"' for name in args.languages.split(","))
    done = subprocess.run([*PARITY, "call", args.binary, args.tree, "find_unused", query, "--threads", args.threads],
                          capture_output=True, text=True, check=True)
    if "\nERROR " in "\n" + done.stdout:
        sys.exit(f"find_unused failed: {done.stdout.split('ERROR ', 1)[1].splitlines()[0][:300]}")
    head, rows, tally = [], [], {}
    for line in done.stdout.splitlines():
        if line.startswith("<unused") or line.startswith("<excluded"):
            head.append(line)
        if not line.startswith("<symbol"):
            continue
        record = {key: html.unescape(value) for key, value in ATTR.findall(line)}
        path, _, span = record["loc"].rpartition(":")
        start = span.split("-")[0]
        kind = record["kind"]
        tally[kind] = tally.get(kind, 0) + 1
        rows.append("\t".join([kind, record.get("qn", record["name"]), path, start, record["name"],
                               record.get("name_used_elsewhere", "false")]))
    with open(args.out, "w") as out:
        out.write("# " + " ".join(head) + "\n")
        out.write("\n".join(rows) + "\n")
    print(args.tree, " ".join(head))
    print(sorted(tally.items()))


main()
