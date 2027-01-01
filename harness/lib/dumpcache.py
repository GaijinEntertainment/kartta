#!/usr/bin/env -S python3 -I
"""Build a harness bin at a revision once, dump a tree with it once, and serve every later ask from the cache.

usage: harness dump one <rev|checkout> <tree-root> [--bin <a dump bin>] [--language L[,L...]] [--depth N]
                         [--threads N] [--expect-key K]
       harness dump one <rev|checkout> --bin <any bin> --print-bin [--threads N] [--expect-key K]
       harness dump one <rev|checkout> --print-key
       harness dump one <rev|checkout> --same <rev|checkout>

<tree-root> is a directory, or the name of a tree `harness config check` lists; anything else is refused before a
build.

<rev> is any commit the kartta repository's object store holds, a unit's own commits included. A commit's key is a
digest of what the bins build from at it (`crates/`, the manifests, the toolchain pin, `.cargo/`), so two commits
whose built sources match, as a reworded commit and its original or a docs-only commit and its parent, share bins and
dumps. A path to a checkout (a unit's worktree, committed or not) builds that checkout as it stands: its key is its
HEAD's plus a digest of its uncommitted and untracked changes to what the bins build from, so a variant needs no
harness of its own, a code edit makes a new key, and an uncommitted doc edit does not. Such a key's directory holds
`state.txt`, the changes that made it. The key is taken on each call, so a loop of calls over one checkout takes it
once with --print-key and passes it to each call as --expect-key, which refuses a checkout edited since; a checkout
edited while its bin builds is refused after the build. --same prints one line that says whether two revisions share
a key, and so every dump, with exit 0 when they do and 1 when they do not.

The dump bins write a TSV that `harness edges delta` (edges, sites, implementors, includes),
`harness symbols extracts` (extracts), `harness edges ambiguous` (ambiguous), `harness edges unbound` (unbound) or
`harness edges calls` (calls) compares:
  edges     every call pair of one language family, self-calls included
  sites     every use outside a call of one language family, one row per site and access
  implementors  every one-deep implementor pair of one language family, the implementor as the caller
  includes  every resolved include of one language family, as an including/included pair
  extracts  every claimed file's raw extraction, hashed whole and per field, with `exports_only` as it resolves
  ambiguous every definition of one language family with calls or uses that bound none because several may be meant
  unbound   every call site of one language family that bound nothing, with its reason
  calls     every call record of one language family, one row each with its receiver, whether it is bare, and the
            definition it binds or why it binds none
  defs      every definition of one language family, with its kind and its start and end lines, which readers join
            to the dumps above on file, qualified name and start line
  implementations  every type of one language family with implementors or blanket impls, as find_usages lists them:
            the implementors it lists, their total, those by method set alone, and each blanket impl
  walks     the callers and the callees of every definition of one language family up to --depth calls away, 1 by
            default, each with the parent's member the call reaches it through, as find_callers and find_callees walk
            them, and the definitions find_unused finds reached by nothing
--language takes a family's languages comma-separated, as typescript,tsx,javascript, in any order and keyed sorted;
extracts reads every language. A dump that holds no row is served with a warning on stderr.
A dump is cached per tree path, with the tree's state beside it in `<dump>.tree`: a checkout's HEAD, or, for a tree
outside git such as a probe crate, every file's path, size and modification time. A tree whose state moved is dumped
again.
The measuring bins are not cached: --print-bin prints the built binary's path to run by hand.
  extract       a file's raw extraction, printed whole or a row per record, with no build: extract [--rows] <file>...
  extract-time  extraction alone, per language and round: extract-time <root> [rounds] [language,...]
  build-time    one build and no query, to run under harness time ab: build-time <root> <language,...>
  dhat          the heap of one build: [DHAT_OUT=<profile.json>] dhat <root> [cache-dir]; compare with harness time dhat
  resolution    resolving one family's graph again: resolution <root> <language[,language...]> <runs>
  resolver      the Rust resolver alone: resolver <root> <runs>
  warm          builds from a content cache: warm <root> <cache-dir> <runs>
  fsindex       kartta-fs index builds alone, with a content index and cache: fsindex <root> <cache-dir|none> <runs>
                [--skip-merge]
  merge         kartta_cache::Store::merge alone, over a copy of a cache directory:
                merge <cache-dir> <rounds> [ttl-seconds]
  follow        a followed engine's refresh of one manifest: follow <root> <manifest> <rounds>
  whole         whole refreshes of an unchanged tree, time and heap per call: whole <root> <rounds>
  fingerprints  the fingerprint of every shipped language and of kartta-lang, a row each, to diff two revisions':
                fingerprints
  refresh       resolver and refresh costs: refresh configs|follow|gomod ... (crates/refresh/src/main.rs)
Each bin's own header (crates/edges/src, crates/refresh/src) states its output.
Prints the dump's or the binary's path on the last line of stdout. After a build, stderr states the dump cache's size
and keys.

Builds run one at a time under a lock, into one shared target directory, and each bin is copied out per key. Two
agents asking for one dump wait on each other, and the second reads the first's file. Each key records in `commits`
the commits it was asked for, a checkout's HEAD among them. Keys not used for 48 hours are pruned, with their
worktrees, unless `--pin` marked them or a live `unit-*` branch holds a commit they record: one the branch holds or
held before a rebase, or the base each of those sat on. `harness dump prune` removes the same keys at once, whatever
their age, and keeps the key of `origin/main`'s tip. A run holds its key until it exits, so neither prune removes it
under the run. Pin the key of a variant whose figure an ADR or a PR cites, so the figure can be read again after its
unit is gone.
"""

import argparse
import hashlib
import os
import shutil
import subprocess
import sys
import sysconfig
import time
from pathlib import Path

import harnesscfg
from languages import FAMILIES
from system import locked

EDGES = harnesscfg.ROOT / "crates" / "edges"
REFRESH = harnesscfg.ROOT / "crates" / "refresh"
CACHE = harnesscfg.cache("dumps")
REPO = harnesscfg.kartta()
KEEP_SECONDS = 48 * 3600
CRATES = ["kartta", "kartta-cache", "kartta-fs", "kartta-lang", "kartta-lang-rust", "kartta-languages"]
SOURCES = {
    "edges": EDGES / "src" / "main.rs",
    "sites": EDGES / "src" / "sites.rs",
    "implementors": EDGES / "src" / "implementors.rs",
    "includes": EDGES / "src" / "includes.rs",
    "extracts": EDGES / "src" / "extracts.rs",
    "ambiguous": EDGES / "src" / "ambiguous.rs",
    "extract": EDGES / "src" / "extract.rs",
    "extract-time": EDGES / "src" / "extract_time.rs",
    "build-time": EDGES / "src" / "build_time.rs",
    "dhat": EDGES / "src" / "dhat.rs",
    "resolution": EDGES / "src" / "resolution.rs",
    "resolver": EDGES / "src" / "resolver.rs",
    "unbound": EDGES / "src" / "unbound.rs",
    "calls": EDGES / "src" / "calls.rs",
    "walks": EDGES / "src" / "walks.rs",
    "defs": EDGES / "src" / "defs.rs",
    "fingerprints": EDGES / "src" / "fingerprints.rs",
    "implementations": EDGES / "src" / "implementations.rs",
    "fsindex": EDGES / "src" / "fsindex.rs",
    "merge": EDGES / "src" / "merge.rs",
    "warm": EDGES / "src" / "warm.rs",
    "follow": EDGES / "src" / "follow.rs",
    "whole": EDGES / "src" / "whole.rs",
    "refresh": REFRESH / "src" / "main.rs",
}
DUMPS = {"edges", "sites", "implementors", "includes", "extracts", "ambiguous", "unbound", "defs", "implementations",
         "calls", "walks"}
PER_FAMILY = DUMPS - {"extracts"}
SHARED = EDGES / "src" / "family.rs"
# only what the bins build from keys a commit or a checkout, so an ADR or README edit reuses the built bins
BUILT_FROM = ["--", "crates", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo"]


def git(*args, cwd=REPO):
    return subprocess.run(["git", "-C", str(cwd), *args], check=True, capture_output=True, text=True).stdout.strip()


def digest(text, length):
    return hashlib.sha256(text.encode() if isinstance(text, str) else text).hexdigest()[:length]


def tree_state(tree):
    head = subprocess.run(["git", "-C", str(tree), "rev-parse", "HEAD"], capture_output=True, text=True, check=False)
    if head.returncode == 0:
        state = f"HEAD {head.stdout.strip()}\n"
        changed = git("status", "--porcelain", "-z", "--untracked-files=all", cwd=tree)
        if changed:
            untracked = sorted(entry[3:] for entry in changed.split("\0") if entry.startswith("?? "))
            listing = "".join(f"{name} {(tree / name).stat().st_size} {(tree / name).stat().st_mtime_ns}\n"
                              for name in untracked)
            diff = subprocess.run(["git", "-C", str(tree), "diff", "HEAD", "--binary"], capture_output=True,
                                  check=True).stdout
            state += f"changes {digest(diff + listing.encode(), 16)}\n"
        return state
    files = sorted(path for path in tree.rglob("*") if path.is_file())
    listing = "".join(f"{path.relative_to(tree)} {path.stat().st_size} {path.stat().st_mtime_ns}\n" for path in files)
    return f"files {digest(listing, 16)}\n"


def source_digest(bin_name):
    """What keys a built bin and its dumps: its source, with the module that the bins of one family share."""
    shared = SHARED.read_text() if bin_name in PER_FAMILY else ""
    return digest(SOURCES[bin_name].read_text() + shared, 10)


def manifest(checkout):
    bins = "".join(
        f'[[bin]]\nname = "{name}"\npath = "{source.as_posix()}"\n\n' for name, source in SOURCES.items()
    )
    # constraint: a revision that predates a crate has no path to it, so only the bins that use it fail to build there
    deps = "".join(f'{crate} = {{ path = "{(checkout / "crates" / crate).as_posix()}" }}\n' for crate in CRATES
                   if (checkout / "crates" / crate).is_dir())
    return (
        '[package]\nname = "kartta-dumpcache"\nversion = "0.0.0"\nedition = "2024"\npublish = false\n\n'
        f'{bins}[dependencies]\n{deps}dhat = "=0.3.3"\nfoldhash = "0.2.0"\nlibc = "0.2.192"\nrayon = "1.12.0"\n'
        'tree-sitter = "0.27.1"\n\n[profile.release]\ndebug = 1\n\n'
        "[workspace]\n"
    )


def live_unit_commits():
    """The commits each live `unit-*` branch holds or held, its reflog's tips, with the bases they sit on."""
    porcelain = git("worktree", "list", "--porcelain").splitlines()
    branches = [line.split()[1] for line in porcelain if line.startswith("branch refs/heads/unit-")]
    commits = set()
    for branch in branches:
        tips = [branch, *git("log", "-g", "--format=%H", branch).split()]
        listed = git("rev-list", "--boundary", *tips, "--not", "origin/main").split()
        commits.update(commit.lstrip("-") for commit in listed + git("rev-parse", *tips).split())
    return commits


def prune(now):
    """Removes the entries older than KEEP_SECONDS that no pin or live unit holds. It passes while a build holds the
    cache, since the entry it would remove may be the one building; the next run prunes."""
    if not CACHE.exists():
        return
    try:
        idle = locked(CACHE / ".build.lock", wait=False)
    except BlockingIOError:
        return
    with idle:
        prune_unlocked(now)


def prune_unlocked(now, keep_seconds=KEEP_SECONDS, held=frozenset()):
    live = None
    for entry in CACHE.iterdir():
        if not entry.is_dir() or entry.name == "target" or now - entry.stat().st_mtime < keep_seconds:
            continue
        if (entry / "pin").exists() or entry.name in held:
            continue
        if live is None:
            live = live_unit_commits()
        try:
            unused = locked(CACHE / f".{entry.name}.lock", wait=False)
        except BlockingIOError:
            continue
        with unused:
            # constraint: a run records its commit under the key's shared lock, so the record is read under this one
            asked = entry / "commits"
            if asked.exists() and not live.isdisjoint(asked.read_text().split()):
                continue
            checkout = entry / "src"
            if checkout.exists():
                subprocess.run(["git", "-C", str(REPO), "worktree", "remove", "--force", str(checkout)], check=False)
            shutil.rmtree(entry, ignore_errors=True)
            print(f"pruned {entry.name}", file=sys.stderr)


def cache_size():
    """The bytes of every file under the dump cache, the shared target included, and the number of keys it holds."""
    if not CACHE.is_dir():
        return 0, 0
    total = 0
    for directory, _, names in os.walk(CACHE):
        for name in names:
            try:
                total += os.lstat(os.path.join(directory, name)).st_size
            except FileNotFoundError:
                continue
    return total, sum(1 for entry in CACHE.iterdir() if entry.is_dir() and entry.name != "target")


def report_size():
    total, keys = cache_size()
    print(f"dump cache: {total / 1e9:.1f} GB in {keys} keys at {CACHE}; "
          "`harness dump prune` removes what nothing holds", file=sys.stderr)


def commit_key(commit, cwd=REPO):
    """The cache key of a commit: a digest of the trees and files the bins build from at it."""
    return digest(git("ls-tree", commit, *BUILT_FROM, cwd=cwd), 12)


def resolve(rev):
    """The cache key of `rev`, the checkout to build it from or the commit to check out, and the commit the key was
    taken at."""
    given = Path(rev).expanduser()
    if not given.is_dir():
        commit = git("rev-parse", "--verify", f"{rev}^{{commit}}")
        return commit_key(commit), commit, commit
    checkout = Path(git("rev-parse", "--show-toplevel", cwd=given))
    head = git("rev-parse", "HEAD", cwd=checkout)
    changes = subprocess.run(["git", "-C", str(checkout), "diff", "HEAD", "--binary", *BUILT_FROM], check=True,
                             capture_output=True).stdout
    untracked = git("ls-files", "--others", "--exclude-standard", "-z", *BUILT_FROM, cwd=checkout).split("\0")
    for name in sorted(filter(None, untracked)):
        data = (checkout / name).read_bytes()
        changes += f"{name}\0{len(data)}\0".encode() + data
    key = commit_key(head, cwd=checkout)
    return (f"{key}-{digest(changes, 8)}" if changes else key), checkout, head


def binary(key, source_of, bin_name, threads):
    revision = CACHE / key
    exe = sysconfig.get_config_var("EXE")
    built = revision / "bin" / f"{bin_name}-{source_digest(bin_name)}{exe}"
    if built.exists():
        return built
    with locked(CACHE / ".build.lock"):
        if built.exists():
            return built
        checkout = source_of
        if isinstance(source_of, str):
            checkout = revision / "src"
            if not checkout.exists():
                git("worktree", "add", "--detach", str(checkout), source_of)
        harness = revision / "harness"
        harness.mkdir(parents=True, exist_ok=True)
        (harness / "Cargo.toml").write_text(manifest(checkout))
        shutil.copyfile(checkout / "Cargo.lock", harness / "Cargo.lock")
        env = dict(os.environ, CARGO_TARGET_DIR=str(CACHE / "target"), CARGO_BUILD_JOBS=str(threads))
        started = time.monotonic()
        build = subprocess.run(
            ["cargo", "build", "--release", "-q", "--manifest-path", str(harness / "Cargo.toml"), "--bin", bin_name],
            check=False,
            env=env,
        )
        if build.returncode != 0:
            sys.exit(f"dump one: cargo build of {bin_name} at key {key} exited {build.returncode}; "
                     "cargo's errors are above")
        if isinstance(source_of, Path) and resolve(str(source_of))[0] != key:
            sys.exit(f"{source_of} changed while {bin_name} built for key {key}, so the bin holds either state; "
                     "hold edits until the build ends, then run again")
        built.parent.mkdir(parents=True, exist_ok=True)
        copying = built.with_name(built.name + ".partial")
        shutil.copy2(CACHE / "target" / "release" / f"{bin_name}{exe}", copying)
        copying.rename(built)
        print(f"built {bin_name} at {key} in {time.monotonic() - started:.0f}s", file=sys.stderr)
    report_size()
    return built


def tree_root(given):
    """The tree to dump: `given` when it is a directory, else the path of the configured tree it names."""
    path = Path(given)
    if path.is_dir():
        return path.resolve()
    configured = harnesscfg.tree(given)["path"]
    if not configured.is_dir():
        sys.exit(f"dump one: tree {given} is configured at {configured}, which is no directory")
    return configured.resolve()


def family_languages(given):
    """`--language` sorted and each once, so every spelling of one family's list keys one dump. A list over two
    families is refused: the bin dumps the family of the list's first language, which the sort would change."""
    wanted = set(given.split(","))
    families = sorted({family for family, held in FAMILIES.items() if held.keys() & wanted})
    if len(families) > 1:
        sys.exit(f"dump one: --language {given} spans the families {', '.join(families)}; a dump reads one family")
    return ",".join(sorted(wanted))


def write_state(revision, checkout):
    """`state.txt` in a checkout state's directory: the checkout, its HEAD and the changes its key digests."""
    state = revision / "state.txt"
    if state.exists():
        return
    stat = git("diff", "HEAD", "--stat", *BUILT_FROM, cwd=checkout)
    untracked = git("ls-files", "--others", "--exclude-standard", *BUILT_FROM, cwd=checkout).splitlines()
    revision.mkdir(parents=True, exist_ok=True)
    state.write_text(f"{checkout} at {git('rev-parse', 'HEAD', cwd=checkout)}\n{stat}\n"
                     + "".join(f"untracked {name}\n" for name in untracked))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("rev", help="a commit, or the path of a checkout to build as it stands")
    parser.add_argument("tree", nargs="?",
                        help="the tree to dump, or the name of a configured tree; not given with --print-bin")
    parser.add_argument("--bin", default="edges", choices=sorted(SOURCES))
    parser.add_argument("--language", default="rust", help="a family's languages, comma-separated (default rust)")
    parser.add_argument("--depth", type=int, default=1, help="how many calls away --bin walks goes (default 1)")
    parser.add_argument("--threads", type=int, default=2)
    parser.add_argument("--print-bin", action="store_true", help="build the bin and print its path, dump nothing")
    parser.add_argument("--pin", metavar="WHY", help="keep this key from pruning, with the reason written beside it")
    parser.add_argument("--print-key", action="store_true", help="print the key of <rev|checkout>, build nothing")
    parser.add_argument("--expect-key", metavar="K", help="refuse a <rev|checkout> whose key is no longer K")
    parser.add_argument("--same", metavar="REV", help="say whether REV, a commit or a checkout, shares every dump with "
                                                      "<rev|checkout>; exit 1 when it does not, build nothing")
    args = parser.parse_args()
    if not (args.print_bin or args.print_key or args.same) and (args.tree is None or args.bin not in DUMPS):
        parser.error(f"a dump needs a tree and one of {sorted(DUMPS)}; for {args.bin} pass --print-bin")
    if args.depth < 1:
        parser.error("--depth takes 1 or more")

    key, source_of, commit = resolve(args.rev)
    if args.print_key:
        print(key)
        return
    if args.same:
        other = resolve(args.same)[0]
        if other == key:
            print(f"SAME key {key}: {args.rev} and {args.same} build the bins from one source, so every dump of one is "
                  "the other's")
            return
        print(f"NOT SAME: {args.rev} has key {key} and {args.same} key {other}, so the bins build from different "
              f"sources; `harness dump families {args.rev} {args.same} <tree>` compares their dumps")
        sys.exit(1)
    if args.expect_key and key != args.expect_key:
        sys.exit(f"{args.rev} has key {key} now, not {args.expect_key}: it was edited after the run took its key, "
                 "so this call would measure another state; hold edits until the run ends")
    # constraint: a prune passes a key whose lock is held, so the handle stays open until the run exits
    using_key = locked(CACHE / f".{key}.lock", shared=True)  # noqa: F841 - held for its lock, never read
    revision = CACHE / key
    revision.mkdir(parents=True, exist_ok=True)
    with locked(revision / "commits") as record:
        record.seek(0)
        if commit not in record.read().split():
            record.write(commit + "\n")
    # a run keeps its entry fresh from its start, so a concurrent prune passes it by
    os.utime(revision)
    prune(time.time())
    if isinstance(source_of, Path) and "-" in key:
        write_state(revision, source_of)
    if args.pin:
        (revision / "pin").write_text(args.pin + "\n")
    if args.print_bin:
        print(binary(key, source_of, args.bin, args.threads))
        os.utime(revision)
        return
    tree = tree_root(args.tree)
    given = [family_languages(args.language)] if args.bin in PER_FAMILY else []
    if args.bin == "walks":
        given.append(str(args.depth))
    name = (f"{args.bin}-{source_digest(args.bin)}-{tree.name}-{digest(str(tree), 8)}-"
            f"{'-'.join(given).replace(',', '+') or 'all'}.tsv")
    out = revision / name
    recorded = revision / f"{name}.tree"
    state = tree_state(tree)

    def is_current():
        return out.exists() and recorded.exists() and recorded.read_text() == state

    if not is_current():
        built = binary(key, source_of, args.bin, args.threads)
        with locked(revision / f".{name}.lock"):
            if not is_current():
                recorded.unlink(missing_ok=True)
                partial = out.with_suffix(".partial")
                command = [str(built), str(tree), str(partial), *given]
                env = dict(os.environ, RAYON_NUM_THREADS=str(args.threads))
                started = time.monotonic()
                log_path = revision / f"{name}.log"
                print(f"dumping; the bin's stderr goes to {log_path}", file=sys.stderr)
                with log_path.open("w") as log:
                    run = subprocess.run(command, check=False, env=env, stderr=log)
                if run.returncode != 0:
                    tail = log_path.read_text(errors="replace").splitlines()[-20:]
                    sys.exit(f"{args.bin} exited {run.returncode}; the last lines of {log_path}:\n" + "\n".join(tail))
                partial.replace(out)
                recorded.write_text(state)
                print(f"dumped in {time.monotonic() - started:.0f}s", file=sys.stderr)
    else:
        print("cached", file=sys.stderr)
    os.utime(revision)
    log = revision / f"{name}.log"
    if log.exists():
        sys.stderr.write(log.read_text())
    if out.stat().st_size == 0:
        print(f"dump one: the {args.bin} dump of {tree} holds 0 rows for --language {args.language}; a tree with no "
              "file of those languages dumps none", file=sys.stderr)
    print(out)


if __name__ == "__main__":
    main()
