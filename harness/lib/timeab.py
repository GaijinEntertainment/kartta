#!/usr/bin/env -S python3 -I
"""Two or more binaries on the same arguments under `/usr/bin/time -l`, in turn, for a measuring bin `parity.py perf`
cannot run (`resolution`, `resolver`, `warm`, `whole` ...).

usage: harness time ab <rounds> <bin-a> <bin-b> [<bin-c> ...] [--env K=V ...] -- <args...>

The sides are a, b, c ... in the order given. Round r runs them in that order rotated by r, so two sides alternate
and, over a multiple of the side count of rounds, each side goes first and last equally often.
Prints each run's wall seconds, instructions retired and peak memory footprint, then per side the min, max and median
of each, and a last three lines with each field's medians and each later side's change against a's, so `tail -3`
keeps them.
`uptime` before and after. The binaries' own output goes to /dev/null; run one by hand to read it.
"""

import argparse
import os
import re
import statistics
import string
import subprocess
import sys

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


def main():
    if "--" not in sys.argv:
        sys.exit(__doc__)
    split = sys.argv.index("--")
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("rounds", type=int)
    parser.add_argument("bins", nargs="+", metavar="bin")
    parser.add_argument("--env", action="append", default=[], metavar="K=V")
    args = parser.parse_args(sys.argv[1:split])
    if not 2 <= len(args.bins) <= len(string.ascii_lowercase):
        parser.error(f"give 2 to {len(string.ascii_lowercase)} bins, not {len(args.bins)}")
    rest = sys.argv[split + 1:]
    env = dict(os.environ, **dict(pair.split("=", 1) for pair in args.env))

    print(f"uptime before: {uptime()}", flush=True)
    sides = dict(zip(string.ascii_lowercase, args.bins))
    names = list(sides)
    results = {side: [] for side in sides}
    for round_ in range(args.rounds):
        turn = round_ % len(names)
        for side in names[turn:] + names[:turn]:
            found = run(sides[side], rest, env)
            results[side].append(found)
            print(f"{side} round {round_ + 1} secs={found['secs']:.2f} instructions={found['instructions'] / 1e9:.2f}G "
                  f"footprint={found['footprint_mb']:.0f}MB", flush=True)
    print(f"uptime after: {uptime()}")
    medians = {}
    for side, binary in sides.items():
        print(f"{side}: {binary}")
        for field in FIELDS:
            values = [found[field] for found in results[side]]
            medians[(side, field)] = statistics.median(values)
            print(f"  {field:13} min {min(values):14.2f}  max {max(values):14.2f}  median {medians[(side, field)]:14.2f}")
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
