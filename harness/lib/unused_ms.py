#!/usr/bin/env -S python3 -I
"""find_unused's wall time on two binaries, alternating.

usage: harness unused ms <bin-a> <bin-b> <tree> <rounds> <repeats> <threads> [<json-args>]

Each round starts each server, indexes the tree and asks the call <repeats> times. Prints every call's ms, then per
side the median and range of the first calls and of the later ones. The default call is the unscoped, unfiltered
find_unused at its default limit.
"""
import sys

if "--help" in sys.argv[1:] or "-h" in sys.argv[1:]:
    print(__doc__ or "see the README")
    sys.exit(0)

import json
import statistics
import time

import parity


def run(binary, tree, repeats, threads, arguments):
    server = parity.Server([binary], parity.server_env(threads=threads))
    parity.check_calls([server.dialect.adapt("find_unused", arguments)], parity.tool_schemas(server))
    text, failed = parity.wait_built(server.call, *server.call("index_repo", {"root": tree}))
    if failed:
        sys.exit(f"{binary}: index_repo failed: {text.splitlines()[0][:300]}")
    times = []
    for _ in range(repeats):
        started = time.monotonic()
        text, failed = server.call("find_unused", arguments)
        times.append((time.monotonic() - started) * 1000)
        if failed:
            sys.exit(f"{binary}: find_unused failed: {text.splitlines()[0][:300]}")
    server.close()
    return times


def main():
    first, second, tree, rounds, repeats, threads = sys.argv[1:7]
    arguments = json.loads(sys.argv[7]) if len(sys.argv) > 7 else {}
    firsts = {first: [], second: []}
    later = {first: [], second: []}
    for round_number in range(int(rounds)):
        order = (first, second) if round_number % 2 == 0 else (second, first)
        for binary in order:
            times = run(binary, tree, int(repeats), threads, arguments)
            print(("a" if binary == first else "b"), " ".join(f"{value:.1f}" for value in times), flush=True)
            firsts[binary].append(times[0])
            later[binary].extend(times[1:])
    for side, binary in (("a", first), ("b", second)):
        print(f"{side} first median {statistics.median(firsts[binary]):.1f} "
              f"[{min(firsts[binary]):.1f}, {max(firsts[binary]):.1f}]")
        if later[binary]:
            print(f"{side} later median {statistics.median(later[binary]):.1f} "
                  f"[{min(later[binary]):.1f}, {max(later[binary]):.1f}]")


main()
