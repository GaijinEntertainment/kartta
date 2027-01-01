#!/usr/bin/env -S python3 -I
"""Compare two dumps of `edges` or `sites`: pairs added, removed, and moved between confidences; sample each kind.

usage: harness edges delta <base.tsv> <head.tsv> [--show POOL[,POOL...]|all] [--sample N] [--tier T] [--root TREE]
                [--brief] [--by-target N] [--by-caller N] [--caller-path REGEX] [--caller-skip REGEX]
                [--callee-path REGEX] [--target REGEX]
                [--unbound] [--seed S] [--context BIN] [--defs BASE_DEFS HEAD_DEFS]

An `edges` row ends with its target's kind in a ninth column, and a `sites` row with the use's access and the target's
kind in a ninth and a tenth; an `implementors` or `includes` row holds eight, and a `sites` dump written before the
kind column is refused. A `sites` row is keyed by its line and access as well, so each site compares on its own; the
kind keys no row. An `edges` pair is keyed without its call line, so the first line counts the rows, each a pair at
one line of its dump, beside the pairs: a call line dropped from a pair that keeps another is a removed row alone.
A sampled removed pair lists what its line binds in head, an added one what its line bound in
base, under any caller of that file, so a pair whose caller was renamed shows its new caller. --root prints each
sampled pair's source line from the tree; an `includes` pair, which records no line, prints the first line of the
including file that names the included file's name, with its number. --sample N with N past the pool prints all of it.
--unbound narrows the removed pool, for --by-target and --sample, to the pairs whose line binds nothing in head.
A renamed pair is an added pair that takes a removed pair's place: at one call line, under a caller and a target that
each kept its file and definition line, one name or both changed; it counts in added and removed as well, and a
sampled one shows the removed pair it replaces unless --brief.
--defs takes each side's `defs` dump, and splits the removed pairs whose line binds the same target under another caller
by where the new caller's span sits against the old one's: the same span, enclosing it, as when a closure's calls move
to the function around it, elsewhere, or unknown where a dump lacks either caller. It also counts the added and removed
pairs whose selected definition, a `sites` row's target or an `edges` row's caller, shares its file, name and start line
with another definition on either side, which the dump selected as one, and marks each sampled one `[shares its line]`:
such a pair can move when the selection does, with no change in what the graph holds.
--sample, --by-target and --by-caller draw from each --show pool in turn: `added`, `removed`, `moved` or `renamed`,
a comma-separated list of them, or `all`, `added` by default. Each pool's sample opens with a line naming that pool, its
size and how many it drew, and draws as a call with that pool alone would.
--context BIN, with --root, runs BIN, the `extract` bin (`dump one <rev> --bin extract --print-bin`), with --rows over
the caller's and the target's file of each sampled pair, and prints under the pair what binds it: each call or local
call (a use, in a `sites` dump) its line makes of the target's name, with the receiver's type as the extraction spells
it, type arguments included, the target's signature and parents, an extension method's first parent being the type its
`this` extends, and, for a member, the signature and parents of its owner, which a target file that does not declare the
owner says.
"""

import argparse
import random
import re
import subprocess
import sys
from collections import Counter
from pathlib import Path

# constraint: a `sites` row of nine columns holds its access last, which no kind label but `type` spells
ACCESSES = ("read", "write", "update")
UNESCAPES = {"\\\\": "\\", "\\t": "\t", "\\n": "\n", "\\r": "\r"}
CONTROLS = str.maketrans({"\t": "\\t", "\n": "\\n", "\r": "\\r"})


def unescaped(field):
    """A dump's cell as the source spells it, read back from the escapes `crates/edges/src/family.rs` states."""
    return re.sub(r"\\[\\tnr]", lambda match: UNESCAPES[match.group()], field)


def cells(line):
    """A dump's row, each of its cells read back from its escapes."""
    row = line.rstrip("\n").split("\t")
    return [unescaped(cell) for cell in row] if "\\" in line else row


def load(path, rows=None):
    """The pairs of a dump, each with its confidence and one of its lines; `rows`, if given, gains each (pair, line)
    of an `edges` dump, whose key holds no line."""
    edges = {}
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            parts = cells(line)
            if len(parts) == 9 and parts[8] in ACCESSES:
                sys.exit(f"{path}: a `sites` dump without the kind column, written before it; dump it again")
            if len(parts) in (8, 9):
                key = tuple(parts[:6])
            elif len(parts) == 10:
                key = (*parts[:6], parts[7], parts[8])
            else:
                continue
            at = int(parts[7])
            edges[key] = (int(parts[6]), at)
            if rows is not None and len(key) == 6:
                rows.add((key, at))
    return edges


def fmt(key, confidence, line):
    caller_file, caller, _, callee_file, callee, callee_line = key[:6]
    access = f" {key[7]}" if len(key) == 8 else ""
    text = f"{confidence:>3} {caller_file}:{line} {caller} ->{access} {callee} @ {callee_file}:{callee_line}"
    return text.translate(CONTROLS)


def by_site(edges):
    """Each call line's pairs, by the caller's file and the line, so a pair whose caller was renamed still shows."""
    sites = {}
    for key, (confidence, line) in edges.items():
        sites.setdefault((key[0], line), []).append(fmt(key, confidence, line))
    return sites


def targets(there):
    """What a site binds on the other side, five at most: a minified bundle's one line binds thousands."""
    if not there:
        return "nothing at that line"
    return " | ".join(there[:5]) + (f" | ({len(there) - 5} more)" if len(there) > 5 else "")


def source_line(root, path, line):
    try:
        with open(f"{root}/{path}", encoding="utf-8", errors="replace") as handle:
            for number, text in enumerate(handle, 1):
                if number == line:
                    return text.strip()[:160]
    except OSError:
        pass
    return "?"


INCLUDE_WORD = re.compile(r"\b(include|require|import|use)")


def pair_line(root, key, line):
    """The source line a sampled pair names. An `includes` pair records no line (the engine keeps none), so it is the
    first line of the including file that names the included file's name, a line with an include word first, as
    `<number>: <text>`."""
    if key[1] != "includes":
        return source_line(root, key[0], line)
    name, named = key[3].rsplit("/", 1)[-1], None
    try:
        with open(f"{root}/{key[0]}", encoding="utf-8", errors="replace") as handle:
            for number, text in enumerate(handle, 1):
                if name in text:
                    found = f"{number}: {text.strip()[:160]}"
                    if INCLUDE_WORD.search(text):
                        return found
                    named = named or found
    except OSError:
        pass
    return named or "?"


NAME_END = re.compile(r"[^.:#\\]+$")
TYPE_ARGUMENTS = re.compile(r"(?:::)?<[^<>]*>")
OWNER_END = re.compile(r"(::|\.|#)[^.:#]*$")


def extracted(bin_path, root, paths):
    """The rows `extract --rows` writes for each of the paths that is a file under root, an empty list for one that has
    none: per row its kind, name, receiver, line and field=value columns. The bin runs on 200 files at a time, named as
    the dump names them; a path that is no file there is left out, since the bin stops at a file it cannot read. A
    relative bin_path is read from the working directory, not from root."""
    bin_path = str(Path(bin_path).resolve())
    files = sorted(path for path in set(paths) if Path(root, path).is_file())
    rows = {path: [] for path in files}
    for start in range(0, len(files), 200):
        done = subprocess.run([bin_path, "--rows", *files[start:start + 200]], cwd=root, stdout=subprocess.PIPE,
                              check=False)
        if done.returncode:
            sys.exit(f"{bin_path} exited {done.returncode} on files of {root}")
        for text in done.stdout.decode("utf-8", "replace").splitlines():
            parts = text.split("\t")
            if len(parts) < 6 or not parts[4].isdigit():
                continue
            fields = dict(part.split("=", 1) for part in parts[6:] if "=" in part) if parts[1] == "symbol" else {}
            rows.setdefault(unescaped(parts[0]), []).append(
                (parts[1], unescaped(parts[2]), unescaped(parts[3]), int(parts[4]), fields))
    return rows


def last_name(name):
    """A name's last part without the type arguments or the arity it writes: `Count` of ``Shop.Box`1.Count<T>``, `make`
    of `ns::Outer<int>::make`."""
    bare, cut = TYPE_ARGUMENTS.subn("", name)
    while cut:
        bare, cut = TYPE_ARGUMENTS.subn("", bare)
    bare = re.sub(r"`\d+$", "", bare)
    found = NAME_END.search(bare)
    return found[0] if found else bare


def context(rows, key, line):
    """What the extraction holds of a sampled pair: each call, local call or use its line makes of the target's name
    with the receiver, else each at that line, five at most; the target's definition at its line with its signature and
    parents; and, for a member, its owner's signature and parents. A file not under the root, a line with nothing, a
    definition of the target's name missing at its line and an owner the target's file does not declare say so."""
    if key[1] == "includes":
        return []
    caller_file, target_file, target = key[0], key[3], key[4]
    kinds = ("use",) if len(key) == 8 else ("call", "local")
    lines = []
    if caller_file not in rows:
        lines.append(f"{caller_file}: no such file under the root")
    else:
        at_line = [row for row in rows[caller_file] if row[0] in kinds and row[3] == line]
        named = [row for row in at_line if last_name(row[1]) == last_name(target)]
        shown = named or at_line
        lines.extend(f"{kind} {name} receiver {receiver}" + ("" if named else f" (not {last_name(target)})")
                     for kind, name, receiver, _, _ in shown[:5])
        if len(shown) > 5:
            lines.append(f"{kinds[0]}: {len(shown) - 5} more at that line")
        if not shown:
            lines.append(f"{kinds[0]}: none at {caller_file}:{line}")
    if target_file not in rows:
        lines.append(f"{target_file}: no such file under the root")
        return lines
    symbols = [row for row in rows[target_file] if row[0] == "symbol"]
    defined = [row for row in symbols if row[3] == int(key[5])]
    named = [row for row in defined if last_name(row[1]) == last_name(target)]
    found = next((row for row in named if target.endswith(row[1])), named[0] if named else None)
    if found is None:
        lines.append(f"target: no definition of {last_name(target)} at {target_file}:{key[5]}")
        return lines
    name, fields = found[1], found[4]
    signature, parents = fields.get("signature", "None"), fields.get("parents", "[]")
    lines.append(f"target {name} signature={signature} parents={parents}")
    owner = OWNER_END.sub("", name)
    if "owner" in fields and owner != name:
        scoped = ("::" + owner, "." + owner)
        declared = next((row for row in symbols if row[1] == owner), None) or next(
            (row for row in symbols if row[1].endswith(scoped)), None)
        lines.append(f"owner {owner}: not declared in {target_file}" if declared is None else
                     f"owner {owner} signature={declared[4].get('signature', 'None')} "
                     f"parents={declared[4].get('parents', '[]')}")
    return lines


POOLS = ("added", "removed", "moved", "renamed")


def place(key, line):
    """Where a row sits with its names left out: the caller's file and definition line, the target's, and the call."""
    return (key[0], key[2], key[3], key[5], *key[7:], line)


def renames(base_rows, head_rows, base, head):
    """Each added pair that takes the place of a removed one: at one call line, its caller and its target each kept
    their file and definition line, and one name or both changed. Maps the added pair to the removed one and the line
    they share."""
    gained = {}
    for key, line in head_rows:
        if key not in base:
            gained.setdefault(place(key, line), []).append(key)
    if not gained:
        return {}
    for candidates in gained.values():
        candidates.sort(reverse=True)
    found, taken = {}, set()
    for key, line in sorted(row for row in base_rows if row[0] not in head):
        candidates = gained.get(place(key, line))
        if key in taken or not candidates:
            continue
        while candidates and candidates[-1] in found:
            candidates.pop()
        if candidates:
            found[candidates.pop()] = (key, line)
            taken.add(key)
    return found


def spans(path):
    """Each definition of a `defs` dump by its file, qualified name and start line, as `edges` keys a caller, with the
    line it ends on: the latest, where several definitions share the key; and the keys several definitions share, of
    which the dumps select one."""
    found, shared = {}, set()
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            parts = cells(line)
            if len(parts) == 5:
                key = (parts[0], parts[1], parts[3])
                if key in found:
                    shared.add(key)
                found[key] = max(found.get(key, 0), int(parts[4]))
    return found, shared


def selected(key):
    """The definition a dump selects one of where several share its file, name and start line: a `sites` row's
    target, an `edges` row's caller."""
    return key[3:6] if len(key) == 8 else key[:3]


def caller_moves(removed, added, base, head, base_spans, head_spans):
    """Counts each removed pair whose line binds the same target under another caller by where that caller's span
    sits against the old caller's: `same` span, `enclosing` it, `elsewhere`, or `unknown` where a span is missing."""
    callers = {}
    for key in added:
        callers.setdefault((key[0], head[key][1], *key[3:]), []).append(key)
    kinds = Counter()
    for key in removed:
        moved_to = callers.get((key[0], base[key][1], *key[3:]))
        if not moved_to:
            continue
        old_end = base_spans.get(key[:3])
        new = [(int(caller[2]), head_spans[caller[:3]]) for caller in moved_to if caller[:3] in head_spans]
        if old_end is None or not new:
            kinds["unknown"] += 1
            continue
        old = (int(key[2]), old_end)
        if old in new:
            kinds["same"] += 1
        elif any(start <= old[0] and old[1] <= end for start, end in new):
            kinds["enclosing"] += 1
        else:
            kinds["elsewhere"] += 1
    return kinds


def pools_named(text):
    names = POOLS if text == "all" else text.split(",")
    unknown = [name for name in names if name not in POOLS]
    if unknown:
        raise argparse.ArgumentTypeError(f"no pool {', '.join(unknown)}; pass all or a list of {', '.join(POOLS)}")
    return list(dict.fromkeys(names))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("base")
    parser.add_argument("head")
    parser.add_argument("--sample", type=int, default=0)
    parser.add_argument("--seed", type=int, default=203)
    parser.add_argument("--show", default=["added"], type=pools_named, metavar="POOL[,POOL...]|all",
                        help=f"the pools to tally and sample, of {', '.join(POOLS)} (default added)")
    parser.add_argument("--tier", type=int)
    parser.add_argument("--root", help="the dumped tree, to print each sampled pair's source line")
    parser.add_argument("--brief", action="store_true", help="print each sampled pair alone, not the other side's")
    parser.add_argument("--by-target", type=int, metavar="N", default=0,
                        help="tally the --show pool by target file and by target, the N largest of each")
    parser.add_argument("--by-caller", type=int, metavar="N", default=0,
                        help="tally the --show pool by caller file and by caller, the N largest of each")
    parser.add_argument("--caller-path", metavar="REGEX", help="keep only the pairs whose caller's file matches")
    parser.add_argument("--caller-skip", metavar="REGEX", help="drop the pairs whose caller's file matches")
    parser.add_argument("--callee-path", metavar="REGEX", help="keep only the pairs whose target's file matches")
    parser.add_argument("--target", metavar="REGEX", help="keep only the pairs whose target's qualified name matches")
    parser.add_argument("--defs", nargs=2, metavar=("BASE_DEFS", "HEAD_DEFS"),
                        help="each side's defs dump, to split the pairs moved to another caller by its span")
    parser.add_argument("--unbound", action="store_true",
                        help="with --show removed, keep only the pairs whose line binds nothing in head")
    parser.add_argument("--context", metavar="BIN",
                        help="with --root, print what the extract bin BIN reads of each sampled pair's call and target")
    args = parser.parse_args()
    if args.context and not args.root:
        parser.error("--context reads the sampled pairs' files: pass --root")

    base_rows, head_rows = set(), set()
    base, head = load(args.base, base_rows), load(args.head, head_rows)
    unfiltered = head
    for flag, column in ((args.caller_path, 0), (args.callee_path, 3), (args.target, 4)):
        if flag:
            pattern = re.compile(flag)
            base = {key: value for key, value in base.items() if pattern.search(key[column])}
            head = {key: value for key, value in head.items() if pattern.search(key[column])}
    if args.caller_skip:
        pattern = re.compile(args.caller_skip)
        base = {key: value for key, value in base.items() if not pattern.search(key[0])}
        head = {key: value for key, value in head.items() if not pattern.search(key[0])}
    if args.caller_path or args.callee_path or args.target or args.caller_skip:
        base_rows = {row for row in base_rows if row[0] in base}
        head_rows = {row for row in head_rows if row[0] in head}
    added = [key for key in head if key not in base]
    removed = [key for key in base if key not in head]
    moved = [key for key in head if key in base and head[key][0] != base[key][0]]
    if base_rows or head_rows:
        rows = (len(base_rows), len(head_rows), sum(row not in base_rows for row in head_rows),
                sum(row not in head_rows for row in base_rows))
    else:
        rows = (len(base), len(head), len(added), len(removed))
    print(
        f"pairs base={len(base)} head={len(head)} added={len(added)} removed={len(removed)} moved={len(moved)}; "
        "rows (pair and line) base={} head={} added={} removed={}".format(*rows)
    )
    print("added by tier", sorted(Counter(head[key][0] for key in added).items(), reverse=True))
    print("removed by tier", sorted(Counter(base[key][0] for key in removed).items(), reverse=True))
    print(
        "moved",
        sorted(Counter((base[key][0], head[key][0]) for key in moved).items(), key=lambda item: -item[1])[:12],
    )
    # a removed pair whose caller gained a pair at the same line is a rebinding, not a loss
    head_sites = {(key[0], key[1], key[2], head[key][1]) for key in added}
    rebound = sum(1 for key in removed if (key[0], key[1], key[2], base[key][1]) in head_sites)
    print(f"removed pairs whose line now binds another target: {rebound}")
    # a removed pair whose line binds the same target under another caller name is the same call, renamed
    head_targets = {(key[0], head[key][1], *key[3:]) for key in added}
    renamed = sum(1 for key in removed if (key[0], base[key][1], *key[3:]) in head_targets)
    print(f"removed pairs whose line binds the same target under another caller: {renamed}")
    shared = set()
    if args.defs:
        (base_spans, base_shared), (head_spans, head_shared) = map(spans, args.defs)
        shared = base_shared | head_shared
        kinds = caller_moves(removed, added, base, head, base_spans, head_spans)
        print(f"  of those, the new caller's span against the old one's: same {kinds['same']}, enclosing "
              f"{kinds['enclosing']}, elsewhere {kinds['elsewhere']}, unknown {kinds['unknown']}")
        counts = [sum(selected(key) in shared for key in pool) for pool in (added, removed)]
        print("pairs whose selected definition shares its file, name and start line with another: added "
              "{}, removed {}".format(*counts))
    renamed_from = renames(
        base_rows or [(key, base[key][1]) for key in removed],
        head_rows or [(key, head[key][1]) for key in added],
        base,
        head,
    )
    kinds = Counter(
        "both" if old[1] != new[1] and old[4] != new[4] else "caller" if old[1] != new[1] else "target"
        for new, (old, _) in renamed_from.items()
    )
    print(
        "removed pairs whose caller or target kept its file and definition line under another name (renamed): "
        f"{len(renamed_from)} (caller {kinds['caller']}, target {kinds['target']}, both {kinds['both']})"
    )

    if args.unbound:
        if "removed" not in args.show:
            parser.error("--unbound narrows the removed pairs; pass --show removed")
        bound = {(key[0], line) for key, (_, line) in unfiltered.items()}
        removed = [key for key in removed if (key[0], base[key][1]) not in bound]
        print(f"removed pairs whose line binds nothing in head: {len(removed)}")

    pools = {"added": added, "removed": removed, "moved": moved, "renamed": list(renamed_from)}
    for show in args.show:
        pool = pools[show]
        source = base if show == "removed" else head
        if args.tier is not None:
            pool = [key for key in pool if source[key][0] == args.tier]
        tallies = (
            (args.by_caller, "caller file", lambda key: key[0]),
            (args.by_caller, "caller", lambda key: f"{key[1]} @ {key[0]}"),
            (args.by_target, "target file", lambda key: key[3]),
            (args.by_target, "target", lambda key: f"{key[4]} @ {key[3]}"),
        )
        for largest, label, part in tallies:
            if largest:
                print(f"{show} by {label}:")
                for name, count in Counter(part(key) for key in pool).most_common(largest):
                    print(f"  {count:>6} {name}".translate(CONTROLS))
        if not args.sample:
            continue
        other = by_site(base) if show == "added" else by_site(head) if show == "removed" else None
        picked = random.Random(args.seed).sample(sorted(pool), min(args.sample, len(pool)))
        at_tier = f" at tier {args.tier}" if args.tier is not None else ""
        print(f"{show} sample: {len(picked)} of {len(pool)} pairs{at_tier}")
        rows = {}
        if args.context:
            files = [path for key in picked if key[1] != "includes" for path in (key[0], key[3])]
            rows = extracted(args.context, args.root, files)
        for key in picked:
            confidence, line = source[key]
            extra = ""
            if show == "moved":
                extra = f"  (was {base[key][0]})"
            elif show == "renamed":
                old, line = renamed_from[key]
                extra = "" if args.brief else f"  was: {fmt(old, base[old][0], line)}"
            elif not args.brief:
                there = other.get((key[0], line), [])
                label = "now" if show == "removed" else "was"
                extra = f"  {label}: {targets(there)}"
            if selected(key) in shared:
                extra += "  [shares its line]"
            print(fmt(key, confidence, line) + extra)
            if args.root:
                print(f"      | {pair_line(args.root, key, line)}")
            if args.context:
                for text in context(rows, key, line):
                    print(f"      > {text}")


if __name__ == "__main__":
    main()
