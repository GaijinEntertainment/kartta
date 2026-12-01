#!/usr/bin/env -S python3 -I
"""Whether every language family's dump is unchanged between two revisions on one tree, one line per family.

usage: harness dump families <rev|checkout-a> <rev|checkout-b> <tree> [--bin edges|sites|implementors] [--skip F,...]
                   [--threads N]

Dumps each family with `harness dump one` on both sides (cached as usual) and prints `SAME` or `DIFF` per family, with
each side's row count and, for a DIFF, how many rows only one side holds and the paths of both dumps. --skip leaves out
the families a change means to move, so the rest reads as one check that it moved nothing else. Exit status 1 when any
family differs, 2 when a dump fails, as one does on a revision that predates one of the family's languages.

A family whose dumps build from no source the sides differ in is `SAME by source`, with no dump: when at least one
side is a commit, and the differing crates are other families' `kartta-lang-*` crates or the frontends
(`kartta-mcp`, `kartta-ffi`, `kartta-node`); a crate's tests, benches, examples and Markdown count as no source. A
change to a shared crate, `kartta-graph` or `kartta-lang` among them, dumps every family.
"""

import argparse
import os
import re
import subprocess
import sys
from pathlib import Path

import dumpcache

DUMPCACHE = [os.environ["HARNESS"], "dump", "one"]
FRONTENDS = {"kartta-mcp", "kartta-ffi", "kartta-node"}
NOT_BUILT = re.compile(r"^crates/[^/]+/(tests|benches|examples)/|\.md$")
FAMILIES = {
    "go": "go",
    "cpp": "cpp,objc",
    "jsts": "typescript,tsx,javascript",
    "daslang": "daslang",
    "quirrel": "quirrel",
    "blk": "blk",
    "rust": "rust",
    "python": "python",
    "bash": "bash",
    "php": "php",
    "ruby": "ruby",
    "lua": "lua",
    "puppet": "puppet",
    "dshl": "dshl",
    "jvm": "java",
}


def differing_sources(rev_a, rev_b):
    """The crates, or `workspace` for a root manifest or the toolchain, whose built sources differ between the sides;
    None when both sides are checkouts."""
    checkouts = [rev for rev in (rev_a, rev_b) if Path(rev).expanduser().is_dir()]
    if len(checkouts) == 2:
        return None
    if checkouts:
        checkout = Path(checkouts[0]).expanduser()
        commit = rev_b if checkouts[0] == rev_a else rev_a
        paths = dumpcache.git("diff", "--name-only", commit, *dumpcache.BUILT_FROM, cwd=checkout).split()
        paths += dumpcache.git("ls-files", "--others", "--exclude-standard", *dumpcache.BUILT_FROM,
                               cwd=checkout).split()
    else:
        paths = dumpcache.git("diff", "--name-only", rev_a, rev_b, *dumpcache.BUILT_FROM).split()
    return {path.split("/")[1] if path.startswith("crates/") else "workspace"
            for path in paths if not NOT_BUILT.search(path)}


def dump(rev, key, tree, kind, family, threads):
    languages = FAMILIES[family]
    done = subprocess.run(
        [*DUMPCACHE, rev, tree, "--bin", kind, "--language", languages, "--threads", str(threads), "--expect-key", key],
        capture_output=True, text=True,
    )
    if done.returncode:
        print(f"FAIL {family:8} dump one {rev} --language {languages} exited {done.returncode}:", file=sys.stderr)
        print((done.stdout + done.stderr).strip(), file=sys.stderr)
        print(f"--skip {family} leaves the family out", file=sys.stderr)
        sys.exit(2)
    return Path(done.stdout.strip().splitlines()[-1])


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("rev_a")
    parser.add_argument("rev_b")
    parser.add_argument("tree")
    parser.add_argument("--bin", default="edges", choices=["edges", "sites", "implementors"])
    parser.add_argument("--skip", default="", help="families to leave out, comma-separated, as cpp,jsts")
    parser.add_argument("--threads", type=int, default=2)
    args = parser.parse_args()
    skipped = set(filter(None, args.skip.split(",")))
    unknown = skipped - FAMILIES.keys()
    if unknown:
        parser.error(f"unknown families {sorted(unknown)}; the families are {', '.join(FAMILIES)}")

    differing = differing_sources(args.rev_a, args.rev_b)
    if differing is not None:
        print(f"sources that differ: {', '.join(sorted(differing)) or 'none'}", flush=True)
    unshared = FRONTENDS | {f"kartta-lang-{family}" for family in FAMILIES}
    # a checkout edited mid-run would give later families another state, so every dump holds the key taken here
    keys = {rev: subprocess.run([*DUMPCACHE, rev, "--print-key"], capture_output=True, text=True,
                                check=True).stdout.split()[-1] for rev in (args.rev_a, args.rev_b)}
    same = different = 0
    for family in FAMILIES:
        if family in skipped:
            continue
        if differing is not None and differing <= unshared - {f"kartta-lang-{family}"}:
            print(f"SAME {family:8} by source: no crate it builds from differs", flush=True)
            same += 1
            continue
        a = dump(args.rev_a, keys[args.rev_a], args.tree, args.bin, family, args.threads)
        b = dump(args.rev_b, keys[args.rev_b], args.tree, args.bin, family, args.threads)
        rows_a = a.read_bytes().splitlines()
        rows_b = b.read_bytes().splitlines()
        if rows_a == rows_b:
            print(f"SAME {family:8} {len(rows_a)} rows", flush=True)
            same += 1
            continue
        different += 1
        only_a, only_b = set(rows_a) - set(rows_b), set(rows_b) - set(rows_a)
        print(f"DIFF {family:8} {len(rows_a)} -> {len(rows_b)} rows, {len(only_a)} only in a, {len(only_b)} only in b"
              f"  ({a} {b})", flush=True)
    print(f"SAME={same} DIFF={different}", flush=True)
    sys.exit(1 if different else 0)


if __name__ == "__main__":
    main()
