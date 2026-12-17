#!/usr/bin/env -S python3 -I
"""The commit of a range at which one language family's dump changes on one tree, found by bisection.

usage: harness dump bisect <rev-a> <rev-b> <tree> <family> [--bin edges|sites|implementors] [--threads N]

The range is the first-parent commits after <rev-a> up to <rev-b>, so <rev-a> is a first-parent ancestor of <rev-b>.
Its candidates are the commits that change a source the family's dump builds from, as `dump families` reads a family
`SAME by source`: the commits between them dump as the candidate before them does. It dumps <rev-a> and <rev-b> with
`harness dump one`, cached as usual, then bisects the candidates, each step one dump compared row for row with
<rev-a>'s, and prints a line per dump. Last it names the commit whose dump differs from the one before it, the previous
candidate's or <rev-a>'s, with each side's row count, how many rows only each holds, and both dumps' paths. Both ends
are resolved to commits once, before any dump, so a branch that moves during the run leaves the range as it was.

A dump that changes at several commits has one of them named: the named commit changes the dump, and others in the
range may too. A range whose later commits put the dump back as <rev-a> holds it matches at its ends, so it names none.
Exit status 0 with a commit named, 1 when the dumps of <rev-a> and <rev-b> match, and 2 when both name one commit, a
dump fails, the tree's state that `dump one` records beside a dump differs between two dumps, <rev-a> is no
first-parent ancestor of <rev-b>, or the commit the bisection ends at dumps as the one before it, as when no commit of
the range changes the family's sources while the dumps of its ends differ.
"""

import argparse
import subprocess
import sys
from pathlib import Path

import dumpcache
import families
from languages import FAMILIES


def candidates(rev_a, rev_b, family):
    """The first-parent commits after rev_a up to rev_b, oldest first, and those of them that change a source the
    family's dump builds from; None when rev_a is no first-parent ancestor of rev_b."""
    commits = dumpcache.git("rev-list", "--first-parent", "--reverse", f"{rev_a}..{rev_b}").split()
    if not commits or dumpcache.git("rev-parse", f"{commits[0]}^@").split()[:1] != [dumpcache.git("rev-parse", rev_a)]:
        return None
    return commits, [commit for commit in commits
                     if family not in families.unchanged_by_source(f"{commit}^", commit)[1]]


def bisect(rev_a, picked, rows_of):
    """The candidate before the change, or rev_a, and the candidate whose rows first differ from rev_a's, given that
    the last candidate's differ; rows_of is asked of rev_a and of about log2(len(picked)) candidates."""
    base = rows_of(rev_a)
    same, differs = -1, len(picked) - 1
    while differs - same > 1:
        middle = (same + differs) // 2
        if rows_of(picked[middle]) == base:
            same = middle
        else:
            differs = middle
    return picked[same] if same >= 0 else rev_a, picked[differs]


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("rev_a")
    parser.add_argument("rev_b")
    parser.add_argument("tree")
    parser.add_argument("family", choices=FAMILIES)
    parser.add_argument("--bin", default="edges", choices=["edges", "sites", "implementors"])
    parser.add_argument("--threads", type=int, default=2)
    args = parser.parse_args()
    languages = ",".join(FAMILIES[args.family])
    try:
        rev_a, rev_b = [dumpcache.git("rev-parse", "--verify", f"{rev}^{{commit}}") for rev in (args.rev_a, args.rev_b)]
    except subprocess.CalledProcessError as failed:
        print(f"dump bisect: {failed.stderr.strip()}", file=sys.stderr)
        sys.exit(2)
    if rev_a == rev_b:
        print(f"dump bisect: {args.rev_a} and {args.rev_b} are one commit, {rev_a}: name a range", file=sys.stderr)
        sys.exit(2)
    ranged = candidates(rev_a, rev_b, args.family)
    if ranged is None:
        print(f"dump bisect: {args.rev_a} is no first-parent ancestor of {args.rev_b}", file=sys.stderr)
        sys.exit(2)
    commits, picked = ranged
    print(f"{len(picked)} of {len(commits)} commits change a source the {args.family} dump builds from", flush=True)
    paths, states = {}, {}

    def rows_of(rev):
        """The rows of rev's dump, read from its file on each ask, so no more than the two dumps a step compares are
        held at once; each read holds the tree's state recorded beside the dump to the first dump's."""
        fresh = rev not in paths
        if fresh:
            done = subprocess.run([*families.DUMPCACHE, rev, args.tree, "--bin", args.bin, "--language", languages,
                                   "--threads", str(args.threads)], capture_output=True, text=True)
            if done.returncode:
                print(f"dump bisect: dump one {rev} --language {languages} exited {done.returncode}:", file=sys.stderr)
                print((done.stdout + done.stderr).strip(), file=sys.stderr)
                sys.exit(2)
            paths[rev] = Path(done.stdout.strip().splitlines()[-1])
        state = Path(f"{paths[rev]}.tree").read_text()
        if state != states.setdefault("tree", state):
            print(f"dump bisect: the tree changed between dumps: {rev} dumped it at {state.strip()}, the first dump at "
                  f"{states['tree'].strip()}", file=sys.stderr)
            sys.exit(2)
        rows = paths[rev].read_bytes().splitlines()
        if fresh:
            print(f"dumped {dumpcache.git('log', '-1', '--format=%h %s', rev)}: {len(rows)} rows", flush=True)
        return rows

    if rows_of(rev_a) == rows_of(rev_b):
        print(f"SAME {args.family}: the dumps of {args.rev_a} and {args.rev_b} match", flush=True)
        sys.exit(1)
    if not picked:
        print(f"dump bisect: no commit of the range changes a source the {args.family} dump builds from, though the "
              "dumps of its ends differ", file=sys.stderr)
        sys.exit(2)
    before, after = bisect(rev_a, picked, rows_of)
    rows_before, rows_after = rows_of(before), rows_of(after)
    if rows_before == rows_after:
        print(f"dump bisect: {after} dumps as {before} does, though the ends differ", file=sys.stderr)
        sys.exit(2)
    held_before, held_after = set(rows_before), set(rows_after)
    only_before, only_after = held_before - held_after, held_after - held_before
    print(f"DIFF {args.family} at {dumpcache.git('log', '-1', '--format=%H %s', after)}: {len(rows_before)} -> "
          f"{len(rows_after)} rows, {len(only_before)} only before, {len(only_after)} only after "
          f"({paths[before]} {paths[after]})", flush=True)


if __name__ == "__main__":
    main()
