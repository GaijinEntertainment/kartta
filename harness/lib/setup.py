"""Recreate what the repository does not hold, from the configuration.

usage: harness setup all | cache | trees | compilers | probes [name...]

cache      the cache directory's layout
trees      each public tree of the configuration, a shallow fetch of its pinned `rev` at its path; a tree already
           there is checked against its pin and left as it is
compilers  each language reference of compilers/manifest.tsv under <cache>/compilers, at the commit pins.tsv records
           for it, or, for a row with no pin yet, at its ref, whose commit is then added to pins.tsv; a reference
           already there is checked against its pin and left as it is
probes     every crate and Go probe, built into <cache>/probes
Names after the step select its trees, references or probes. Private trees are never fetched: they come from where the
configuration's `path` says.
"""
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import catalogue
import harnesscfg

LAYOUT = ["targets", "dumps", "runs", "scratch", "series", "trees", "compilers", "probes", "perf-cache", "grep-index"]
COMPILERS = harnesscfg.ROOT / "compilers"


def git(*args, cwd=None):
    subprocess.run(["git", *args], cwd=cwd, check=True)


def head(path):
    out = subprocess.run(["git", "-C", str(path), "rev-parse", "HEAD"], capture_output=True, text=True)
    return out.stdout.strip() if out.returncode == 0 else None


def have(name, path, pin):
    """Report a checkout already at `path` against its pin, and whether there is one."""
    if not path.exists():
        return False
    at = head(path)
    if at is None:
        harnesscfg.fail(f"{name}: {path} exists and is not a git checkout; move it away and run setup again")
    state = "at its pin" if pin is None or at == pin else f"at {at}, NOT its pin {pin}"
    print(f"have {name}: {path} {state}")
    return True


def fetch(path, url, commit, sparse=None):
    """A shallow checkout of one commit, by fetching the commit itself so a moved branch does not change it. It is built
    in a new hidden directory beside `path` and renamed into place, so a fetch that fails or is interrupted leaves no
    checkout and the next run fetches again."""
    path.parent.mkdir(parents=True, exist_ok=True)
    part = Path(tempfile.mkdtemp(prefix=f".{path.name}.", dir=path.parent))
    try:
        git("init", "-q", cwd=part)
        git("remote", "add", "origin", url, cwd=part)
        if sparse:
            git("config", "remote.origin.partialclonefilter", "blob:none", cwd=part)
            git("sparse-checkout", "set", *sparse, cwd=part)
        git("fetch", "-q", "--depth", "1", *(["--filter=blob:none"] if sparse else []), "origin", commit, cwd=part)
        git("checkout", "-q", "--detach", "FETCH_HEAD", cwd=part)
        part.rename(path)
    finally:
        shutil.rmtree(part, ignore_errors=True)


def cache(_names):
    for name in LAYOUT:
        harnesscfg.cache(name).mkdir(parents=True, exist_ok=True)
    print(f"cache: {harnesscfg.cache()}")


def trees(names):
    for tree in harnesscfg.trees():
        if tree["private"] or (names and tree["name"] not in names):
            continue
        for key in ("url", "rev"):
            if key not in tree:
                harnesscfg.fail(f"public tree `{tree['name']}` has no key `{key}`: {harnesscfg.EXAMPLE} documents it")
        path = tree["path"]
        if have(tree["name"], path, tree["rev"]):
            continue
        print(f"fetch {tree['name']} {tree['rev'][:12]} -> {path}", flush=True)
        fetch(path, tree["url"], tree["rev"])


def read_tsv(path):
    rows = []
    for line in path.read_text().splitlines():
        if line.strip():
            rows.append(line.split("\t"))
    return rows


def compilers(names):
    pins = {row[0]: row[2] for row in read_tsv(COMPILERS / "pins.tsv") if len(row) >= 3}
    for name, url, ref, sparse in read_tsv(COMPILERS / "manifest.tsv"):
        if names and name not in names:
            continue
        path = harnesscfg.cache("compilers", name)
        if have(name, path, pins.get(name)):
            continue
        sparse = None if sparse == "-" else sparse.split()
        if name in pins:
            print(f"fetch {name} {pins[name][:12]} -> {path}", flush=True)
            fetch(path, url, pins[name], sparse)
            continue
        print(f"clone {name} {ref} -> {path}, then pin it", flush=True)
        clone = ["clone", "-q", "--depth", "1", "--branch", ref]
        if sparse:
            git(*clone, "--filter=blob:none", "--sparse", url, str(path))
            git("sparse-checkout", "set", *sparse, cwd=path)
        else:
            git(*clone, url, str(path))
        with (COMPILERS / "pins.tsv").open("a") as out:
            out.write(f"{name}\t{ref}\t{head(path)}\n")


def build_probes(names):
    for name, (kind, _) in catalogue.CATALOGUE.items():
        if kind in ("crate", "go") and (not names or name in names):
            catalogue.build(name)


STEPS = {"cache": cache, "trees": trees, "compilers": compilers, "probes": build_probes}
KNOWN = {
    "cache": lambda: set(),
    "trees": lambda: {tree["name"] for tree in harnesscfg.trees()},
    "compilers": lambda: {row[0] for row in read_tsv(COMPILERS / "manifest.tsv")},
    "probes": lambda: {name for name, (kind, _) in catalogue.CATALOGUE.items() if kind in ("crate", "go")},
}


def main(argv):
    if not argv or argv[0] not in (*STEPS, "all"):
        print(__doc__, file=sys.stderr)
        return 2
    step, names = argv[0], set(argv[1:])
    steps = list(STEPS) if step == "all" else [step]
    known = set().union(*(KNOWN[name]() for name in steps))
    unknown = sorted(names - known)
    if unknown:
        harnesscfg.fail(f"setup {step} knows no {', '.join(unknown)}; it knows {', '.join(sorted(known))}")
    for name in steps:
        STEPS[name](names)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
