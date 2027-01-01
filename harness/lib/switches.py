#!/usr/bin/env -S python3 -I
"""Split an extraction's instruction gap by the work behind it: one `extract-time` bin, run once per named
environment switch and once with none. It reads the instructions retired, which macOS alone gives.

usage: harness time switches <rev|checkout|bin> <root> <name>=<VAR>=<V>[,<VAR>=<V>...]... [--language L[,L...]]
                             [--rounds N] [--threads N] [--out FILE]

A switch is one or more environment variables that the measured code reads to skip one piece of work, added to a
checkout for the measurement. The first argument is the bin when it names an existing file; otherwise it is a revision
or a checkout, whose bin `harness dump one <rev|checkout> --bin extract-time --print-bin` builds once, a checkout as it
stands. The side `none` sets no switch, and no side inherits a switch's variable from the caller's environment.
Round r runs `none` and then the switches in their order, rotated by r, each with RAYON_NUM_THREADS set to --threads
(default 2, and no switch sets it) and one extraction round of the languages --language names (default every
language); --rounds defaults to 1.
Prints each run's figures as `time ab` does, then per side the min, max and median of each, and last one line per
switch: the median instructions `none` retires beyond the switch's, which is what the work the
switch turns off costs, also as a share of `none`'s, beside the min-max range of `none`'s runs. A switch the bin does
not read saves nothing beyond that range. `uptime` before and after. --out FILE keeps the figures as JSON, written again
after each run: the arguments, the bin, the uptimes, and each side's switch and runs.
"""

import argparse
import os
import re
import statistics
import subprocess
import sys
from pathlib import Path

import timeab
from measure import shown

NONE = "none"
VARIABLE = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")


def parse_switch(arg):
    """A `<name>=<VAR>=<V>[,<VAR>=<V>...]` argument as its name and its variables."""
    name, _, spec = arg.partition("=")
    settings = {}
    for part in spec.split(","):
        variable, equals, value = part.partition("=")
        if not equals or not VARIABLE.fullmatch(variable) or variable in settings:
            sys.exit(f"a switch is <name>=<VAR>=<V>[,<VAR>=<V>...], each VAR once: {arg!r}")
        if variable == "RAYON_NUM_THREADS":
            sys.exit(f"RAYON_NUM_THREADS is --threads on every side, never a switch: {arg!r}")
        settings[variable] = value
    if not name or name == NONE:
        sys.exit(f"a switch needs a name other than {NONE!r}: {arg!r}")
    return name, settings


def extract_time_bin(target, threads):
    """The bin `target` names, or the `extract-time` bin `dump one` builds at the revision or checkout it names."""
    if os.path.isfile(target):
        return target
    command = [sys.executable, str(Path(__file__).with_name("dumpcache.py")), target, "--bin", "extract-time",
               "--print-bin", "--threads", str(threads)]
    built = subprocess.run(command, stdout=subprocess.PIPE, text=True)
    if built.returncode != 0:
        sys.exit(f"dump one built no extract-time bin for {target!r} (exit {built.returncode})")
    return built.stdout.splitlines()[-1]


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("target", metavar="rev|checkout|bin")
    parser.add_argument("root")
    parser.add_argument("switches", nargs="+", metavar="name=VAR=V[,VAR=V...]")
    parser.add_argument("--language", default="", help="languages, comma-separated (default every language)")
    parser.add_argument("--rounds", type=int, default=1)
    parser.add_argument("--threads", type=int, default=2)
    parser.add_argument("--out", metavar="FILE")
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("--rounds takes 1 or more")
    sides = {NONE: {}}
    for arg in args.switches:
        name, settings = parse_switch(arg)
        if name in sides:
            sys.exit(f"each switch needs a name of its own: {arg!r}")
        sides[name] = settings
    switched = {variable for settings in sides.values() for variable in settings}
    inherited = {key: value for key, value in os.environ.items() if key not in switched}
    inherited["RAYON_NUM_THREADS"] = str(args.threads)

    binary = extract_time_bin(args.target, args.threads)
    run_args = [args.root, "1"] + ([args.language] if args.language else [])
    names = list(sides)
    results = {name: [] for name in names}
    record = {"args": sys.argv[1:], "bin": binary, "uptime_before": timeab.uptime(), "uptime_after": None,
              "sides": [{"name": name, "switch": settings, "runs": results[name]} for name, settings in sides.items()]}
    print(f"bin: {binary}")
    print(f"uptime before: {record['uptime_before']}", flush=True)
    for round_ in range(args.rounds):
        turn = round_ % len(names)
        for place, name in enumerate(names[turn:] + names[:turn], 1):
            found = timeab.run(binary, run_args, dict(inherited, **sides[name]))
            if "instructions" not in found:
                sys.exit("time switches compares the instructions retired, which macOS alone gives")
            results[name].append(dict(found, round=round_ + 1, place=place))
            timeab.keep(args.out, record)
            print(f"{name} round {round_ + 1} {shown(found)}", flush=True)
    record["uptime_after"] = timeab.uptime()
    timeab.keep(args.out, record)
    print(f"uptime after: {record['uptime_after']}")
    medians = {}
    for name, settings in sides.items():
        print(f"{name}: {','.join(f'{key}={value}' for key, value in settings.items()) or 'no switch'}")
        for field in found:
            values = [kept[field] for kept in results[name]]
            medians[(name, field)] = statistics.median(values)
            print(f"  {field:15} min {min(values):14.2f}  max {max(values):14.2f}  "
                  f"median {medians[(name, field)]:14.2f}")
    base = medians[(NONE, "instructions")]
    spread = [found["instructions"] / 1e9 for found in results[NONE]]
    for name in names[1:]:
        saved = base - medians[(name, "instructions")]
        share = saved / base * 100 if base else float("nan")
        print(f"{name} turns off {saved / 1e9:.3f} G instructions of {NONE}'s {base / 1e9:.3f} G ({share:.2f}%), "
              f"{NONE} ranging {min(spread):.3f}-{max(spread):.3f} G")


if __name__ == "__main__":
    main()
