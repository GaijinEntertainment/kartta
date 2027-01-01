#!/usr/bin/env -S python3 -I
"""Answer bytes and time of a tree's planned grep calls at several context_lines, on one server.

usage: harness audit ctxsizes <binary> <tree> <answers.jsonl> <contexts,comma,separated> [--env K=V ...] [--threads N]
       [--every K] [--dump out.jsonl]

Takes every grep call of a parity answers file (every Kth with --every), replaces its context_lines, or the compact
set's context, by each value in turn, and asks it of one server of the file's tool set, built once on the tree. Prints,
per context value: calls, bytes max / p50 / p90, calls past 50,000 characters, ms total / p50 / max, and the calls whose
answer carries context_shown. Names nothing from the tree. An index or a grep call that fails stops it.
--dump writes one line per call (context, args, bytes, ms, the attribute line) for a later diff.
"""
import argparse
import json
import sys
import time

import parity  # noqa: E402  (its Dialect: index_repo or index_root, and the root each call names, per server)


def percentile(values, share):
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, int(len(ordered) * share))] if ordered else 0


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("tree")
    parser.add_argument("answers")
    parser.add_argument("contexts")
    parser.add_argument("--env", action="append", default=[])
    parser.add_argument("--threads", default="2")
    parser.add_argument("--every", type=int, default=1)
    parser.add_argument("--dump")
    args = parser.parse_args()

    calls = []
    with open(args.answers) as answers:
        for line in answers:
            record = json.loads(line)
            if record.get("tool") == "grep" and not record.get("error"):
                calls.append(record["args"])
    calls = calls[:: args.every]

    tools = parity.tool_set(args.answers)
    parameter = "context" if tools == "compact" else "context_lines"
    env = parity.server_env(threads=args.threads, tools=tools)
    for pair in args.env:
        name, value = pair.split("=", 1)
        env[name] = value
    server = parity.Server([args.binary], env)
    started = time.monotonic()
    text, failed = parity.wait_built(server.call, *server.call("index_repo", {"root": args.tree}))
    print(f"{server.dialect.index_tool} {time.monotonic() - started:.1f}s err={failed}, {len(calls)} grep calls, "
          f"env {args.env}", flush=True)
    if failed:
        server.close()
        sys.exit(f"the index failed: {text.splitlines()[0][:200] if text else ''}")

    dump = open(args.dump, "w") if args.dump else None
    print("context  calls  bytes_max  bytes_p50  bytes_p90  over_50k  chars_max  ms_total  ms_p50  ms_max  shown",
          flush=True)
    for context in [int(value) for value in args.contexts.split(",")]:
        sizes, chars, times, shown = [], [], [], 0
        for call in calls:
            asked = dict(call)
            if context:
                asked[parameter] = context
            else:
                asked.pop(parameter, None)
            begun = time.monotonic()
            text, failed = server.call("grep", asked)
            elapsed = (time.monotonic() - begun) * 1000
            if failed:
                server.close()
                sys.exit(f"grep failed at context {context}: {text.splitlines()[0][:200] if text else ''}")
            sizes.append(len(text.encode()))
            chars.append(len(text))
            times.append(elapsed)
            head = text.split("\n", 1)[0]
            shown += "context_shown=" in head
            if dump:
                dump.write(json.dumps({"context": context, "args": asked, "bytes": sizes[-1], "ms": round(elapsed, 1),
                                       "head": head}) + "\n")
        print(f"{context:>7}  {len(calls):>5}  {max(sizes):>9}  {percentile(sizes, .5):>9}  "
              f"{percentile(sizes, .9):>9}  {sum(size > 50000 for size in chars):>8}  {max(chars):>9}  "
              f"{sum(times):>8.0f}  {percentile(times, .5):>6.1f}  {max(times):>6.0f}  {shown:>5}", flush=True)
    server.close()


if __name__ == "__main__":
    main()
