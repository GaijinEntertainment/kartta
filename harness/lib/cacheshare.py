#!/usr/bin/env -S python3 -I
"""N engine processes at once over one content cache directory: each one's time and what the cache did for it.

usage: harness time cacheshare <wirecall> <cache-dir> <root>... [--processes N] [--threads T] [--build JSON]
                               [--merger K]

<wirecall> is `wirecall` in the release directory `harness probe build wireprobe` prints, or `probes/wireprobe/at.sh`
prints for another checkout.
The command starts N processes together (default one per root given, the roots taken in turn when N is larger), each
`/usr/bin/time -l <wirecall> <root> <build> stats {}`: one build through the C ABI wire with --build's parameters
(default none), `content_cache` set to <cache-dir> and `threads` to T (default 2) unless --build names it, then one
`stats` call. --merger K leaves the merge to process K alone: process K builds with `content_cache_skip_merge` false
and every other process with it true. `refresh revisions` tags revisions in one clone; a process builds a revision
from a clone of its own checked out at one tag, as that action's usage shows.
Prints the cache directory's packs (`*.pack` directly in it, the ones the cache opens), their bytes and every file's
bytes before the batch; per process its root, the entries and the `content_cache` counts its `stats` answer holds, its
wall seconds, instructions retired and peak footprint; the batch's wall time, from the first start to the last end; the
directory again after the batch; the counts added up over the processes that answered them, with how many did; and
`uptime` before and after the batch. A process that fails or answers no `content_cache` prints the end of its output,
and the command exits 1 after the batch.
"""

import argparse
import json
import re
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

FIELDS = {
    "secs": re.compile(r"^\s*([\d.]+) real", re.M),
    "instructions": re.compile(r"^\s*(\d+)\s+instructions retired", re.M),
    "footprint_mb": re.compile(r"^\s*(\d+)\s+peak memory footprint", re.M),
}


def survey(directory):
    """The packs directly in `directory` and their bytes, and the files at any depth under it and their bytes."""
    directory, packs, pack_bytes, files, file_bytes = Path(directory), 0, 0, 0, 0
    for path in directory.rglob("*"):
        if path.is_file():
            size = path.stat().st_size
            files, file_bytes = files + 1, file_bytes + size
            if path.suffix == ".pack" and path.parent == directory:
                packs, pack_bytes = packs + 1, pack_bytes + size
    return packs, pack_bytes, files, file_bytes


def uptime():
    return subprocess.run(["uptime"], capture_output=True, text=True).stdout.strip()


def launch(command):
    """Run one process: its exit code, stdout and stderr."""
    done = subprocess.run(command, capture_output=True, text=True)
    return done.returncode, done.stdout, done.stderr


def timed(command):
    started = time.monotonic()
    code, out, err = launch(command)
    return started, time.monotonic(), code, out, err


def stats_of(stdout):
    """The `ok` object of the `stats` answer on stdout's last line, or an empty one."""
    lines = stdout.strip().splitlines()
    try:
        answer = json.loads(lines[-1]) if lines else {}
    except json.JSONDecodeError:
        return {}
    ok = answer.get("ok") if isinstance(answer, dict) else None
    return ok if isinstance(ok, dict) else {}


def figures(stderr):
    found = {}
    for field, pattern in FIELDS.items():
        match = pattern.search(stderr)
        found[field] = float(match.group(1)) if match else float("nan")
    found["footprint_mb"] /= 1e6
    return found


def show(label, directory):
    packs, pack_bytes, files, file_bytes = survey(directory)
    print(f"cache {label}: {packs} packs, {pack_bytes} bytes; {files} files, {file_bytes} bytes")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("wirecall")
    parser.add_argument("cache_dir", metavar="cache-dir")
    parser.add_argument("roots", nargs="+", metavar="root")
    parser.add_argument("--processes", type=int)
    parser.add_argument("--threads", type=int, default=2)
    parser.add_argument("--build", default="{}", metavar="JSON")
    parser.add_argument("--merger", type=int, metavar="K")
    args = parser.parse_args()
    processes = len(args.roots) if args.processes is None else args.processes
    if processes < 1:
        parser.error("--processes takes 1 or more")
    if args.merger is not None and not 1 <= args.merger <= processes:
        parser.error(f"--merger takes a process number from 1 to {processes}")
    try:
        build = json.loads(args.build)
    except json.JSONDecodeError as error:
        parser.error(f"--build is no JSON object: {error}")
    if not isinstance(build, dict):
        parser.error("--build is no JSON object")
    cache = Path(args.cache_dir).resolve()
    cache.mkdir(parents=True, exist_ok=True)
    build = {"threads": args.threads, **build, "content_cache": str(cache)}
    roots = [str(Path(args.roots[at % len(args.roots)]).resolve()) for at in range(processes)]
    builds = [build if args.merger is None else dict(build, content_cache_skip_merge=number != args.merger)
              for number in range(1, processes + 1)]
    commands = [["/usr/bin/time", "-l", args.wirecall, root, json.dumps(one), "stats", "{}"]
                for root, one in zip(roots, builds)]

    print(f"uptime before: {uptime()}")
    show("before", cache)
    with ThreadPoolExecutor(max_workers=processes) as pool:
        results = list(pool.map(timed, commands))
    after = uptime()
    failed, totals = 0, {}
    for number, (root, (started, ended, code, out, err)) in enumerate(zip(roots, results), 1):
        found, stats = figures(err), stats_of(out)
        counts = stats.get("content_cache")
        print(f"process {number} root={root} entries={stats.get('entries', '?')} secs={found['secs']:.2f} "
              f"instructions={found['instructions'] / 1e9:.3f}G "
              f"footprint={found['footprint_mb']:.0f}MB exit={code}")
        if code != 0 or counts is None:
            failed += 1
            print(f"  FAILED: {'exit ' + str(code) if code else 'no content_cache in its stats answer'}; "
                  f"its output ends:\n{(out + err)[-2000:]}")
            continue
        print("  content_cache " + " ".join(f"{key}={value}" for key, value in counts.items()))
        for key, value in counts.items():
            totals[key] = totals.get(key, 0) + value
    first, last = min(result[0] for result in results), max(result[1] for result in results)
    print(f"batch: {processes} processes at once, {last - first:.2f} s wall")
    print(f"uptime after: {after}")
    show("after", cache)
    print(f"content_cache total over {processes - failed} of {processes} processes "
          + " ".join(f"{key}={value}" for key, value in totals.items()))
    if failed:
        sys.exit(f"{failed} of {processes} processes failed")


if __name__ == "__main__":
    main()
