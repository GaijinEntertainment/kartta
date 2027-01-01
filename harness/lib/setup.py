"""Recreate what the repository does not hold, from the configuration.

usage: harness setup all | cache | trees | compilers | probes [name...]

cache      the cache directory's layout
trees      each public tree of the configuration, a shallow fetch of its pinned `rev` at its path; a tree already
           there is checked against its pin and left as it is
compilers  each language reference of compilers/manifest.tsv under <cache>/compilers, at the commit pins.tsv records
           for it, or, for a row with no pin yet, at its ref, whose commit is then added to pins.tsv; a reference
           already there is checked against its pin and left as it is. Then each archive of compilers/archives.tsv
           pinned for this host, a JDK say: downloaded, refused unless its sha256 is the pinned one, unpacked with tar,
           and its root directory moved to <cache>/compilers/<name>; one already there is checked against its pin
probes     every crate and Go probe, built into <cache>/probes
Names after the step select its trees, references or probes. Private trees are never fetched: they come from where the
configuration's `path` says.
"""
import hashlib
import platform
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import catalogue
import harnesscfg

LAYOUT = ["targets", "dumps", "runs", "scratch", "series", "trees", "compilers", "probes", "perf-cache", "grep-index"]
COMPILERS = harnesscfg.ROOT / "compilers"
HOST = f"{platform.system()}-{platform.machine()}".lower()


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
    archives(names)


def pinned(name):
    """The row of archives.tsv for an archive on this host, or None."""
    return next((row for row in read_tsv(COMPILERS / "archives.tsv") if row[:2] == [name, HOST]), None)


def stamped(path):
    """The checksum of the archive that `path` was unpacked from."""
    stamp = path / ".sha256"
    return stamp.read_text().strip() if stamp.exists() else "no pin stamp"


def compiler(name):
    """The directory of an unpacked archive, for a probe that runs it: at its pin, or the command stops."""
    row, path = pinned(name), harnesscfg.cache("compilers", name)
    if row is None:
        harnesscfg.fail(f"{name}: archives.tsv has no row for {HOST}")
    if stamped(path) != row[3]:
        harnesscfg.fail(f"{path} is missing or not at its pin in archives.tsv; move it away and run "
                        f"harness setup compilers {name}")
    return path


def archives(names):
    for name in dict.fromkeys(row[0] for row in read_tsv(COMPILERS / "archives.tsv")):
        if names and name not in names:
            continue
        row = pinned(name)
        if row is None:
            print(f"skip {name}: archives.tsv has no row for {HOST}")
            continue
        _, _, version, sha256, root, url = row
        path = harnesscfg.cache("compilers", name)
        if path.exists():
            at = stamped(path)
            state = "at its pin" if at == sha256 else f"at {at}, NOT its pin {sha256}"
            print(f"have {name}: {path} {state}")
            continue
        print(f"fetch {name} {version} -> {path}", flush=True)
        unpack(path, url, sha256, root)


def unpack(path, url, sha256, root):
    """Download an archive, check its sha256 before anything of it is unpacked, and move its `root` directory to
    `path`, stamped with the checksum. As with `fetch`, the work happens in a hidden directory beside `path`, so a
    failed or interrupted run leaves nothing there."""
    path.parent.mkdir(parents=True, exist_ok=True)
    part = Path(tempfile.mkdtemp(prefix=f".{path.name}.", dir=path.parent))
    try:
        archive = part / "archive"
        subprocess.run(["curl", "-fsSL", "-o", str(archive), url], check=True)
        with archive.open("rb") as data:
            got = hashlib.file_digest(data, "sha256").hexdigest()
        if got != sha256:
            harnesscfg.fail(f"{url}: sha256 {got}, not the pinned {sha256}; nothing was unpacked")
        subprocess.run(["tar", "-xf", str(archive), "-C", str(part)], check=True)
        archive.unlink()
        (part / root / ".sha256").write_text(f"{sha256}\n")
        (part / root).rename(path)
    finally:
        shutil.rmtree(part, ignore_errors=True)


def build_probes(names):
    for name, (kind, _) in catalogue.CATALOGUE.items():
        if kind in ("crate", "go") and (not names or name in names):
            catalogue.build(name)


STEPS = {"cache": cache, "trees": trees, "compilers": compilers, "probes": build_probes}
KNOWN = {
    "cache": lambda: set(),
    "trees": lambda: {tree["name"] for tree in harnesscfg.trees()},
    "compilers": lambda: {row[0] for name in ("manifest.tsv", "archives.tsv") for row in read_tsv(COMPILERS / name)},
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
