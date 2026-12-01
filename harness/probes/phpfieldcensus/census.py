#!/usr/bin/env -S python3 -I
"""Size what a read across files reaches: `$this->x` calls with an empty receiver, by what a parent or trait says of x.

usage: (cd <root> && rg --files --hidden -g '*.php' -g '!.git' . | xargs -n 200 <probe-extract-bin> 2>&1) \
    | census.py <out.tsv>

The bin is `extract` with census-1.sub and census-2.sub applied. Prints a tally; <out.tsv> holds one row per site.
"""
import collections
import re
import sys

OUT = sys.argv[1]
files = {}
pending = []


def close(path):
    global pending
    files[path] = pending
    pending = []


for raw in sys.stdin:
    line = raw.rstrip("\n")
    if line.startswith("PROBE-"):
        pending.append(line.split("\t"))
    elif line.endswith(" (php):"):
        close(line[: -len(" (php):")].removeprefix("./"))

classes = collections.defaultdict(list)  # qn lower -> [(path, kind, parents)]
fields = collections.defaultdict(list)  # (class qn lower, prop) -> [(path, class, how)]
members = collections.defaultdict(list)  # (class qn lower, prop) -> [(path, exported)]
methods = collections.defaultdict(set)  # class qn lower -> method names lower
calls = []
scoped = []
kinds = {"Class", "Interface", "Trait", "Enum"}
for path, rows in files.items():
    for row in rows:
        tag = row[0]
        if tag == "PROBE-SYM":
            kind, qn, exported, _line, parents = row[1:]
            if kind in kinds:
                classes[qn.lower()].append((path, kind, [p for p in parents.split(",") if p]))
            elif "::" in qn:
                owner, member = qn.rsplit("::", 1)
                if kind == "Method":
                    methods[owner.lower()].add(member.lower())
                elif kind == "Field":
                    members[(owner.lower(), member)].append((path, exported == "true"))
        elif tag == "PROBE-FIELD":
            fields[(row[1].lower(), row[2])].append((path, row[3], row[4]))
        elif tag == "PROBE-CALL":
            calls.append((path, *row[1:]))
        elif tag == "PROBE-SCOPED":
            scoped.append((path, *row[1:]))


def definition(qn, path):
    defs = classes.get(qn.lower(), [])
    for d in defs:
        if d[0] == path:
            return d
    return defs[0] if defs else None


def ancestors(qn, path):
    """Nearest first; (qn, path, kind, parent-chain-is-only-traits)."""
    seen = {qn.lower()}
    level = [(qn, path, True)]
    while level:
        following = []
        for name, where, via_traits in level:
            d = definition(name, where)
            if not d:
                continue
            for parent in d[2]:
                if parent.lower() in seen:
                    continue
                seen.add(parent.lower())
                pd = definition(parent, d[0])
                if pd:
                    trait = pd[1] == "Trait"
                    yield parent, pd[0], pd[1], via_traits and trait
                    following.append((parent, pd[0], via_traits and trait))
                else:
                    yield parent, None, "outside", False
        level = following


def in_file(store, key, path):
    rows = store.get(key, [])
    return [row for row in rows if row[0] == path] or rows


def holds(cls, method, path):
    cls = cls.lstrip("\\")
    if method.lower() in methods.get(cls.lower(), ()):
        return True
    return any(method.lower() in methods.get(a[0].lower(), ()) for a in ancestors(cls, path))


def read_above(owner, prop, path):
    """(class, how, declarer, private-above) of the nearest type above owner with an entry or a member of prop."""
    for name, where, kind, copied in ancestors(owner, path):
        if where is None:
            continue
        low = name.lower()
        entries = in_file(fields, (low, prop), where)
        member = in_file(members, (low, prop), where)
        private = any(not row[1] for row in member) and not copied
        if private:
            return ("-", "private-above", name)
        if entries:
            _, cls, how = entries[0]
            return (cls, how, name)
        if member:
            return ("-", "declared-untyped-above", name)
    return None


tally = collections.Counter()
rows = []
for path, owner, prop, callee, line, receiver in calls:
    if receiver not in ("-", ""):
        continue
    own = in_file(fields, (owner.lower(), prop), path)
    own = [row for row in own if row[0] == path]
    if own and own[0][2] != "none":
        tally[("own-read", "-")] += 1
        continue
    d = definition(owner, path)
    kind = d[1] if d else "?"
    state = "own-none" if own else "own-absent"
    if not own and any(row[0] == path for row in members.get((owner.lower(), prop), [])):
        state = "own-declared"
    above = read_above(owner, prop, path)
    outside = any(a[1] is None for a in ancestors(owner, path))
    if above is None:
        verdict = "trait-site" if kind == "Trait" else ("parent-outside" if outside else "nothing-above")
        cls = "-"
    else:
        cls, how, declarer = above
        if how in ("typed", "written"):
            spelled = cls
            if cls.lower() in ("self", "static"):
                spelled = "\\" + declarer
            if cls.lower() == "parent":
                dd = definition(declarer, path)
                spelled = "\\" + (dd[2][0] if dd and dd[2] else declarer)
            found = definition(spelled.lstrip("\\"), path)
            if not found:
                verdict = how + ":class-outside"
            elif holds(spelled, callee, found[0]):
                verdict = how + ":holds-method"
            else:
                verdict = how + ":no-method"
            cls = spelled
        else:
            verdict = how
    tally[(state, verdict)] += 1
    rows.append((state, verdict, path, line, owner, prop, callee, cls))

print("scoped-other:", len(scoped))
stally = collections.Counter()
srows = []
for path, open_, kind, spelled, access, callee, line in scoped:
    stally[spelled.lower() if kind == "relative_scope" else kind] += 1
    srows.append((kind, path, line, open_, access, callee, spelled))
print(dict(stally))
for row in srows:
    print("  ", *row)
print("own-state verdict count (sites)")
for key, count in sorted(tally.items(), key=lambda item: -item[1]):
    print(*key, count)
print("total empty-receiver field calls", sum(tally.values()))
with open(OUT, "w") as out:
    for row in sorted(rows):
        out.write("\t".join(map(str, row)) + "\n")
