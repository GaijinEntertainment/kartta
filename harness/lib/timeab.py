#!/usr/bin/env -S python3 -I
"""Two to 26 binaries on the same arguments under `/usr/bin/time -l`, in turn, for a measuring bin `parity.py perf`
cannot run (`resolution`, `resolver`, `warm`, `whole` ...).

usage: harness time ab <rounds> [<name>=]<bin-a> [<name>=]<bin-b> [[<name>=]<bin-c> ...] [--env K=V ...] [--out FILE]
                       [--before CMD] -- <args...>

A side is named by the text before the first `=` of its argument, a revision or a label, or else by its letter, a,
b, c ... in the order given; an argument that names an existing file is a bin, whatever it holds. Round r runs the
sides in their order rotated by r, so two sides alternate and, over a multiple of the side count of rounds, each side
goes first and last equally often.
Prints each run's wall seconds, instructions retired and peak memory footprint, then per side the min, max and median
of each, and a last three lines with each field's medians and each later side's change against the first's, so
`tail -3` keeps them.
`uptime` before and after. --out FILE keeps the figures as JSON, written again after each run: the arguments and the
--before command, the uptimes, each side's name and bin, and each run's round, place in the round and figures; a
missing directory of FILE is made before the first run. The binaries' own output goes to /dev/null; run one by hand
to read it.
--before CMD runs CMD through `sh -c` before each run, outside its measurement, with the run's environment and
TIMEAB_SIDE set to the side's name, to drop a cache or reset a side's state; a CMD that fails stops the run.
"""

import argparse
import json
import os
import re
import statistics
import string
import subprocess
import sys
import tempfile

FIELDS = {
    "secs": re.compile(r"^\s*([\d.]+) real"),
    "instructions": re.compile(r"^\s*(\d+)\s+instructions retired"),
    "footprint_mb": re.compile(r"^\s*(\d+)\s+peak memory footprint"),
}


def uptime():
    return subprocess.run(["uptime"], capture_output=True, text=True).stdout.strip()


def run(binary, args, env):
    done = subprocess.run(["/usr/bin/time", "-l", binary, *args], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                          text=True, env=env)
    if done.returncode != 0:
        sys.exit(f"{binary} exited {done.returncode}:\n{done.stderr[-2000:]}")
    found = {}
    for line in done.stderr.splitlines():
        for field, pattern in FIELDS.items():
            match = pattern.match(line)
            if match:
                found[field] = float(match.group(1))
    found["footprint_mb"] = found.get("footprint_mb", float("nan")) / 1e6
    return found


def name_sides(bins):
    """Each side's name and bin, in the order given."""
    sides = {}
    for letter, arg in zip(string.ascii_lowercase, bins):
        name, binary = (letter, arg) if os.path.exists(arg) or "=" not in arg else arg.split("=", 1)
        if not name or name in sides:
            sys.exit(f"each side needs a name of its own: {arg!r}")
        sides[name] = binary
    return sides


def keep(path, record):
    if path:
        handle, held = tempfile.mkstemp(dir=os.path.dirname(os.path.abspath(path)), prefix=".timeab.")
        with os.fdopen(handle, "w") as out:
            json.dump(record, out, indent=1)
        os.replace(held, path)


def main():
    if "--" not in sys.argv:
        sys.exit(__doc__)
    split = sys.argv.index("--")
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("rounds", type=int)
    parser.add_argument("bins", nargs="+", metavar="bin")
    parser.add_argument("--env", action="append", default=[], metavar="K=V")
    parser.add_argument("--out", metavar="FILE")
    parser.add_argument("--before", metavar="CMD")
    args = parser.parse_args(sys.argv[1:split])
    if not 2 <= len(args.bins) <= len(string.ascii_lowercase):
        parser.error(f"give 2 to {len(string.ascii_lowercase)} bins, not {len(args.bins)}")
    rest = sys.argv[split + 1:]
    env = dict(os.environ, **dict(pair.split("=", 1) for pair in args.env))

    sides = name_sides(args.bins)
    if args.out:
        os.makedirs(os.path.dirname(os.path.abspath(args.out)), exist_ok=True)
    names = list(sides)
    results = {side: [] for side in sides}
    record = {"args": rest, "env": args.env, "before": args.before, "rounds": args.rounds, "uptime_before": uptime(),
              "uptime_after": None,
              "sides": [{"name": side, "bin": binary, "runs": results[side]} for side, binary in sides.items()]}
    print(f"uptime before: {record['uptime_before']}", flush=True)
    for round_ in range(args.rounds):
        turn = round_ % len(names)
        for place, side in enumerate(names[turn:] + names[:turn], 1):
            if args.before:
                before = subprocess.run(["sh", "-c", args.before], capture_output=True, text=True,
                                        env=dict(env, TIMEAB_SIDE=side))
                if before.returncode != 0:
                    sys.exit(f"--before exited {before.returncode} before {side} round {round_ + 1}:\n"
                             f"{(before.stdout + before.stderr)[-2000:]}")
            found = run(sides[side], rest, env)
            results[side].append(dict(found, round=round_ + 1, place=place))
            keep(args.out, record)
            print(f"{side} round {round_ + 1} secs={found['secs']:.2f} instructions={found['instructions'] / 1e9:.2f}G "
                  f"footprint={found['footprint_mb']:.0f}MB", flush=True)
    record["uptime_after"] = uptime()
    keep(args.out, record)
    print(f"uptime after: {record['uptime_after']}")
    medians = {}
    for side, binary in sides.items():
        print(f"{side}: {binary}")
        for field in FIELDS:
            values = [found[field] for found in results[side]]
            medians[(side, field)] = statistics.median(values)
            print(f"  {field:13} min {min(values):14.2f}  max {max(values):14.2f}  "
                  f"median {medians[(side, field)]:14.2f}")
    first, later = names[0], names[1:]
    for field in FIELDS:
        base = medians[(first, field)]
        line = f"{','.join(later)} vs {first} median {field:13} {first} {base:14.2f}"
        for side in later:
            head = medians[(side, field)]
            change = (head - base) / base * 100 if base else float("nan")
            line += f"  {side} {head:14.2f}  {change:+6.2f}%"
        print(line)


if __name__ == "__main__":
    main()
