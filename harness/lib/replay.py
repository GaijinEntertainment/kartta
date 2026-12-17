#!/usr/bin/env -S python3 -I
"""usage: harness parity replay <kartta-mcp> <tree> <answers.jsonl> <tool> <threads> <passes> [language,...]
           [--stride K] [--bound MS] [--each] [--sample S]

Indexes <tree> on a fresh server (watch off, no content cache), with index_repo's `languages` set when given, then asks
every <tool> call the answers file holds, in its order, <passes> times; `--stride K` asks every Kth of them, the first
included. Prints per pass the call count, the calls that failed, and over the rest the summed seconds, the
nearest-rank p50 and p90, the max ms and the count of calls past `--bound` ms (500 by default), timed client-side as
the answers plan times them. `--each` also prints each call's ms and arguments as the call lands. The server's PID goes
to stderr as it starts, and its stderr follows once it closes. `--sample S` runs macOS's `sample` on that server for
S seconds from the first pass on, and names the file it wrote; a sample that outlives the passes waits for its end. An
index that fails stops it before the first pass. The same calls timed on an index of some languages and on one of all
of them tell a latency gap the other languages bring from one in the engine. A call replays with the arguments the file
records, which leave out the two the plan sends unrecorded: the family listing's glob_files `max_results` and the
sampled file_outline's `limit` run at their defaults."""
import argparse
import json
import math
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import parity

SAMPLE = ["/usr/bin/sample"]


def positive(text):
    value = int(text)
    if value < 1:
        raise argparse.ArgumentTypeError(f"{text} is not 1 or more")
    return value


def calls_of(answers, tool):
    with open(answers) as handle:
        return [record["args"] for record in map(json.loads, handle) if record.get("tool") == tool]


def summary(spent, failures, total, bound):
    spent.sort()
    if not spent:
        return f"calls={total} failed={failures}"
    p50, p90 = (spent[math.ceil(len(spent) * share) - 1] for share in (0.5, 0.9))
    over = sum(ms > bound for ms in spent)
    return (f"calls={total} failed={failures} sum_s={sum(spent) / 1000:.2f} p50={p50:.1f} p90={p90:.1f}"
            f" max={spent[-1]:.1f} over_{bound:g}ms={over}")


def start_sample(pid, seconds):
    path = Path(tempfile.gettempdir()) / f"replay-{pid}.sample.txt"
    parity.log(f"sampling server pid {pid} for {seconds} s into {path}")
    command = [*SAMPLE, str(pid), str(seconds), "-file", str(path)]
    return path, subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)


def finish_sample(path, process):
    if process.poll() is None:
        parity.log("the passes ended before the sample did: the rest of it samples an idle server")
    output = process.communicate()[0].decode(errors="replace").strip()
    parity.log(f"sample failed (exit {process.returncode}): {output}" if process.returncode else f"sample: {path}")


def close(server):
    stderr = server.close()
    parity.log(f"server stderr:\n{stderr.rstrip()}" if stderr.strip() else "server stderr: none")


def main(argv=None):
    parser = argparse.ArgumentParser(prog="harness parity replay", description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("binary")
    parser.add_argument("tree")
    parser.add_argument("answers")
    parser.add_argument("tool")
    parser.add_argument("threads", type=int)
    parser.add_argument("passes", type=int)
    parser.add_argument("languages", nargs="?", type=lambda text: text.split(","))
    parser.add_argument("--stride", type=positive, default=1, help="ask every Kth call, the first included")
    parser.add_argument("--bound", type=float, default=500, help="count the calls past this many ms (default 500)")
    parser.add_argument("--each", action="store_true", help="print each call's ms and arguments as it lands")
    parser.add_argument("--sample", type=positive, metavar="S",
                        help="profile the server with macOS's sample for S seconds from the first pass on")
    args = parser.parse_args(argv)
    if args.sample and not Path(SAMPLE[0]).is_file():
        return f"harness parity replay: --sample needs {SAMPLE[0]}, which macOS ships"
    calls = calls_of(args.answers, args.tool)[::args.stride]
    if not calls:
        return f"harness parity replay: {args.answers} holds no {args.tool} call"
    server = parity.Server([args.binary], parity.server_env(threads=args.threads))
    parity.log(f"server pid {server.proc.pid}")
    sampler = None
    index = {"root": str(Path(args.tree).resolve())}
    if args.languages:
        index["languages"] = args.languages
    try:
        text, failed = parity.wait_built(server.call, *server.call("index_repo", index))
        if failed:
            return f"harness parity replay: the index failed: {text}"
        print(f"indexed: {text.splitlines()[0][:300]}", flush=True)
        if args.sample:
            sampler = start_sample(server.proc.pid, args.sample)
        for number in range(1, args.passes + 1):
            spent, failures = [], 0
            for at, arguments in enumerate(calls, 1):
                started = time.monotonic()
                _, failed = server.call(args.tool, arguments)
                ms = (time.monotonic() - started) * 1000
                if failed:
                    failures += 1
                else:
                    spent.append(ms)
                if args.each:
                    took = ("failed " if failed else "") + f"{ms:.1f} ms"
                    print(f"pass {number} call {at}/{len(calls)}: {took} {json.dumps(arguments)}", flush=True)
            print(f"pass {number}: {summary(spent, failures, len(calls), args.bound)}", flush=True)
    finally:
        if sampler:
            finish_sample(*sampler)
        close(server)


if __name__ == "__main__":
    sys.exit(main())
