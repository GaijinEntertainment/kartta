#!/usr/bin/env -S python3 -I
"""Answer sizes on one tree at the server's defaults, with the watch off and 2 threads.

usage: harness audit sizes <binary> <tree> <script.json> [--save <dir>]
The script is a JSON list of [tool, arguments]. Prints per call its tool, elapsed seconds, isError, bytes and the
answer's first line cut to 160 characters, so a private tree's names stay out of whatever quotes the numbers; exit 1
when the index or any call failed. With --save, writes each answer whole to
<dir>/<n>-<tool>.txt, n counting the script's calls from 1; a private tree's answers stay local.
"""
import json
import os
import re
import sys
import time

import parity  # noqa: E402  (its Dialect: index_repo or index_root, and the root each call names, per server)
from mcpsession import placeholders


def main():
    args = sys.argv[1:]
    save = None
    if "--save" in args:
        at = args.index("--save")
        save = args[at + 1] if at + 1 < len(args) else None
        del args[at:at + 2]
        if save is None:
            sys.exit(__doc__)
        os.makedirs(save, exist_ok=True)
    if len(args) != 3 or "--help" in args:
        sys.exit(__doc__)
    binary, tree, script = args
    server = parity.Server([binary], parity.server_env(threads=2))
    started = time.monotonic()
    text, failed = parity.wait_built(server.call, *server.call("index_repo", {"root": tree}))
    head = text.splitlines()[0][:200] if text else ""
    print(f"{server.dialect.index_tool} {time.monotonic() - started:.1f}s err={failed} bytes={len(text.encode())} "
          f"{head}", flush=True)
    for line in text.splitlines()[1:]:
        print("  ", line[:150])
    if failed:
        server.close()
        sys.exit(1)

    failures = 0
    for number, (tool, arguments) in enumerate(placeholders(json.load(open(script))), 1):
        started = time.monotonic()
        text, failed = server.call(tool, arguments)
        elapsed = time.monotonic() - started
        failures += failed
        if save:
            with open(os.path.join(save, f"{number}-{tool}.txt"), "w", encoding="utf-8") as answer:
                answer.write(text)
        first = text.splitlines()[0][:160] if text else ""
        longest = max((len(line.encode()) for line in text.splitlines()), default=0)
        sigs = [len(found) for found in re.findall(r' sig="((?:[^"\\]|\\.)*)"', text)]
        at_paths = sum(len(found.encode()) + 1 for found in re.findall(r' at="([^":]+):\d+"', text))
        consumers = text.count(' role="consumer"') * len(' role="consumer"')
        print(f"{tool} {elapsed:.3f}s err={failed} "
              f"bytes={len(text.encode())} lines={text.count(chr(10)) + 1} longest_line={longest} "
              f"longest_sig={max(sigs, default=0)} at_path_bytes={at_paths} consumer_bytes={consumers}\n"
              f"   {first}", flush=True)
    server.close()
    if failures:
        sys.exit(1)


if __name__ == "__main__":
    main()
