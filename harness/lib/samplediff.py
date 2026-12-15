#!/usr/bin/env -S python3 -I
"""Sample two `extract-time` bins with macOS `sample` on the same extraction and print the frames whose share of the
busy samples moved most, to find what an instruction gap that `harness time extract` shows spends.

usage: harness time samplediff <bin-a> <bin-b> <root> [--language L[,L...]] [--threads N] [--delay S] [--seconds S] [--top K]
                     [--keep DIR]

Build each side's bin with `harness dump one <rev|checkout> --bin extract-time --print-bin`. Each side runs one round of
`<bin> <root> 1 [L]` with RAYON_NUM_THREADS set to --threads, one after the other, and `sample` attaches after --delay
seconds (default 5, past the walk) for --seconds (default 40, keep it under the extraction's length). The frames are the
"Sort by top of stack" lines, demangled with `rustfilt` and with the bin's own name dropped, so both sides' frames
match, less the idle waits (`__psynch_cvwait`, `__workq_kernreturn`); a frame's share counts against the side's busy
samples. Prints each side's busy samples, then the --top frames (default 25) by the change in share, with
both sides' counts. --keep writes both `sample` reports to DIR; otherwise they go to a temporary directory.
"""

import argparse
import os
import re
import subprocess
import tempfile
import time
from pathlib import Path

IDLE = {"__psynch_cvwait", "__workq_kernreturn"}
FRAME = re.compile(r"^\s+(\S.*?)\s+\(in (\S+)\)\s+(\d+)\s*$")


def sampled(binary, root, language, threads, delay, seconds, out):
    env = dict(os.environ, RAYON_NUM_THREADS=str(threads))
    command = [binary, root, "1"] + ([language] if language else [])
    run = subprocess.Popen(command, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env)
    try:
        time.sleep(delay)
        if run.poll() is not None:
            raise SystemExit(f"{binary} ended within --delay {delay} s; lower it")
        sampling = subprocess.run(["sample", str(run.pid), str(seconds), "-mayDie", "-file", str(out)],
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        if sampling.returncode:
            raise SystemExit(f"sample exited {sampling.returncode}")
        if run.wait() != 0:
            raise SystemExit(f"{binary} exited {run.returncode}")
    except BaseException:
        run.kill()
        run.wait()
        raise
    return frames(out, Path(binary).name)


def frames(report, binary_name):
    counts, inside = {}, False
    for line in report.read_text(errors="replace").splitlines():
        if line.startswith("Sort by top of stack"):
            inside = True
            continue
        if not inside:
            continue
        match = FRAME.match(line)
        if not match:
            if counts:
                break
            continue
        name, image, count = match.groups()
        if name in IDLE:
            continue
        image = "" if image == binary_name else f" ({image})"
        counts[name + image] = counts.get(name + image, 0) + int(count)
    names = list(counts)
    demangled = subprocess.run(["rustfilt"], input="\n".join(names), check=True, capture_output=True,
                               text=True).stdout.splitlines()
    merged = {}
    for name, readable in zip(names, demangled):
        merged[readable] = merged.get(readable, 0) + counts[name]
    return merged


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("base")
    parser.add_argument("head")
    parser.add_argument("root")
    parser.add_argument("--language", default="", help="languages, comma-separated (default every language)")
    parser.add_argument("--threads", type=int, default=2)
    parser.add_argument("--delay", type=float, default=5)
    parser.add_argument("--seconds", type=int, default=40)
    parser.add_argument("--top", type=int, default=25)
    parser.add_argument("--keep", type=Path)
    args = parser.parse_args()

    with tempfile.TemporaryDirectory() as scratch:
        directory = args.keep or Path(scratch)
        directory.mkdir(parents=True, exist_ok=True)
        sides = {
            side: sampled(binary, args.root, args.language, args.threads, args.delay, args.seconds,
                          directory / f"{side}.sample.txt")
            for side, binary in (("base", args.base), ("head", args.head))
        }
    busy = {side: sum(counts.values()) for side, counts in sides.items()}
    print(f"busy samples base={busy['base']} head={busy['head']}")
    names = set(sides["base"]) | set(sides["head"])

    def share(side, name):
        return sides[side].get(name, 0) / busy[side] * 100 if busy[side] else 0.0

    moved = sorted(names, key=lambda name: abs(share("head", name) - share("base", name)), reverse=True)
    for name in moved[:args.top]:
        base, head = share("base", name), share("head", name)
        print(f"{head - base:+6.2f}%  base {sides['base'].get(name, 0):>7} {base:5.2f}%  "
              f"head {sides['head'].get(name, 0):>7} {head:5.2f}%  {name}")


if __name__ == "__main__":
    main()
