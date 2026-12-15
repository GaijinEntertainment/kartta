"""Every unbound row a change removes, read against the source.

usage: removed.py <base.tsv> <tip.tsv> <tree-root>

A row is `reason, path:line, caller, callee, receiver`, each field escaped as the `unbound` bin's header says. Each
removed row is sorted into: `new` when the site's line, or a line up to 3 above it, writes `new` of the receiver's last
name and the tip keeps that class's own row; `explicit` when the line writes `::__construct(`; `other` for the rest,
which is a defect of the change. Prints the tally and each explicit and other row.
"""
import collections
import pathlib
import re
import sys


UNESCAPES = {"\\\\": "\\", "\\t": "\t", "\\n": "\n", "\\r": "\r"}


def unescaped(field):
    return re.sub(r"\\[\\tnr]", lambda match: UNESCAPES[match.group()], field)


def rows(path):
    return collections.Counter(pathlib.Path(path).read_text(errors="replace").splitlines())


base, tip, root = sys.argv[1], sys.argv[2], pathlib.Path(sys.argv[3])
base_rows, tip_rows = rows(base), rows(tip)
removed = list((base_rows - tip_rows).elements())
added = list((tip_rows - base_rows).elements())
kept = set()
for row in tip_rows:
    fields = row.split("\t")
    if len(fields) == 5:
        kept.add((fields[1], fields[2], fields[3], fields[4]))

tally = collections.Counter()
callees = collections.Counter()
listed = []
for row in removed:
    reason, site, caller, callee, receiver = row.split("\t")
    path, line = site.rsplit(":", 1)
    line = int(line)
    lines = (root / unescaped(path)).read_text(errors="replace").splitlines()
    text = lines[line - 1] if line <= len(lines) else ""
    last = receiver.rsplit("\\", 1)[-1]
    callees[(reason, callee, receiver.startswith("\\"))] += 1
    near = "\n".join(lines[max(0, line - 4) : line])
    if re.search(r"::\s*__construct\s*\(", text) and not re.search(r"\bnew\b", text):
        kind = "explicit"
    elif (site, caller, last, receiver) in kept and re.search(r"(?i)\bnew\b", near):
        kind = "new"
    else:
        kind = "other"
    tally[kind] += 1
    if kind != "new":
        listed.append(f"{kind}\t{row}\t{text.strip()[:100]}")

print(f"removed={len(removed)} added={len(added)} {dict(tally)}")
print(dict(callees))
print("\n".join(listed))
