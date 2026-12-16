#!/usr/bin/env -S python3 -I
"""K synthetic revisions of a repository's HEAD, each changing M files, in a local clone.

usage: harness refresh revisions <repo> <out> <K> <M> [--seed S] [-- <pathspec>...]

Clones <repo> into <out>, which must not exist, and commits a chain of K revisions on top of HEAD there, tagged
rev-1 to rev-K; rev-0 tags HEAD. Revision i is revision i-1 with a line feed appended to M files, drawn at random
(seeded, default 1) from HEAD's regular files that the pathspecs select, every one when none is given; a symlink or a
submodule is never drawn. No line moves, so a revision changes the bytes and sizes of M files and leaves every symbol
where it was; against rev-0, revision i changes at most i*M files. The work tree and the index of <out> stay at HEAD,
and <repo> is left as it was. Check out `rev-<i>` in <out>, or give each slot of a measurement its own clone:
`git clone -q <out> <slot> && git -C <slot> checkout -q rev-<i>`. The same HEAD, K, M, seed and pathspecs give the
same commit hashes.

Prints one `rev-<i> <hash>` line per revision from rev-0, and on stderr the regular files the draw held and the
symlinks and submodules it set aside. Exit 2 on a usage error, an existing <out>, an <out> inside <repo> or an M past
the files the draw holds, before anything is written; exit 1 when git fails.
"""
import argparse
import collections
import itertools
import os
import random
import subprocess
import sys
import tempfile
from pathlib import Path

IDENTITY = b"harness <harness@localhost> 0 +0000"
REGULAR = (b"100644", b"100755")
CHUNK = 1 << 20


def git(repo, *args, env=None):
    done = subprocess.run(["git", "-C", str(repo), *args], capture_output=True, env=env)
    if done.returncode:
        sys.exit(f"revisions: git {' '.join(map(str, args))} failed in {repo}:\n{done.stderr.decode(errors='replace')}")
    return done.stdout


def source_roots(repo):
    toplevel = subprocess.run(["git", "-C", str(repo), "rev-parse", "--show-toplevel"], capture_output=True, text=True)
    roots = [Path(repo).resolve()]
    if toplevel.returncode == 0:
        roots.append(Path(toplevel.stdout.strip()).resolve())
    return roots


def listing(repo, pathspecs, env):
    lister = subprocess.Popen(["git", "-C", str(repo), "ls-files", "-s", "-z", "--", *pathspecs],
                              stdout=subprocess.PIPE, env=env)
    buffered = b""
    for chunk in iter(lambda: lister.stdout.read(CHUNK), b""):
        *entries, buffered = (buffered + chunk).split(b"\0")
        for entry in entries:
            info, path = entry.split(b"\t", 1)
            mode, blob, _ = info.split(b" ")
            yield path, mode, blob
    if lister.wait():
        sys.exit(f"revisions: git ls-files failed in {repo}")


def blob_size(reader, blob):
    reader.stdin.write(blob + b"\n")
    reader.stdin.flush()
    return int(reader.stdout.readline().split()[2])


def copy_blob(reader, size, write):
    while size:
        chunk = reader.stdout.read(min(size, CHUNK))
        write(chunk)
        size -= len(chunk)
    reader.stdout.read(1)


def quoted(path):
    return b'"' + path.replace(b"\\", b"\\\\").replace(b'"', b'\\"').replace(b"\n", b"\\n") + b'"'


def commit_chain(out, base, k, draws):
    reader = subprocess.Popen(["git", "-C", str(out), "cat-file", "--batch"], stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE)
    writer = subprocess.Popen(["git", "-C", str(out), "fast-import", "--quiet", "--done"], stdin=subprocess.PIPE)
    write = writer.stdin.write
    appended = collections.Counter()
    write(b"reset refs/tags/rev-0\nfrom %s\n\n" % base.encode())
    for number, drawn in enumerate(draws, 1):
        message = b"revision %d of %d: a line feed appended to %d files\n" % (number, k, len(drawn))
        parent = base.encode() if number == 1 else b":%d" % (number - 1)
        write(b"commit refs/tags/rev-%d\nmark :%d\nauthor %s\ncommitter %s\ndata %d\n%sfrom %s\n"
              % (number, number, IDENTITY, IDENTITY, len(message), message, parent))
        for path, mode, blob in drawn:
            appended[path] += 1
            size = blob_size(reader, blob)
            write(b"M %s inline %s\ndata %d\n" % (mode, quoted(path), size + appended[path]))
            copy_blob(reader, size, write)
            write(b"\n" * (appended[path] + 1))
        write(b"\n")
    write(b"done\n")
    writer.stdin.close()
    reader.stdin.close()
    if writer.wait() or reader.wait():
        sys.exit(f"revisions: git fast-import or cat-file failed in {out}")


def count(text):
    value = int(text)
    if value < 1:
        raise argparse.ArgumentTypeError(f"{value} is not a positive count")
    return value


def main():
    parser = argparse.ArgumentParser(prog="harness refresh revisions",
                                     usage="%(prog)s <repo> <out> <K> <M> [--seed S] [-- <pathspec>...]")
    parser.add_argument("repo")
    parser.add_argument("out", type=Path)
    parser.add_argument("k", metavar="K", type=count)
    parser.add_argument("m", metavar="M", type=count)
    parser.add_argument("pathspecs", metavar="pathspec", nargs="*", default=[])
    parser.add_argument("--seed", type=int, default=1)
    args = parser.parse_args()
    if args.out.exists():
        parser.error(f"{args.out} exists")
    if any(args.out.resolve().is_relative_to(root) for root in source_roots(args.repo)):
        parser.error(f"{args.out} lies inside {args.repo}, which would change it")
    base = git(args.repo, "rev-parse", "--verify", "HEAD^{commit}").decode().strip()
    with tempfile.TemporaryDirectory(prefix="revisions.") as held:
        env = dict(os.environ, GIT_INDEX_FILE=str(Path(held) / "index"))
        git(args.repo, "read-tree", base, env=env)
        modes = collections.Counter(mode in REGULAR for _, mode, _ in listing(args.repo, args.pathspecs, env))
        files, set_aside = modes[True], modes[False]
        if args.m > files:
            parser.error(f"M is {args.m}, past the {files} regular files the draw holds")
        rng = random.Random(args.seed)
        draws = [rng.sample(range(files), args.m) for _ in range(args.k)]
        drawn = set(itertools.chain.from_iterable(draws))
        regular = (entry for entry in listing(args.repo, args.pathspecs, env) if entry[1] in REGULAR)
        records = {index: entry for index, entry in enumerate(regular) if index in drawn}
    git(".", "clone", "-q", "--local", args.repo, args.out)
    commit_chain(args.out, base, args.k, ([records[index] for index in draw] for draw in draws))
    hashes = git(args.out, "rev-parse", *(f"rev-{number}" for number in range(args.k + 1))).decode().split()
    for number, commit in enumerate(hashes):
        print(f"rev-{number} {commit}")
    print(f"revisions: {args.k} of {args.m} files each in {args.out}, drawn from {files} regular files; "
          f"{set_aside} symlinks and submodules set aside", file=sys.stderr)


if __name__ == "__main__":
    main()
