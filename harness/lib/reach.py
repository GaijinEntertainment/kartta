#!/usr/bin/env python3
"""Read each pair an edges delta adds or removes against the includes of its side: whether the caller's file reaches the
callee's file through resolved includes, or a file reaching the caller's does, and which unresolved `#include` of the
caller's closure would reach it.

usage: harness edges reach <base.tsv> <head.tsv> <includes.tsv> [--show added|removed] [--root TREE] [--sample N]
                           [--seed S] [--top N]

The pool is the pairs head alone holds (`added`), or base alone with --show removed, each keyed as `edges delta` keys
it. <includes.tsv> is an `includes` dump of the pool's side, head's for `added` and base's for `removed`. Each pair
lands in one class: `same_file`, where the caller and the callee share a file; `reached`, where the caller's file
reaches the callee's along resolved includes; `via_includer`, where it does not but a file that reaches the caller's
file does, as a header's call into the source file that includes it; and `unreached`. --root reads the
`#include`, `#include_next` and `#import` lines of the caller's closure, its file and every file it reaches, and
counts as `would` an unreached pair whose closure holds a directive that resolved to no file the dump gives its file
and whose spelled path, its leading `./` and `../` dropped, ends the path of the callee's file or of a file reaching
it. A closure file --root cannot read holds no directive and counts in `unread_files`. The directives that would are
tallied by the unreached pairs each serves, --top N (30 by default) listed. Without --root the first line says the
directives were not read. --sample N prints N pairs of each class, drawn by --seed (1 by default): a reached pair with
its shortest include chain, a via_includer pair with the nearest file reaching the caller's file that reaches the
callee's, and an unreached pair, under --root, with its closure's size, the count of its unresolved directives and each
directive that would.
"""

import argparse
import random
import re
from collections import Counter, defaultdict, deque

from delta import fmt, load

CLASSES = ("same_file", "reached", "via_includer", "unreached")
DIRECTIVE = re.compile(r'^\s*#\s*(?:include|include_next|import)\s*[<"]([^>"]+)[>"]')


class Includes:
    """The resolved includes of one dump, with each file an id and a closure a bit set of ids."""

    def __init__(self, path):
        self.ids, self.files, self.out, self.into = {}, [], [], []
        with open(path, encoding="utf-8") as handle:
            for line in handle:
                parts = line.rstrip("\n").split("\t")
                if len(parts) == 8 and parts[1] == "includes":
                    includer, included = self.id(parts[0]), self.id(parts[3])
                    self.out[includer].append(included)
                    self.into[included].append(includer)
        self.forward, self.backward = {}, {}

    def id(self, path):
        if path not in self.ids:
            self.ids[path] = len(self.files)
            self.files.append(path)
            self.out.append([])
            self.into.append([])
        return self.ids[path]

    def closure(self, start, edges, memo):
        """The ids `start` reaches along `edges`, itself included, as a bit set."""
        if start not in memo:
            seen, queue = 1 << start, [start]
            while queue:
                for next_id in edges[queue.pop()]:
                    if not seen >> next_id & 1:
                        seen |= 1 << next_id
                        queue.append(next_id)
            memo[start] = seen
        return memo[start]

    def reaches(self, start):
        return self.closure(start, self.out, self.forward)

    def reached_by(self, start):
        return self.closure(start, self.into, self.backward)

    def chain(self, start, goal):
        """The shortest include chain from `start` to `goal`, as paths."""
        parent, queue = {start: None}, deque([start])
        while queue:
            at = queue.popleft()
            if at == goal:
                path = []
                while at is not None:
                    path.append(self.files[at])
                    at = parent[at]
                return path[::-1]
            for next_id in self.out[at]:
                if next_id not in parent:
                    parent[next_id] = at
                    queue.append(next_id)
        return []

    def nearest_includer(self, caller, goal):
        """The file nearest the caller's, along includes read backwards, that reaches `goal`, with its hops."""
        hops, queue = {caller: 0}, deque([caller])
        while queue:
            at = queue.popleft()
            if at != caller and self.reached_by(goal) >> at & 1:
                return self.files[at], hops[at]
            for prev in self.into[at]:
                if prev not in hops:
                    hops[prev] = hops[at] + 1
                    queue.append(prev)
        return None, 0


def bits(mask):
    while mask:
        low = mask & -mask
        yield low.bit_length() - 1
        mask ^= low


class Directives:
    """The include directives of each file under a root, and the files of a dump each spelled path names."""

    def __init__(self, root, includes):
        self.root, self.includes, self.read, self.unread = root, includes, {}, 0
        self.tails = defaultdict(list)
        for path, file_id in includes.ids.items():
            parts = path.split("/")
            for cut in range(len(parts)):
                self.tails["/".join(parts[cut:])].append(file_id)

    def named(self, spelled):
        """The ids of the files whose path ends with the spelled path, its leading `./` and `../` dropped."""
        parts = spelled.replace("\\", "/").split("/")
        while parts and parts[0] in (".", ".."):
            parts.pop(0)
        return self.tails.get("/".join(parts), ())

    def unresolved(self, file_id):
        """The directives of a file that name no file the dump gives it, each as (line, text, the ids it names). A
        file that cannot be read holds none and counts in `unread`."""
        if file_id not in self.read:
            given = set(self.includes.out[file_id])
            found = []
            try:
                with open(f"{self.root}/{self.includes.files[file_id]}", encoding="utf-8", errors="replace") as handle:
                    for number, text in enumerate(handle, 1):
                        match = DIRECTIVE.match(text)
                        if match:
                            names = self.named(match.group(1))
                            if given.isdisjoint(names):
                                found.append((number, text.strip()[:160], names))
            except OSError:
                self.unread += 1
            self.read[file_id] = found
        return self.read[file_id]


def main():
    parser = argparse.ArgumentParser(usage=__doc__.split("usage: ")[1].split("\n\n")[0])
    parser.add_argument("base")
    parser.add_argument("head")
    parser.add_argument("includes")
    parser.add_argument("--show", choices=("added", "removed"), default="added")
    parser.add_argument("--root")
    parser.add_argument("--sample", type=int, default=0)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--top", type=int, default=30)
    args = parser.parse_args()
    if args.sample < 0 or args.top < 0:
        parser.error("--sample and --top take 0 or more")
    base, head = load(args.base), load(args.head)
    there, side = (base, head) if args.show == "added" else (head, base)
    pool = sorted(key for key in side if key not in there)
    includes = Includes(args.includes)
    placed = [(key, includes.id(key[0]), includes.id(key[3])) for key in pool]
    directives = Directives(args.root, includes) if args.root else None
    classes = {name: [] for name in CLASSES}
    would, serves = {}, Counter()
    for key, caller, callee in placed:
        if caller == callee:
            classes["same_file"].append(key)
        elif includes.reaches(caller) >> callee & 1:
            classes["reached"].append(key)
        elif includes.reached_by(caller) & includes.reached_by(callee):
            classes["via_includer"].append(key)
        else:
            classes["unreached"].append(key)
            if directives:
                target = includes.reached_by(callee)
                found = [(includes.files[file_id], number, text)
                         for file_id in bits(includes.reaches(caller))
                         for number, text, names in directives.unresolved(file_id)
                         if any(target >> name & 1 for name in names)]
                if found:
                    would[key] = sorted(found)
                    serves.update(would[key])
    counts = " ".join(f"{name}={len(keys)}" for name, keys in classes.items())
    tail = (f" would={len(would)} unread_files={directives.unread}" if directives
            else " (no --root: the unresolved includes were not read)")
    print(f"{args.show} pairs={len(pool)} {counts}{tail}")
    if serves:
        listed = sorted(serves.items(), key=lambda item: (-item[1], item[0]))
        print(f"unresolved includes that would reach a callee's file: {len(listed)}, "
              "by the unreached pairs each serves")
        for (path, number, text), count in listed[:args.top]:
            print(f"{count:>8} {path}:{number} {text}")
        if len(listed) > args.top:
            print(f"({len(listed) - args.top} more)")
    if not args.sample:
        return
    for name, keys in classes.items():
        drawn = sorted(random.Random(args.seed).sample(keys, min(args.sample, len(keys))))
        print(f"\n{name}: pool={len(keys)} sampled={len(drawn)}")
        for key in drawn:
            confidence, line = side[key]
            print(fmt(key, confidence, line))
            caller, callee = includes.ids[key[0]], includes.ids[key[3]]
            if name == "reached":
                print(f"    chain: {' -> '.join(includes.chain(caller, callee))}")
            elif name == "via_includer":
                through, hops = includes.nearest_includer(caller, callee)
                chain = " -> ".join(includes.chain(includes.ids[through], callee))
                print(f"    through {through} (hops={hops} above the caller's file): {chain}")
            elif name == "unreached" and directives:
                closure = list(bits(includes.reaches(caller)))
                unresolved = sum(len(directives.unresolved(file_id)) for file_id in closure)
                print(f"    closure={len(closure)} unresolved={unresolved}")
                for path, number, text in would.get(key, ()):
                    print(f"    would: {path}:{number} {text}")


if __name__ == "__main__":
    main()
