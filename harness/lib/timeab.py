#!/usr/bin/env -S python3 -I
"""Two binaries on the same arguments under `/usr/bin/time -l`, alternating, the sides taking turns going first, for
a measuring bin `parity.py perf` cannot run (`resolution`, `resolver`, `warm`, `whole` ...).

usage: harness time ab <rounds> <bin-a> <bin-b> [--env K=V ...] -- <args...>

Prints each run's wall seconds, instructions retired and peak memory footprint, then per side the min, max and median
of each, and a last three lines with each field's two medians and b's change against a's, so `tail -3` keeps them.
`uptime` before and after. The binaries' own output goes to /dev/null; run one by hand to read it.
"""

import argparse
import os
import re
import statistics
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
    parser.add_argument("bin_a")
    parser.add_argument("bin_b")
    parser.add_argument("--env", action="append", default=[], metavar="K=V")
    args = parser.parse_args(sys.argv[1:split])
    rest = sys.argv[split + 1:]
    env = dict(os.environ, **dict(pair.split("=", 1) for pair in args.env))

    print(f"uptime before: {uptime()}", flush=True)
    sides = {"a": args.bin_a, "b": args.bin_b}
    results = {"a": [], "b": []}
    for round_ in range(args.rounds):
        for side in ("a", "b") if round_ % 2 == 0 else ("b", "a"):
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
    for field in FIELDS:
        base, head = medians[("a", field)], medians[("b", field)]
        change = (head - base) / base * 100 if base else float("nan")
        print(f"b vs a median {field:13} a {base:14.2f}  b {head:14.2f}  {change:+6.2f}%")


if __name__ == "__main__":
    main()
