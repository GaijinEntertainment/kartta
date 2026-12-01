#!/usr/bin/env -S python3 -I
"""Measure impact_of_edit candidates on one tree, holding every answer in memory.

usage: harness audit candidates <binary> <tree> <script.json> <candidate>...
A candidate is `label:VAR=V,VAR=V,limit=N`, each part optional (`base:` is the binary as built). VAR=V parts go into
the server's environment (never a KARTTA_ name, which the server reads for itself), limit=N is passed as the call's
`limit`. Per candidate it starts the server with the watch off and 2 threads, indexes the tree, waits out a building
index (index_stats until the index is held), asks each script call and prints one row of each call's characters, then
a summary: answers under 50,000 characters, the largest, and the totals of bytes, symbols listed, records listed in the
direct lists and files listed in the include lists. Paths stay out of what it prints, so a private tree's names never
leave this machine.
"""
import json
import sys

import parity  # noqa: E402  (its Dialect: index_repo or index_root, and the root each call names, per server)

BOUND = 50_000


def ask_all(binary, tree, calls, env_extra, limit):
    env = parity.server_env(threads=2)
    env.update(env_extra)
    server = parity.Server([binary], env)
    text, failed = parity.wait_built(server.call, *server.call("index_repo", {"root": tree}))
    if failed:
        server.close()
        sys.exit(f"the index failed: {text.splitlines()[0][:200] if text else ''}")
    texts = []
    for tool, arguments in calls:
        arguments = dict(arguments)
        if limit is not None:
            arguments["limit"] = limit
        text, failed = server.call(tool, arguments)
        if failed:
            server.close()
            sys.exit(f"{tool} failed: {text.splitlines()[0][:200] if text else ''}")
        texts.append(text)
    server.close()
    return texts


def measure(text):
    lines = text.splitlines()
    return {
        "chars": len(text),
        "bytes": len(text.encode()),
        "symbols": sum(line.startswith("<symbol ") for line in lines),
        "records": sum(line.startswith("<ref ") for line in lines),
        "files": sum(line.startswith("<file ") for line in lines),
    }


def main():
    args = sys.argv[1:]
    if len(args) < 4 or "--help" in args:
        sys.exit(__doc__)
    binary, tree, script, *candidates = args
    calls = json.load(open(script))
    for candidate in candidates:
        label, _, spec = candidate.partition(":")
        env_extra, limit = {}, None
        for part in filter(None, spec.split(",")):
            name, _, value = part.partition("=")
            if name == "limit":
                limit = int(value)
            elif name.startswith("KARTTA_"):
                sys.exit(f"{name}: the server reads KARTTA_ names itself")
            else:
                env_extra[name] = value
        rows = [measure(text) for text in ask_all(binary, tree, calls, env_extra, limit)]
        print(f"== {label}")
        print("chars  " + " ".join(str(row["chars"]) for row in rows))
        under = sum(row["chars"] < BOUND for row in rows)
        print(f"under {under}/{len(rows)} max_chars {max(row['chars'] for row in rows)} "
              f"bytes {sum(row['bytes'] for row in rows)} symbols {sum(row['symbols'] for row in rows)} "
              f"records {sum(row['records'] for row in rows)} files {sum(row['files'] for row in rows)}",
              flush=True)


if __name__ == "__main__":
    main()
