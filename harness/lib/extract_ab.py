#!/usr/bin/env -S python3 -I
"""Time extraction alone on two `extract-time` bins, alternating one round of each, and print each side's rounds.

usage: harness time extract <bin-a> <bin-b> <root> [--rounds N] [--language L[,L...]] [--threads N]

Build each side's bin with `dumpcache.py <rev|checkout> --bin extract-time --print-bin`. Each round runs one side, then
the other, the two taking turns going first, with RAYON_NUM_THREADS set to --threads, so neither a warmer cache nor a
load that drifts during the run favours one side. Use an even --rounds.
Prints, per language, both sides' seconds per round, their medians in seconds and the head's change; each side's
median instructions retired per run, on macOS, which alone gives them: they count the whole process, the walk and the
reads before the round included, and hold steadier than seconds under load; and the load averages before the first round
and after the last, or `none` where the system gives none.
"""

import argparse
import os
import statistics
import sys
from collections import defaultdict

from measure import load_averages, run


def one_round(binary, root, language, threads):
    command = [binary, root, "1"] + ([language] if language else [])
    env = dict(os.environ, RAYON_NUM_THREADS=str(threads))
    code, out, err, cost = run(command, env=env)
    if code != 0:
        sys.exit(f"{binary} exited {code}:\n{err[-2000:]}")
    seconds = {}
    for line in out.splitlines():
        parts = line.split()
        if parts[:1] == ["round"] and "secs" in parts:
            seconds[parts[2]] = float(parts[parts.index("secs") + 1])
    return seconds, cost.get("instructions")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("base")
    parser.add_argument("head")
    parser.add_argument("root")
    parser.add_argument("--rounds", type=int, default=8)
    parser.add_argument("--language", default="", help="languages, comma-separated (default every language)")
    parser.add_argument("--threads", type=int, default=2)
    args = parser.parse_args()

    print(f"load before: {load_averages()}")
    sides = {"base": defaultdict(list), "head": defaultdict(list)}
    instructions = {"base": [], "head": []}
    order = (("base", args.base), ("head", args.head))
    for round_number in range(args.rounds):
        # the side that runs second finds a warmer cache, so the sides take turns going first
        for side, binary in order if round_number % 2 == 0 else order[::-1]:
            seconds, retired = one_round(binary, args.root, args.language, args.threads)
            instructions[side].append(retired)
            for language, secs in seconds.items():
                sides[side][language].append(secs)
    print(f"load after: {load_averages()}")
    if sys.platform == "darwin":
        ib, ih = statistics.median(instructions["base"]), statistics.median(instructions["head"])
        print(f"instructions per run median base {ib / 1e9:.3f} G head {ih / 1e9:.3f} G "
              f"({(ih - ib) / ib * 100:+.2f}%), "
              f"ranges base {min(instructions['base']) / 1e9:.3f}-{max(instructions['base']) / 1e9:.3f} G "
              f"head {min(instructions['head']) / 1e9:.3f}-{max(instructions['head']) / 1e9:.3f} G")
    for language in sorted(sides["base"]):
        base, head = sides["base"][language], sides["head"].get(language, [])
        if not head:
            continue
        mb, mh = statistics.median(base), statistics.median(head)
        print(f"{language} base {' '.join(f'{s:.3f}' for s in base)}")
        print(f"{language} head {' '.join(f'{s:.3f}' for s in head)}")
        change = f"{(mh - mb) / mb * 100:+.1f}%" if mb else "no time on the base"
        print(f"{language} median base {mb:.3f} s head {mh:.3f} s ({change}), N={args.threads}")


if __name__ == "__main__":
    main()
