#!/usr/bin/env -S python3 -I
"""Whether every language family's dump is unchanged between two revisions on one tree, one line per family and bin.

usage: harness dump families <rev|checkout-a> <rev|checkout-b> <tree> [--bin B[,B...]] [--skip F,...]
                   [--threads N] [--timeout S] [--plan]

Dumps each family with `harness dump one` on both sides (cached as usual) in each bin --bin names, `edges` alone by
default, and prints `SAME` or `DIFF` per family and bin, each line naming both, with each side's row count and, for
a DIFF, how many rows only one side holds and the paths of both dumps. --skip leaves out the families a change means
to move, so the rest reads as one check that it moved nothing else. The last line counts the lines of each kind and
names the tree and the bins, `SAME=N DIFF=M tree=<tree> bin=<bins>`, so the log of a loop over trees shows which
passes ended. Exit status 1 when any
family differs, 2 when a dump fails, as one does on a revision that predates one of the family's languages, and 2
before any dump when both sides are one state, as a revision named twice or a checkout without changes and its HEAD.
A line names the commits of `origin/main` between the ones the two sides sit on, their merge bases with it, when those
differ, as after a rebase onto a moved `main` compared against the old base: those commits can move the dumps too, so
a DIFF may be theirs and not the change's.
--plan dumps nothing: it prints the sources that differ, where a side is a commit, a `DUMP` line for each family and
bin the run would dump, the `SAME by source` lines, and `SAME=N DUMP=M tree=<tree> bin=<bins>` last, and exits 0.
--timeout S stops one side's dump of a family after S seconds, the build of its bin included: on macOS and Linux by
SIGTERM to the dump's process group, on Windows by ending the dump and every process it started. The run then exits 2
naming the family, the bin and the side.

A family whose dumps build from no source the sides differ in is `SAME by source`, with no dump: when at least one
side is a commit, and every differing crate is a frontend (`kartta-mcp`, `kartta-ffi`, `kartta-node`) or another
family's `kartta-lang-*` crate that the family's own crate does not build from. A crate builds from the workspace
crates its manifest's path dependencies reach, in turn: `dependencies` and `build-dependencies`, target-specific
ones included, and not `dev-dependencies`, which build only tests. So the dshl family, whose crate extracts HLSL
through `kartta-lang-cpp`, is dumped when that crate differs. A crate's tests, benches, examples and Markdown count as
no source. A change to a shared crate, `kartta-graph` or `kartta-lang` among them, dumps every family.
"""

import argparse
import contextlib
import os
import posixpath
import re
import subprocess
import sys
import tomllib
from pathlib import Path, PurePosixPath

import dumpcache
from languages import FAMILIES
from system import stop_call

DUMPCACHE = [sys.executable, os.environ["HARNESS"], "dump", "one"]
FRONTENDS = {"kartta-mcp", "kartta-ffi", "kartta-node"}
BINS = ("edges", "sites", "implementors")
NOT_BUILT = re.compile(r"^crates/[^/]+/(tests|benches|examples)/|\.md$")
MANIFEST = re.compile(r"^crates/([^/]+)/Cargo\.toml$")
BUILT_WITH = ("dependencies", "build-dependencies")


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


def path_dependencies(side):
    """Each workspace crate at one side, a commit or a checkout as it stands, mapped to the workspace crates its
    manifest's `dependencies` and `build-dependencies` name by path, directly or through `workspace = true`."""
    checkout = Path(side).expanduser()
    if checkout.is_dir():
        def read(rel):
            return (checkout / rel).read_text()
        manifests = [path.relative_to(checkout).as_posix() for path in checkout.glob("crates/*/Cargo.toml")]
    else:
        def read(rel):
            return dumpcache.git("show", f"{side}:{rel}")
        manifests = [rel for rel in dumpcache.git("ls-tree", "-r", "--name-only", side, "crates").splitlines()
                     if MANIFEST.match(rel)]
    workspace = tomllib.loads(read("Cargo.toml")).get("workspace", {}).get("dependencies", {})
    graph = {}
    for rel in manifests:
        crate = MANIFEST.match(rel)[1]
        manifest = tomllib.loads(read(rel))
        graph[crate] = set()
        for table in (manifest, *manifest.get("target", {}).values()):
            for name, spec in (entry for section in BUILT_WITH for entry in table.get(section, {}).items()):
                base = PurePosixPath("crates", crate)
                if isinstance(spec, dict) and spec.get("workspace"):
                    spec, base = workspace.get(name), PurePosixPath()
                if isinstance(spec, dict) and "path" in spec:
                    parts = PurePosixPath(posixpath.normpath(base / spec["path"])).parts
                    if len(parts) == 2 and parts[0] == "crates":
                        graph[crate].add(parts[1])
    return graph


def unchanged_by_source(rev_a, rev_b):
    """The crates whose built sources differ between the sides, and the families that build from none of them; None
    and no family when both sides are checkouts. The manifests of one side suffice: a dependency only one side holds
    is written in a manifest that differs, which reaches the same families from either side."""
    differing = differing_sources(rev_a, rev_b)
    if differing is None:
        return None, set()
    graph = path_dependencies(rev_b)
    unshared = FRONTENDS | {f"kartta-lang-{family}" for family in FAMILIES}
    unchanged = set()
    for family in FAMILIES:
        built_from, pending = set(), [f"kartta-lang-{family}"]
        while pending:
            crate = pending.pop()
            if crate not in built_from:
                built_from.add(crate)
                pending.extend(graph.get(crate, ()))
        if differing <= unshared - built_from:
            unchanged.add(family)
    return differing, unchanged


def commit_of(side):
    checkout = Path(side).expanduser()
    if checkout.is_dir():
        return dumpcache.git("rev-parse", "HEAD", cwd=checkout)
    return dumpcache.git("rev-parse", "--verify", f"{side}^{{commit}}")


def report_bases(rev_a, rev_b):
    """Prints the commits of origin/main between the ones the two sides sit on, when those differ."""
    if subprocess.run(["git", "-C", str(dumpcache.REPO), "rev-parse", "--verify", "-q", "origin/main"],
                      capture_output=True).returncode:
        print("no origin/main: which commit of main each side sits on goes unchecked", flush=True)
        return
    bases = {}
    for side, rev in (("a", rev_a), ("b", rev_b)):
        found = subprocess.run(["git", "-C", str(dumpcache.REPO), "merge-base", "origin/main", commit_of(rev)],
                               capture_output=True, text=True)
        if found.returncode:
            why = "shares no commit with origin/main" if found.returncode == 1 else f"is no commit of {dumpcache.REPO}"
            print(f"{side} {why}: which commit of main each side sits on goes unchecked", flush=True)
            return
        bases[side] = found.stdout.strip()
    base_a, base_b = bases["a"], bases["b"]
    if base_a == base_b:
        return
    between = dumpcache.git("log", "--left-right", "--abbrev=12", "--format=%m %h %s",
                            f"{base_a}...{base_b}").splitlines()
    print(f"a sits on origin/main at {base_a[:12]} and b at {base_b[:12]}: the {len(between)} commits between them, "
          "< under a alone and > under b alone, can move the dumps as the change can", flush=True)
    for line in between[:10]:
        print(f"  {line}", flush=True)
    if len(between) > 10:
        print(f"  and {len(between) - 10} more: git log --left-right {base_a[:12]}...{base_b[:12]}", flush=True)


def bins(given):
    """`--bin`: one bin or several, comma-separated, each once in the order given."""
    kinds = list(dict.fromkeys(given.split(",")))
    unknown = [kind for kind in kinds if kind not in BINS]
    if unknown:
        raise argparse.ArgumentTypeError(f"{','.join(unknown)}: dump families reads the bins {', '.join(BINS)}")
    return kinds


def dump(rev, side, key, tree, kind, family, threads, timeout):
    languages = ",".join(FAMILIES[family])
    command = [*DUMPCACHE, rev, tree, "--bin", kind, "--language", languages, "--threads", str(threads),
               "--expect-key", key]
    # constraint: a timeout or an interrupt stops only the process it reaches, so the dump runs in a session of its own,
    # which is stopped whole with the build or the bin it runs
    with subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                          start_new_session=True) as running:
        stop = stop_call(running)
        try:
            output, errors = running.communicate(timeout=timeout)
        except BaseException as stopped:
            with contextlib.suppress(ProcessLookupError):
                stop()
            if not isinstance(stopped, subprocess.TimeoutExpired):
                raise
            print(f"FAIL {family:8} {kind:12} side {side}, dump one {rev} --language {languages}, ran past "
                  f"--timeout {timeout:g}s and was stopped with the processes it started", file=sys.stderr)
            print(f"--skip {family} leaves the family out", file=sys.stderr)
            sys.exit(2)
    if running.returncode:
        print(f"FAIL {family:8} {kind:12} side {side}, dump one {rev} --language {languages}, "
              f"exited {running.returncode}:", file=sys.stderr)
        print((output + errors).strip(), file=sys.stderr)
        print(f"--skip {family} leaves the family out", file=sys.stderr)
        sys.exit(2)
    return Path(output.strip().splitlines()[-1])


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("rev_a")
    parser.add_argument("rev_b")
    parser.add_argument("tree")
    parser.add_argument("--bin", default="edges", type=bins, metavar="B[,B...]",
                        help=f"the bins to dump, comma-separated, of {', '.join(BINS)} (default edges)")
    parser.add_argument("--skip", default="", help="families to leave out, comma-separated, as cpp,jsts")
    parser.add_argument("--threads", type=int, default=2)
    parser.add_argument("--timeout", type=float, metavar="S", help="seconds one side's dump of a family may run")
    parser.add_argument("--plan", action="store_true", help="print what the run would dump, and dump nothing")
    args = parser.parse_args()
    skipped = set(filter(None, args.skip.split(",")))
    unknown = skipped - FAMILIES.keys()
    if unknown:
        parser.error(f"unknown families {sorted(unknown)}; the families are {', '.join(FAMILIES)}")

    # a checkout edited mid-run would give later families another state, so every dump holds the key taken here
    keys = {rev: subprocess.run([*DUMPCACHE, rev, "--print-key"], capture_output=True, text=True,
                                check=True).stdout.split()[-1] for rev in dict.fromkeys((args.rev_a, args.rev_b))}
    if keys[args.rev_a] == keys[args.rev_b] and commit_of(args.rev_a) == commit_of(args.rev_b):
        print(f"dump families: {args.rev_a} and {args.rev_b} are one state, key {keys[args.rev_a]}, and every family "
              "of a state compared with itself reads SAME: name two revisions", file=sys.stderr)
        sys.exit(2)
    report_bases(args.rev_a, args.rev_b)
    differing, unchanged = unchanged_by_source(args.rev_a, args.rev_b)
    if differing is not None:
        print(f"sources that differ: {', '.join(sorted(differing)) or 'none'}", flush=True)
    else:
        print("sources that differ: not read, since both sides are checkouts, so no family reads SAME by source",
              flush=True)
    same = different = planned = 0
    for kind in args.bin:
        for family in FAMILIES:
            if family in skipped:
                continue
            if family in unchanged:
                print(f"SAME {family:8} {kind:12} by source: no crate it builds from differs", flush=True)
                same += 1
                continue
            if args.plan:
                print(f"DUMP {family:8} {kind:12} on both sides", flush=True)
                planned += 1
                continue
            a = dump(args.rev_a, "a", keys[args.rev_a], args.tree, kind, family, args.threads, args.timeout)
            b = dump(args.rev_b, "b", keys[args.rev_b], args.tree, kind, family, args.threads, args.timeout)
            rows_a = a.read_bytes().splitlines()
            rows_b = b.read_bytes().splitlines()
            if rows_a == rows_b:
                print(f"SAME {family:8} {kind:12} {len(rows_a)} rows", flush=True)
                same += 1
                continue
            different += 1
            only_a, only_b = set(rows_a) - set(rows_b), set(rows_b) - set(rows_a)
            print(f"DIFF {family:8} {kind:12} {len(rows_a)} -> {len(rows_b)} rows, {len(only_a)} only in a, "
                  f"{len(only_b)} only in b  ({a} {b})", flush=True)
    if args.plan:
        print(f"SAME={same} DUMP={planned} tree={args.tree} bin={','.join(args.bin)}", flush=True)
        sys.exit(0)
    print(f"SAME={same} DIFF={different} tree={args.tree} bin={','.join(args.bin)}", flush=True)
    sys.exit(1 if different else 0)


if __name__ == "__main__":
    main()
