#!/usr/bin/env -S python3 -I
"""A bin's linked bytes by crate, object and section, read from the link map ld64 writes, which counts the static data,
a grammar's parse tables among it, that `time symsize` cannot see in function symbols.

usage: harness time linkmap <map>                                     read a map
       harness time linkmap <checkout> <target-dir> [--package P] [--bin B] [--profile PROFILE] [--threads N]
                            [--map FILE]                              link a bin with a map, then read it

The second form runs `cargo rustc --locked --profile PROFILE -p P --bin B` (default the release profile of
kartta-mcp's kartta-mcp) in the checkout, with CARGO_TARGET_DIR set to <target-dir> and CARGO_BUILD_JOBS to --threads
(default 2), passing the linker `-map` so ld64 writes the map to --map (default `<target-dir>/<bin>.map`); a revision
gets a checkout of its own (`git worktree add --detach`) and a target directory of its own. Only the final link takes
the flag, so a warm target relinks the bin alone. A profile with `lto` merges the Rust crates' code into one object,
while the C objects of the grammars stay apart; read crates under the release profile.

Each symbol of the map is counted in the section whose address range holds it, against the crate of the file that
defines it: `lib<crate>-<hash>.rlib` or `lib<crate>.a` for an archive member, `<crate>-<hash>.<cgu>.rcgu.o` for a
Rust object, the file's own name otherwise, and `linker` for what the linker synthesized. Prints the bytes of each
section with the share of them its symbols account for, then the crates by bytes, each with its bytes per section, then
the --top objects (default 30), each an archive member or an object file, the same way. The symbols the linker dead
stripped are left out, since the bin holds none of their bytes.
"""

import argparse
import bisect
import collections
import os
import re
import subprocess
import sys
from pathlib import Path

SECTION = re.compile(r"0x([0-9A-Fa-f]+)\s+0x([0-9A-Fa-f]+)\s+(\S+)\s+(\S+)\s*")
SYMBOL = re.compile(r"0x([0-9A-Fa-f]+)\s+0x([0-9A-Fa-f]+)\s+\[\s*(\d+)\]\s")
OBJECT = re.compile(r"\[\s*(\d+)\]\s(.*)")
MEMBER = re.compile(r"(.*?)(?:\[\s*\d+\])?\((.*)\)")
ARCHIVE = re.compile(r"lib(.+?)(?:-[0-9a-f]{16})?\.(?:rlib|a)")
RUST_OBJECT = re.compile(r"([A-Za-z0-9_]+)(?:-[0-9a-f]{16})?\..*\.rcgu\.o")


def origin(path):
    """The crate and the object of one entry of the map's object files."""
    if path == "linker synthesized":
        return "linker", "linker synthesized"
    member = MEMBER.fullmatch(path)
    if member:
        archive = os.path.basename(member.group(1))
        named = ARCHIVE.fullmatch(archive)
        return (named.group(1) if named else archive), f"{archive}({member.group(2)})"
    name = os.path.basename(path)
    rust = RUST_OBJECT.fullmatch(name)
    return (rust.group(1) if rust else name), name


def read_map(lines):
    """The map's sections as (start, size, name) and its symbols as (address, size, file index), and the object files
    by index."""
    objects, sections, symbols, part = {}, [], [], None
    for line in lines:
        if line.startswith("# "):
            heading = line[2:].rstrip()
            part = heading if heading in ("Object files:", "Sections:", "Symbols:", "Dead Stripped Symbols:") else part
            continue
        if part == "Object files:":
            entry = OBJECT.match(line)
            if entry:
                objects[int(entry.group(1))] = entry.group(2).rstrip("\n")
        elif part == "Sections:":
            row = SECTION.fullmatch(line.rstrip("\n"))
            if row:
                sections.append((int(row.group(1), 16), int(row.group(2), 16), f"{row.group(3)},{row.group(4)}"))
        elif part == "Symbols:":
            row = SYMBOL.match(line)
            if row:
                symbols.append((int(row.group(1), 16), int(row.group(2), 16), int(row.group(3))))
    return objects, sorted(sections), symbols


def attribute(objects, sections, symbols):
    """Bytes per section, per (crate, section) and per (file index, section), and the crate and object name of each
    file index."""
    starts = [start for start, _, _ in sections]
    in_section, by_crate, by_object = (collections.Counter() for _ in range(3))
    named = {}
    for address, size, index in symbols:
        at = bisect.bisect_right(starts, address) - 1
        if at < 0 or address >= sections[at][0] + sections[at][1] or not size:
            continue
        section = sections[at][2]
        if index not in named:
            named[index] = origin(objects.get(index, f"file {index}"))
        in_section[section] += size
        by_crate[(named[index][0], section)] += size
        by_object[(index, section)] += size
    return in_section, by_crate, by_object, named


def table(counts):
    """Rows of (key, total, {section: bytes}), largest total first, ties by key."""
    rows = collections.defaultdict(collections.Counter)
    for (name, section), size in counts.items():
        rows[name][section] += size
    return sorted(((name, sum(row.values()), row) for name, row in rows.items()), key=lambda row: (-row[1], row[0]))


def report(lines, top):
    objects, sections, symbols = read_map(lines)
    if not sections or not symbols:
        sys.exit("no section or no symbol table read: is it an ld64 link map?")
    in_section, by_crate, by_object, named = attribute(objects, sections, symbols)
    total = sum(size for _, size, _ in sections)
    print(f"sections: {len(sections)}, {total} bytes; symbols: {len(symbols)} in {len(objects)} files")
    for _, size, name in sorted(sections, key=lambda section: (-section[1], section[2])):
        share = in_section[name] / size * 100 if size else 0.0
        print(f"  {size:12}  {name}  {share:.1f}% in symbols")
    crates = table(by_crate)
    print(f"crates: {len(crates)}")
    for crate, size, row in crates:
        print(f"  {size:12}  {crate}  " + " ".join(f"{section}={bytes_}" for section, bytes_ in row.most_common()))
    shown = table(by_object)
    print(f"objects: the {min(top, len(shown))} largest of {len(shown)}")
    for index, size, row in shown[:top]:
        print(f"  {size:12}  {named[index][0]}  {named[index][1]}  "
              + " ".join(f"{section}={bytes_}" for section, bytes_ in row.most_common()))


def link(args):
    """Link the bin with a map and return the map's path."""
    map_path = Path(args.map or Path(args.target_dir) / f"{args.bin}.map").resolve()
    command = ["cargo", "rustc", "--locked", "--profile", args.profile, "-p", args.package, "--bin", args.bin, "--",
               "-C", f"link-arg=-Wl,-map,{map_path}"]
    env = dict(os.environ, CARGO_TARGET_DIR=str(Path(args.target_dir).resolve()), CARGO_BUILD_JOBS=str(args.threads))
    if subprocess.run(command, cwd=args.checkout, env=env).returncode != 0 or not map_path.is_file():
        sys.exit(f"cargo rustc linked no map at {map_path}")
    print(f"map: {map_path}")
    return map_path


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("source", metavar="map|checkout")
    parser.add_argument("target_dir", nargs="?", metavar="target-dir")
    parser.add_argument("--package", default="kartta-mcp")
    parser.add_argument("--bin", default="kartta-mcp")
    parser.add_argument("--profile", default="release")
    parser.add_argument("--threads", type=int, default=2)
    parser.add_argument("--map", metavar="FILE")
    parser.add_argument("--top", type=int, default=30)
    args = parser.parse_args()
    if args.top < 0:
        parser.error("--top takes 0 or more")
    if os.path.isdir(args.source):
        if not args.target_dir:
            parser.error("a checkout needs a target directory of its own")
        args.checkout = args.source
        map_path = link(args)
    elif args.target_dir:
        parser.error(f"{args.source} is no checkout directory, and a map takes no target directory")
    else:
        map_path = Path(args.source)
    with open(map_path, errors="replace") as lines:
        report(lines, args.top)


if __name__ == "__main__":
    main()
