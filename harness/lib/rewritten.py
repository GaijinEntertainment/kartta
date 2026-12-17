#!/usr/bin/env -S python3 -I
"""Run the `extract` bin over a file set of a tree, each file a substitution file names rewritten first in a scratch
copy, so the candidates of a parse repair compare on real files with no change to the tree or to kartta.

usage: harness symbols rewritten <extract-bin> <root> [--sub F]... [--glob G]... [--rows] [--out F] [file...]

The set is each file given, relative to <root>, each file `rg --files -g G` lists under <root>, and the file each --sub
names on its `path:` line, relative to <root> too (`harness proof substitute --help` gives the form). A file a --sub
names is copied to a temporary directory and rewritten there by every --sub that names it, in the order given, with
line feeds for line ends; the bin reads the copy under the same relative path, so its output names the file as the
tree does. Every other file is read in place. The bin, `dump one <rev> --bin extract --print-bin`, runs on 200 files at
a time in path order, with --rows when given; its stdout goes to --out, whose path is printed, or to stdout, and its
stderr passes through. stderr ends with `files=N rewritten=M`. A --sub that does not apply once, or a path that is no
file under <root>, exits 2 before the bin runs.

Compare candidates by running each with --rows and --out over the same files, the base with no --sub, and reading two
outputs with `harness symbols rowdiff`.
"""

import argparse
import itertools
import posixpath
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from substitute import parse  # noqa: E402 -- a sibling script, imported by path

BATCH = 200


def under(root, path):
    """path written as the relative path under root it names, or None where it leads out of root."""
    normal = posixpath.normpath(Path(path).as_posix())
    if Path(path).is_absolute() or normal == ".." or normal.startswith("../"):
        return None
    return normal if (root / normal).resolve().is_relative_to(root.resolve()) else None


def rewrite(root, scratch, subs):
    """The paths the substitutions name, each copied from root into scratch and rewritten there."""
    rewritten = set()
    for sub in subs:
        try:
            written, find, replace = parse(sub.read_text(encoding="utf-8"))
            path = under(root, written)
            if path is None:
                raise ValueError(f"{written} is no path under {root}")
            if path not in rewritten:
                (scratch / path).parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(root / path, scratch / path)
                rewritten.add(path)
            text = (scratch / path).read_text(encoding="utf-8")
            found = list(re.finditer("(?m)^" + re.escape(find), text))
            if len(found) != 1:
                raise LookupError(f"the find lines occur {len(found)} times in {path}, not once")
        except (OSError, ValueError, LookupError) as error:
            print(f"{sub}: {error}", file=sys.stderr)
            sys.exit(2)
        text = text[:found[0].start()] + replace + text[found[0].end():]
        (scratch / path).write_text(text, encoding="utf-8", newline="")
    return rewritten


def file_set(root, files, globs, rewritten):
    named = list(files)
    for glob in globs:
        found = subprocess.run(["rg", "--files", "-0", "-g", glob], cwd=root, capture_output=True, check=False)
        if found.returncode > 1:
            sys.exit(f"rg --files -g {glob} exited {found.returncode}: {found.stderr.decode(errors='replace')}")
        named.extend(path for path in found.stdout.decode().split("\0") if path)
    normal = {path: under(root, path) for path in named}
    listed = {path for path in normal.values() if path is not None} | rewritten
    missing = sorted({path for path, at in normal.items() if at is None}
                     | {path for path in listed if not (root / path).is_file()})
    if missing:
        print(f"no file under {root}: {', '.join(missing)}", file=sys.stderr)
        sys.exit(2)
    return sorted(listed)


def extract(command, root, paths, rewritten, scratch, sink):
    """Runs command on the paths, BATCH at a time, each rewritten one from scratch and every other from root."""
    for copied, group in itertools.groupby(paths, key=lambda path: path in rewritten):
        group = list(group)
        for start in range(0, len(group), BATCH):
            done = subprocess.run([*command, *group[start:start + BATCH]], cwd=scratch if copied else root,
                                  stdout=sink, check=False)
            if done.returncode:
                sys.exit(f"{command[0]} exited {done.returncode} on the batch from {group[start]}")


def run(command, root, files, globs, subs, out):
    """Runs command over the file set, each file a substitution names from its rewritten copy, and writes its stdout
    to the file out names, or to stdout for None; returns the set's count and the rewritten count."""
    with tempfile.TemporaryDirectory(prefix="rewritten.") as held:
        scratch = Path(held)
        rewritten = rewrite(root, scratch, subs)
        paths = file_set(root, files, globs, rewritten)
        if not paths:
            sys.exit("rewritten: no file to extract; give files, --glob or --sub")
        if out is None:
            extract(command, root, paths, rewritten, scratch, None)
        else:
            with out.open("wb") as sink:
                extract(command, root, paths, rewritten, scratch, sink)
    return len(paths), len(rewritten)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("bin")
    parser.add_argument("root", type=Path)
    parser.add_argument("files", nargs="*")
    parser.add_argument("--sub", action="append", default=[], type=Path)
    parser.add_argument("--glob", action="append", default=[])
    parser.add_argument("--rows", action="store_true")
    parser.add_argument("--out", type=Path)
    args = parser.parse_intermixed_args()
    command = [str(Path(args.bin).resolve()), *(["--rows"] if args.rows else [])]
    counts = run(command, args.root, args.files, args.glob, args.sub, args.out)
    if args.out is not None:
        print(args.out)
    print("files={} rewritten={}".format(*counts), file=sys.stderr)


if __name__ == "__main__":
    main()
