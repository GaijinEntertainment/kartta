#!/usr/bin/env -S python3 -I
"""Dump every side on every tree with `harness dump one`, one at a time.

usage: harness dump many [--bin B] [--language L] [--depth N] [--threads N] [--skip-same-extracts]
                         <side>=<rev|checkout|rev+a.sub[+b.sub...]>... -- <tree>...

Prints one tab-separated `<side> <tree> <dump>` line each, or `<side> <tree> FAILED` and exits 1, and on stderr one line
as each side and tree starts and another with its wall time as it ends. A checkout side's key is taken once, before the
first dump, and a checkout edited since is refused.
A side `<rev>+a.sub+b.sub` is the commit <rev> with each substitution file applied in turn (`harness proof substitute`),
built in a scratch worktree the run removes as it exits; its key is that of a checkout, so the same substitutions on the
same commit reuse its bins and dumps. Exits 2 when one does not apply.
--skip-same-extracts dumps each side's `extracts` of a tree in turn until one differs from the first side's; where none
does, it skips that tree's --bin dumps with one `SKIPPED <tree> same extracts on every side <extracts dump>` line. Equal
extraction says nothing of resolution, so pass it only for sides that differ in extraction alone.
"""

import argparse
import filecmp
import os
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import dumpcache
from families import DUMPCACHE


def side(given):
    name, _, rev = given.partition("=")
    if not name or not rev:
        raise argparse.ArgumentTypeError(f"{given} is not <side>=<rev|checkout>")
    return name, rev


def substituted(commit, substitutions, worktree):
    """Checks `commit` out at `worktree` and applies each substitution file there."""
    dumpcache.git("worktree", "add", "--detach", str(worktree), commit)
    for substitution in substitutions:
        if subprocess.run([sys.executable, os.environ["HARNESS"], "proof", "substitute", str(worktree), substitution],
                          stdout=sys.stderr).returncode:
            print(f"dump many: {substitution} does not apply at {commit}", file=sys.stderr)
            sys.exit(2)


def dump_all(args, trees, scratch):
    sides = []
    for name, rev in args.sides:
        if "+" in rev and not Path(rev).is_dir():
            commit, *substitutions = rev.split("+")
            rev = scratch / str(len(sides))
            substituted(commit, substitutions, rev)
        sides.append((name, str(rev), dumpcache.resolve(rev)[0]))

    def dumps(tree, kind):
        """Each side's name and the path of its dump of `tree` by the bin `kind`, made as it is asked for."""
        for name, rev, key in sides:
            print(f"dump many: {name} on {tree}, {kind}, started", file=sys.stderr, flush=True)
            started = time.monotonic()
            done = subprocess.run([*DUMPCACHE, rev, tree, "--bin", kind, "--language", args.language, "--depth",
                                   str(args.depth), "--threads", str(args.threads), "--expect-key", key],
                                  stdout=subprocess.PIPE, text=True)
            print(f"dump many: {name} on {tree}, {kind}, took {time.monotonic() - started:.0f}s", file=sys.stderr,
                  flush=True)
            if done.returncode:
                print(name, tree, "FAILED", sep="\t")
                sys.exit(1)
            yield name, done.stdout.splitlines()[-1]

    for tree in trees:
        if args.skip_same_extracts:
            extracts = (dump for _, dump in dumps(tree, "extracts"))
            first = next(extracts)
            if all(filecmp.cmp(first, other, shallow=False) for other in extracts):
                print("SKIPPED", tree, "same extracts on every side", first, sep="\t", flush=True)
                continue
        for name, dump in dumps(tree, args.bin):
            print(name, tree, dump, sep="\t", flush=True)


def main():
    given = sys.argv[1:]
    separator = given.index("--") if "--" in given else len(given)
    trees = given[separator + 1:]
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("sides", nargs="+", type=side, metavar="SIDE=REV")
    parser.add_argument("--bin", default="edges", choices=sorted(dumpcache.DUMPS))
    parser.add_argument("--language", default="rust")
    parser.add_argument("--depth", type=int, default=1, help="how many calls away --bin walks goes (default 1)")
    parser.add_argument("--threads", type=int, default=2)
    parser.add_argument("--skip-same-extracts", action="store_true")
    args = parser.parse_args(given[:separator])
    if not trees:
        parser.error("name one tree or more after --")
    if args.skip_same_extracts and (args.bin == "extracts" or len(args.sides) < 2):
        parser.error("--skip-same-extracts needs two sides or more and a --bin other than extracts")
    # constraint: a signal that ends the process runs no cleanup, which would leave the scratch worktrees registered
    for name in ("SIGTERM", "SIGHUP"):
        if hasattr(signal, name):
            signal.signal(getattr(signal, name), lambda *_: sys.exit(130))
    with tempfile.TemporaryDirectory(prefix="dump-many.") as held:
        scratch = Path(held)
        try:
            dump_all(args, trees, scratch)
        finally:
            for worktree in scratch.iterdir():
                dumpcache.git("worktree", "remove", "--force", str(worktree))


if __name__ == "__main__":
    main()
