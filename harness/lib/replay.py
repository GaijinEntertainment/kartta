#!/usr/bin/env -S python3 -I
"""usage: harness parity replay <kartta-mcp> <tree> <answers.jsonl> <tool> <threads> <passes> [language,...]

Indexes <tree> on a fresh server (watch off, no content cache), with index_repo's `languages` set when given, then asks
every <tool> call the answers file holds, in its order, <passes> times. Prints per pass the call count, the calls that
failed, and over the rest the summed seconds, the nearest-rank p50 and p90 and the max ms, timed client-side as the
answers plan times them. An index that fails stops it before the first pass. The same calls timed on an index of some
languages and on one of all of them tell a latency gap the other languages bring from one in the engine. A call replays
with the arguments the file records, which leave out the two the plan sends unrecorded: the family listing's glob_files
`max_results` and the sampled file_outline's `limit` run at their defaults."""
import json
import math
import sys
import time
from pathlib import Path

import parity

binary, tree, answers, tool, threads, passes = sys.argv[1:7]
languages = sys.argv[7].split(",") if len(sys.argv) > 7 else None
calls = []
with open(answers) as handle:
    for line in handle:
        record = json.loads(line)
        if record.get("tool") == tool:
            calls.append(record["args"])
if not calls:
    sys.exit(f"harness parity replay: {answers} holds no {tool} call")
server = parity.Server([binary], parity.server_env(threads=int(threads)))
index = {"root": str(Path(tree).resolve())}
if languages:
    index["languages"] = languages
text, failed = server.call("index_repo", index)
text, failed = parity.wait_built(server.call, text, failed)
if failed:
    server.close()
    sys.exit(f"harness parity replay: the index failed: {text}")
print(f"indexed: {text.splitlines()[0][:300]}", flush=True)
for number in range(int(passes)):
    spent, failures = [], 0
    for args in calls:
        started = time.monotonic()
        _, failed = server.call(tool, args)
        if failed:
            failures += 1
        else:
            spent.append((time.monotonic() - started) * 1000)
    spent.sort()
    ranked = [spent[math.ceil(len(spent) * share) - 1] for share in (0.5, 0.9)] if spent else []
    timed = (f" sum_s={sum(spent) / 1000:.2f} p50={ranked[0]:.1f} p90={ranked[1]:.1f}"
             f" max={spent[-1]:.1f}") if spent else ""
    print(f"pass {number + 1}: calls={len(calls)} failed={failures}{timed}", flush=True)
server.close()
