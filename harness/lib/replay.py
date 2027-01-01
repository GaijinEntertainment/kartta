#!/usr/bin/env -S python3 -I
"""usage: harness parity replay <kartta-mcp> <tree> <answers.jsonl> <tool> <threads> <passes> [language,...]
           [--match REGEX] [--stride K] [--bound MS] [--each] [--sample S] [--other <kartta-mcp>]

Indexes <tree> on a fresh server (watch off, no content cache) of the tool set the answers file records, with
index_repo's `languages` set when given, which the compact set ignores: it indexes every language. Then asks
every <tool> call the answers file holds, in its order, <passes> times. `--match REGEX` keeps the calls whose arguments,
as JSON the way `--each` prints them, or whose recorded answer text it finds a match in; `--stride K` then asks every
Kth of them, the first included. Prints per pass the call count, the calls that failed, and over the rest the summed
seconds, the nearest-rank p50 and p90, the max ms and the count of calls past `--bound` ms (1000 by default), timed
client-side as the answers plan times them. `--each` also prints each call's ms and arguments as the call lands. The
server's PID goes to stderr as it starts, and its stderr follows once it closes. `--sample S` runs macOS's `sample` on
that server for S seconds from the first pass on, and names the file it wrote; a sample that outlives the passes waits
for its end. `--other` starts a server of a second binary on the same tree beside the first, with both indexes held at
once, and asks each call of both, the one asked first alternating from call to call and from pass to pass; each line
then names its server, a or b. An index that fails stops it before the first pass. The same calls timed on an index
of some languages and on one of all of them tell a latency gap the other languages bring from one in the engine. A call
replays with the arguments the file records, which leave out the two the plan sends unrecorded: the family listing's
glob_files `max_results` and the sampled file_outline's `limit` run at their defaults."""
import argparse
import json
import math
import re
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


def calls_of(answers, tool, match):
    with open(answers) as handle:
        records = (record for record in map(json.loads, handle) if record.get("tool") == tool)
        return [record["args"] for record in records
                if not match or match.search(json.dumps(record["args"])) or match.search(record.get("text", ""))]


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


def close(server, side):
    stderr = server.close()
    parity.log(f"{side}server stderr:\n{stderr.rstrip()}" if stderr.strip() else f"{side}server stderr: none")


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
    parser.add_argument("--match", type=re.compile, metavar="REGEX",
                        help="keep the calls whose arguments as JSON or whose recorded answer text it matches")
    parser.add_argument("--stride", type=positive, default=1, help="ask every Kth call, the first included")
    parser.add_argument("--bound", type=float, default=parity.SLOW_MS,
                        help=f"count the calls past this many ms (default {parity.SLOW_MS})")
    parser.add_argument("--each", action="store_true", help="print each call's ms and arguments as it lands")
    parser.add_argument("--sample", type=positive, metavar="S",
                        help="profile the server with macOS's sample for S seconds from the first pass on")
    parser.add_argument("--other", metavar="KARTTA_MCP", help="a second binary, asked each call in turn with the first")
    args = parser.parse_args(argv)
    if args.sample and not Path(SAMPLE[0]).is_file():
        return f"harness parity replay: --sample needs {SAMPLE[0]}, which macOS ships"
    calls = calls_of(args.answers, args.tool, args.match)[::args.stride]
    if not calls:
        matching = f" matching {args.match.pattern}" if args.match else ""
        return f"harness parity replay: {args.answers} holds no {args.tool} call{matching}"
    binaries = {"a ": args.binary, "b ": args.other} if args.other else {"": args.binary}
    env = parity.server_env(threads=args.threads, tools=parity.tool_set(args.answers))
    servers, samplers = {}, []
    index = {"root": str(Path(args.tree).resolve())}
    if args.languages:
        index["languages"] = args.languages
    try:
        for side, binary in binaries.items():
            server = servers[side] = parity.Server([binary], env)
            parity.log(f"{side}server pid {server.proc.pid}")
            text, failed = parity.wait_built(server.call, *server.call("index_repo", index))
            if failed:
                return f"harness parity replay: the {side}index failed: {text}"
            print(f"{side}indexed: {text.splitlines()[0][:300]}", flush=True)
        if args.sample:
            samplers = [start_sample(server.proc.pid, args.sample) for server in servers.values()]
        for number in range(1, args.passes + 1):
            spent, failures = {side: [] for side in servers}, dict.fromkeys(servers, 0)
            for at, arguments in enumerate(calls, 1):
                took = {}
                for side in list(servers)[::-1 if (at + number) % 2 else 1]:
                    started = time.monotonic()
                    _, failed = servers[side].call(args.tool, arguments)
                    ms = (time.monotonic() - started) * 1000
                    if failed:
                        failures[side] += 1
                    else:
                        spent[side].append(ms)
                    took[side] = side + ("failed " if failed else "") + f"{ms:.1f} ms"
                if args.each:
                    each = ", ".join(took[side] for side in servers)
                    print(f"pass {number} call {at}/{len(calls)}: {each} {json.dumps(arguments)}", flush=True)
            for side in servers:
                tally = summary(spent[side], failures[side], len(calls), args.bound)
                print(f"pass {number}{' ' + side.strip() if side else ''}: {tally}", flush=True)
    finally:
        for sampler in samplers:
            finish_sample(*sampler)
        for side, server in servers.items():
            close(server, side)


if __name__ == "__main__":
    sys.exit(main())
