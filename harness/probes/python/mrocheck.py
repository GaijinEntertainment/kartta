#!/usr/bin/env python3
"""Judge Python edge pairs against the classes an interpreter builds.

usage: <venv>/bin/python -B mrocheck.py <root> <base.tsv> <head.tsv> [--show CLASS] [--cap N] [--pool new|gone|all85]

Run it with the interpreter of the venv whose site-packages is <root>. For each pair of the pool whose source line
writes `self.name(`, `cls.name(` or `Class.name(`, it imports the caller's module, takes the class, reads `__mro__` as
`_PyType_Lookup` does, and compares the first class whose `__dict__` holds the name with the pair's target.

Pools: `new` head rows at 85 that the base does not hold at 85; `gone` base rows the head drops; `all85` every head row
at 85. Prints `right`, `wrong`, `nomember` (no class of the MRO holds the name: `__getattr__`, an instance attribute),
`skip:<why>`, and with --show the rows of one class.
"""
import argparse
import importlib
import inspect
import os
import re
import signal
import sys
from collections import Counter


def rows(path):
    with open(path, encoding="utf-8", errors="replace") as handle:
        for line in handle:
            fields = line.rstrip("\n").split("\t")
            if len(fields) == 9 and fields[8] in ("read", "write", "update"):
                sys.exit(f"{path}: a `sites` dump without the kind column, written before it; dump it again")
            if len(fields) in (8, 9):
                yield tuple(fields[:8])


class Timeout(Exception):
    pass


def alarm(*_):
    raise Timeout()


MODULES = {}


def module_of(path):
    name = path[:-3] if path.endswith((".py", ".pyi")) else path
    name = name.replace("/", ".")
    if name.endswith(".__init__"):
        name = name[: -len(".__init__")]
    return name


def load(name):
    if name in MODULES:
        return MODULES[name]
    signal.alarm(120)
    devnull = os.open(os.devnull, os.O_WRONLY)
    saved = os.dup(1), os.dup(2)
    os.dup2(devnull, 1)
    os.dup2(devnull, 2)
    try:
        module = importlib.import_module(name)
    except BaseException:  # an import of a tree's module fails in any way, SystemExit included
        module = None
    finally:
        os.dup2(saved[0], 1)
        os.dup2(saved[1], 2)
        for descriptor in (devnull, *saved):
            os.close(descriptor)
        signal.alarm(0)
    MODULES[name] = module
    return module


def class_at(module, path):
    found = module
    for part in path:
        found = getattr(found, part, None)
        if found is None:
            return None
    return found if inspect.isclass(found) else None


def judge(root, row, sources):
    caller_file, caller, _, callee_file, callee, _, _, site = row
    if caller_file not in sources:
        sources[caller_file] = read(root, caller_file)
    lines = sources[caller_file]
    index = int(site) - 1
    if not 0 <= index < len(lines):
        return "skip:line", None
    name = callee.rsplit(".", 1)[-1]
    written = re.search(r"(?<![\w.])([A-Za-z_]\w*)\s*\.\s*" + re.escape(name) + r"\s*\(", lines[index])
    if not written:
        return "skip:shape", None
    receiver = written.group(1)
    module_name = module_of(caller_file)
    module = load(module_name)
    if module is None:
        return "skip:import", None
    if not caller.startswith(module_name + "."):
        return "skip:qn", None
    parts = caller[len(module_name) + 1 :].split(".")
    if receiver in ("self", "cls"):
        cls = class_at(module, parts[:-1])
    else:
        cls = class_at(module, [receiver])
    if cls is None:
        return "skip:class", None
    for klass in cls.__mro__:
        if name in vars(klass):
            break
    else:
        return "nomember", cls.__name__
    qualified = f"{klass.__module__}.{klass.__qualname__}.{name}"
    if qualified == callee:
        return "right", None
    held_in = sys.modules.get(klass.__module__)
    held_file = getattr(held_in, "__file__", "") or ""
    if held_file.endswith(callee_file) and callee.endswith(f".{klass.__qualname__}.{name}"):
        return "right", None
    return "wrong", qualified


def read(root, path):
    try:
        with open(os.path.join(root, path), encoding="utf-8", errors="replace") as handle:
            return handle.read().split("\n")
    except OSError:
        return []


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("root")
    parser.add_argument("base")
    parser.add_argument("head")
    parser.add_argument("--show")
    parser.add_argument("--cap", type=int, default=40)
    parser.add_argument("--pool", default="new", choices=("new", "gone", "all85"))
    args = parser.parse_args()
    sys.path.insert(0, args.root)
    signal.signal(signal.SIGALRM, alarm)
    head = list(rows(args.head))
    base = list(rows(args.base))
    if args.pool == "new":
        known = {row for row in base if row[6] == "85"}
        pool = [row for row in head if row[6] == "85" and row not in known]
    elif args.pool == "gone":
        strip = lambda row: row[:6] + row[7:]
        known = {strip(row) for row in head}
        pool = [row for row in base if strip(row) not in known]
    else:
        pool = [row for row in head if row[6] == "85"]
    tally = Counter()
    shown = 0
    sources = {}
    for row in pool:
        verdict, detail = judge(args.root, row, sources)
        tally[verdict] += 1
        if verdict == args.show and shown < args.cap:
            shown += 1
            line = sources[row[0]][int(row[7]) - 1].strip()[:90]
            print(f"{row[0]}:{row[7]} {row[1]} -> {row[4]} | truth {detail} | {line}", flush=True)
    judged = tally["right"] + tally["wrong"]
    share = 100 * tally["right"] / judged if judged else 0
    print(f"pool={len(pool)} judged={judged} right%={share:.1f} {sorted(tally.items())}", flush=True)
    os._exit(0)


main()
