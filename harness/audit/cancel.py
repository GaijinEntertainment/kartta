#!/usr/bin/env python3
"""What a client cancel does to index_repo, and whether tools/list keeps its order across processes.

usage: harness audit cancel <binary> <tree>
Starts index_repo, cancels the request at once, then polls index_stats and prints what each poll answers.
"""
import hashlib
import json
import os
import subprocess
import sys
import time

import parity  # noqa: E402  (its Dialect: index_repo or index_root, and the root each call names, per server)


def server(binary, env):
    return subprocess.Popen([binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=env)


def send(proc, message):
    proc.stdin.write((json.dumps(message) + "\n").encode())
    proc.stdin.flush()


def wait(proc, ident):
    while True:
        message = json.loads(proc.stdout.readline())
        if message.get("id") == ident:
            return message


def hello(proc):
    send(proc, {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "audit", "version": "1"}}})
    wait(proc, 1)
    send(proc, {"jsonrpc": "2.0", "method": "notifications/initialized"})


def main():
    binary, tree = sys.argv[1:3]
    env = {name: value for name, value in os.environ.items() if not name.startswith("KARTTA_")}
    env["KARTTA_TOOLS"] = "explicit"
    env["KARTTA_CACHE_DIR"] = ""
    env["KARTTA_GREP_INDEX"] = ""
    env["KARTTA_THREADS"] = "2"
    env["KARTTA_WATCH"] = "off"
    env["KARTTA_UPDATE_CHECK"] = "off"

    for run in range(3):
        proc = server(binary, env)
        hello(proc)
        send(proc, {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}})
        tools = wait(proc, 2)["result"]["tools"]
        names = [tool["name"] for tool in tools]
        digest = hashlib.sha256(json.dumps(tools).encode()).hexdigest()[:12]
        print(f"tools/list run {run}: sha {digest} first {names[:4]}")
        proc.stdin.close()
        proc.wait(timeout=10)

    # The same binary listed these tools above; its dialect names the index tool and the root of every poll.
    dialect = parity.Dialect.listed({"tools": tools})
    proc = server(binary, env)
    hello(proc)
    started = time.monotonic()
    send(proc, {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": dialect.params("index_repo", {"root": tree})})
    time.sleep(0.5)
    send(proc, {"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 2, "reason": "timeout"}})
    print(f"cancelled {dialect.index_tool} after 0.5 s")
    ident = 3
    while True:
        time.sleep(3)
        send(proc, {"jsonrpc": "2.0", "id": ident, "method": "tools/call",
                    "params": dialect.params("index_stats", {})})
        reply = None
        while reply is None:
            message = json.loads(proc.stdout.readline())
            if message.get("id") == 2:
                print(f"{time.monotonic() - started:.1f}s reply to the cancelled request: {json.dumps(message)[:200]}")
            elif message.get("id") == ident:
                reply = message
        result = reply.get("result", {})
        text = "\n".join(part.get("text", "") for part in result.get("content", []))
        print(f"{time.monotonic() - started:.1f}s isError={result.get('isError', False)} {text[:170]}")
        ident += 1
        if 'status="building"' not in text or time.monotonic() - started > 60:
            break
    proc.stdin.close()
    proc.wait(timeout=30)


if __name__ == "__main__":
    main()
