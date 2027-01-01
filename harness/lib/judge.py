#!/usr/bin/env python3
"""Ask a language itself about each row that two dumps of one tree hold apart: is the binding right?

usage: harness edges judge <language> <tree> <base.tsv> <head.tsv> [--sample N] [--seed S]

<language> is typescript (JavaScript too), csharp or python; the dumps are two of `--bin calls` or `sites` of that
language on <tree>, a directory, and for python of `--bin includes` too. A row is one place that binds one definition,
by the file and the line of each. `added` rows are those of head alone, `removed` those of base alone, and a place that
binds another definition in head is one `moved` row. A change of confidence moves no row.
  right      added, moved: the language names the definition that head binds; removed: it does not name that of base
  wrong      the other way round
  unsettled  the language cannot tell, for a reason that is counted under the table, as a package that is not installed
A name with several definitions, as an overload, a merged declaration or a partial class, is named by any one of them. A
name written twice on one line stands for both places. A row of `sites` or `includes` holds the name of its definition
and not the one its line writes, which an alias changes, so it is read by every name on its line. The share is that of
the right rows among the settled ones. An empty base judges every row of head.
--sample N draws N wrong rows of each side by the seed, 10 by default, with what the language names and their code.

What answers, in probes/<language>/, reads the sources of the tree alone: it installs, builds and runs nothing of it.
  typescript  the checker of the pinned TypeScript, a program per nearest tsconfig.json or jsconfig.json
  csharp      the pinned Roslyn, every C# file of the tree in one compilation on the reference packs of its SDK
  python      the scopes and imports that `ast` reads, the finders of importlib and the interpreter's own __mro__, by
              the Python that runs the harness; a member of a value that no import, class, `self`, `cls` or
              `super()` names is unsettled, since only its type tells
`harness setup compilers node typescript-npm dotnet` fetches what the first two run.
"""
import argparse
import json
import random
import shutil
import subprocess
import sys
import tempfile
from collections import Counter, defaultdict
from pathlib import Path

import harnesscfg
import setup
from delta import CONTROLS, cells, last_name, source_line

PROBES = harnesscfg.ROOT / "probes"
SIDES = ("added", "removed", "moved")
# No name is spelled so, and a probe reads a line that does not write the name asked for by every name on it.
ANY_NAME = ""


def typescript(tree, ask):
    node, package = setup.compiler("node"), setup.compiler("typescript-npm")
    program = node / "node.exe" if (node / "node.exe").exists() else node / "bin" / "node"
    return ask([program, "--max-old-space-size=16384", PROBES / "typescript" / "probe.mjs",
                package / "lib" / "typescript.js", tree])


def csharp(tree, ask):
    sdk = setup.compiler("dotnet")
    dotnet = [sdk / "dotnet", "exec"]
    roslyn = next(sdk.glob("sdk/*/Roslyn/bincore"))
    with tempfile.TemporaryDirectory(prefix="judge-csharp.") as held:
        for name in ("Microsoft.CodeAnalysis.dll", "Microsoft.CodeAnalysis.CSharp.dll"):
            shutil.copy(roslyn / name, held)
        shutil.copy(roslyn / "csc.runtimeconfig.json", Path(held, "probe.runtimeconfig.json"))
        references = [*Path(held).glob("*.dll"), *sdk.glob("packs/Microsoft.NETCore.App.Ref/*/ref/net*/*.dll")]
        Path(held, "probe.rsp").write_text("\n".join(f'-r:"{path}"' for path in references), encoding="utf-8")
        subprocess.run([*dotnet, roslyn / "csc.dll", "-nologo", "-noconfig", "-nostdlib", "-nowarn:CS1701",
                        f"-out:{Path(held, 'probe.dll')}", f"@{Path(held, 'probe.rsp')}",
                        PROBES / "csharp" / "probe.cs"], check=True, stdout=sys.stderr)
        return ask([*dotnet, Path(held, "probe.dll"), tree, sdk / "packs"])


def python(tree, ask):
    return ask([sys.executable, "-I", PROBES / "python" / "probe.py", tree])


LANGUAGES = {"typescript": typescript, "csharp": csharp, "python": python}


class Dump:
    """The bound rows of a dump, each counted. A place is the file, the line and the name there, a definition its file
    and line."""

    def __init__(self, path):
        self.rows, self.names, self.names_as_written = Counter(), {}, False
        with open(path, encoding="utf-8") as dump:
            for text in dump:
                row = cells(text)
                if len(row) == 11:
                    self.names_as_written = True
                    if row[9] != "-":
                        self.hold((row[0], int(row[3]), last_name(row[4])), (row[7], int(row[9])), row[8])
                elif len(row) == 10 or len(row) == 8 and row[1] == "includes":
                    self.hold((row[0], int(row[7]), last_name(row[4])), (row[3], int(row[5])), row[4])
                else:
                    sys.exit(f"{path}: a row of {len(row)} cells; pass two dumps of `--bin calls` or `sites`, or for "
                             "python `includes`")

    def hold(self, place, definition, name):
        self.rows[place, definition] += 1
        self.names[place[2], definition] = name

    def rows_past(self, other):
        """Each row that the other dump does not hold, by its place."""
        found = defaultdict(list)
        for (place, definition), times in (self.rows - other.rows).items():
            found[place] += [definition] * times
        return found


def moves(base, head):
    """The rows of each side, each a place and the definition that the side is judged by."""
    gone, new = base.rows_past(head), head.rows_past(base)
    sides = {side: [] for side in SIDES}
    for place in sorted({*gone, *new}):
        left, come = sorted(gone.get(place, ())), sorted(new.get(place, ()))
        sides["moved"] += ((place, definition) for definition in come[:len(left)])
        sides["added"] += ((place, definition) for definition in come[len(left):])
        sides["removed"] += ((place, definition) for definition in left[len(come):])
    return sides


def answers(language, tree, places):
    """What the language names at each place: each definition as its file, its first line and the line of its name, and
    the reason why a name there is not settled, or None."""
    def ask(command):
        questions = "".join(f"{json.dumps(place)}\n" for place in sorted(places))
        done = subprocess.run([str(part) for part in command], input=questions, stdout=subprocess.PIPE,
                              encoding="utf-8")
        if done.returncode:
            sys.exit(f"edges judge: the {language} probe exited {done.returncode}; its error is above")
        return {tuple(place): (named, reason) for place, named, reason in map(json.loads, done.stdout.splitlines())}

    return LANGUAGES[language](tree, ask)


def is_named(definition, named):
    path, line = definition
    return any(file == path and first <= line <= last for file, first, last in named)


def verdict(side, definition, named, reason):
    if is_named(definition, named):
        return "wrong" if side == "removed" else "right"
    if reason:
        return "unsettled"
    return "right" if side == "removed" else "wrong"


def report(side, judged):
    """The line of one side, and under it the reasons of its unsettled rows."""
    count = Counter(said for said, *_ in judged)
    settled = count["right"] + count["wrong"]
    share = f"{100 * count['right'] / settled:.1f}%" if settled else "-"
    most = "  more than half unsettled" if 2 * count["unsettled"] > len(judged) else ""
    print(f"{side:<8}{len(judged):>8}{count['right']:>8}{count['wrong']:>8}{count['unsettled']:>11}{share:>8}{most}")
    reasons = Counter(reason for said, _, _, _, reason in judged if said == "unsettled")
    return [f"unsettled {side}: {number} {reason}" for reason, number in reasons.most_common()]


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("language", choices=LANGUAGES)
    parser.add_argument("tree", type=Path)
    parser.add_argument("base")
    parser.add_argument("head")
    parser.add_argument("--sample", type=int, default=10)
    parser.add_argument("--seed", type=int, default=203)
    args = parser.parse_args()
    if not args.tree.is_dir():
        parser.error(f"{args.tree} is no directory")
    base, head = Dump(args.base), Dump(args.head)
    sides = moves(base, head)
    places = {place for side in sides.values() for place, _ in side}
    lines = set() if head.names_as_written else {(path, line, ANY_NAME) for path, line, _ in places}
    said = answers(args.language, args.tree.resolve(), places | lines)
    judged = {side: [] for side in SIDES}
    for side, found in sides.items():
        for place, definition in found:
            named, reason = said[place]
            if lines and is_named(definition, said[*place[:2], ANY_NAME][0]):
                named = said[*place[:2], ANY_NAME][0]
            judged[side].append((verdict(side, definition, named, reason), place, definition, named, reason))
    print(f"{'':8}{'rows':>8}{'right':>8}{'wrong':>8}{'unsettled':>11}{'share':>8}")
    for reason in [line for side, found in judged.items() for line in report(side, found)]:
        print(reason)
    for side, found in judged.items():
        wrong = [row for row in found if row[0] == "wrong"]
        drawn = random.Random(args.seed).sample(wrong, min(args.sample, len(wrong)))
        if drawn:
            print(f"wrong {side}: {len(drawn)} of {len(wrong)}, seed {args.seed}")
        names = (base if side == "removed" else head).names
        for _, (path, line, name), (file, at), named, _ in drawn:
            meant = ", ".join(f"{file}:{last}" for file, _, last in named[:5]) or "nothing of a source"
            more = f" and {len(named) - 5} more" if len(named) > 5 else ""
            text = f"{path}:{line} {name} -> {names[name, (file, at)]} @ {file}:{at}; the language names {meant}{more}"
            print(text.translate(CONTROLS))
            if line:
                print(f"    | {source_line(args.tree, path, line)}")


if __name__ == "__main__":
    main()
