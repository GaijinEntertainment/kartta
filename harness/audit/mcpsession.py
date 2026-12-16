#!/usr/bin/env python3
"""A stdio MCP client for the audit: one server, the calls of a script, no index_repo unless the script asks.

usage: harness audit client <binary> <script.json> [--root ROOT] [--env K=V ...] [--cwd DIR] [--max-bytes N] [--as-written]

The script is a JSON list. Each item is one of:
  ["tool", "<name>", {arguments}]        call a tool, print isError, the byte size and the answer
  ["raw", "<method>", {params}]          send a JSON-RPC request and print the whole response
  ["sleep", seconds]                     wait
  ["write", "<path>", "<text>"]          write a file, to edit the indexed scratch tree between calls
  ["rm", "<path>"]                       remove a file
In every string of a script, `{fx}` stands for the `fx` fixture beside this client, `{kartta}` for the configured
kartta checkout and `{tree:<name>}` for the path of the configured tree of that name, so a session names no path of one
machine.
Each answer prints at most --max-bytes bytes, and says how many it cut. An index step whose answer says
status="building" (a build past the tool's 30 s wait) is followed by index_stats until the index is held, printed as
`--- step N waited <s>s for the build`, so the next step asks the built index.

A "tool" step goes through parity.py's Dialect, read from the server's own tools/list: on a server that lists
index_root, index_repo is sent as index_root and every other call that names no root gets the last indexed one (or the
launch --root); on one that lists index_repo, index_root is sent as index_repo and that root is dropped. Each step
prints the call as sent. --as-written sends every step as the script holds it, to audit what a server does with a call
in the other dialect; "raw" steps are always sent as written.
"""
import argparse
import atexit
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import harnesscfg
import parity  # noqa: E402  (its Dialect: index_repo or index_root, and the root each call names, per server)


FIXTURE = Path(__file__).resolve().parent / "fx"


def placeholders(value, fx=FIXTURE):
    if isinstance(value, list):
        return [placeholders(item, fx) for item in value]
    if isinstance(value, dict):
        return {key: placeholders(item, fx) for key, item in value.items()}
    if isinstance(value, str):
        value = value.replace("{fx}", str(fx))
        if "{kartta}" in value:
            value = value.replace("{kartta}", str(harnesscfg.kartta()))
        if "{tree:" in value:
            value = re.sub(r"\{tree:([^}]*)\}", lambda match: str(harnesscfg.tree(match[1])["path"]), value)
    return value


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("script")
    parser.add_argument("--root")
    parser.add_argument("--env", action="append", default=[])
    parser.add_argument("--cwd")
    parser.add_argument("--max-bytes", type=int, default=2500)
    parser.add_argument("--as-written", action="store_true", help="send each tool step without the Dialect")
    args = parser.parse_args()

    env = {name: value for name, value in os.environ.items() if not name.startswith("KARTTA_")}
    env["KARTTA_TOOLS"] = "explicit"
    env["KARTTA_CACHE_DIR"] = ""
    env["KARTTA_GREP_INDEX"] = ""
    env["KARTTA_THREADS"] = "2"
    env["KARTTA_UPDATE_CHECK"] = "off"
    for pair in args.env:
        key, value = pair.split("=", 1)
        env[key] = value

    command = [args.binary] + ([args.root] if args.root else [])
    stderr = tempfile.TemporaryFile()
    proc = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=stderr, env=env, cwd=args.cwd)
    next_id = [1]

    def send(message):
        proc.stdin.write((json.dumps(message) + "\n").encode())
        proc.stdin.flush()

    def request(method, params):
        ident = next_id[0]
        next_id[0] += 1
        send({"jsonrpc": "2.0", "id": ident, "method": method, "params": params})
        while True:
            line = proc.stdout.readline()
            if not line:
                raise RuntimeError("server closed stdout")
            message = json.loads(line)
            if message.get("id") == ident:
                return message

    def ask(tool, arguments):
        """One tools/call as the tool steps send it: its text and whether it is an error (parity.wait_built's ask)."""
        reply = request("tools/call", {"name": tool, "arguments": arguments} if args.as_written
                        else dialect.params(tool, arguments))
        result = reply.get("result") or {}
        return ("\n".join(part.get("text", "") for part in result.get("content", [])),
                "error" in reply or bool(result.get("isError")))

    init = request("initialize", {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "audit-mcp", "version": "1"},
    })
    send({"jsonrpc": "2.0", "method": "notifications/initialized"})
    print("=== initialize", json.dumps(init["result"].get("serverInfo")), init["result"].get("protocolVersion"),
          "capabilities:", json.dumps(init["result"].get("capabilities")))
    dialect = parity.Dialect.listed(request("tools/list", {}).get("result"))
    if args.root:
        dialect.root = os.path.abspath(os.path.join(args.cwd or os.getcwd(), args.root))
    print(f"=== dialect {dialect.index_tool}{' (as written)' if args.as_written else ''}")

    script = json.load(open(args.script))
    fx = FIXTURE
    if any(step[0] in ("write", "rm") for step in script):
        scratch = tempfile.mkdtemp(prefix="mcpsession-")
        atexit.register(shutil.rmtree, scratch, True)
        fx = Path(scratch) / "fx"
        shutil.copytree(FIXTURE, fx, symlinks=True)
    script = placeholders(script, fx)
    for number, step in enumerate(script, 1):
        verb = step[0]
        if verb == "sleep":
            time.sleep(step[1])
            continue
        if verb == "write":
            with open(step[1], "w") as handle:
                handle.write(step[2])
            print(f"--- step {number} wrote {step[1]}")
            continue
        if verb == "rm":
            os.remove(step[1])
            print(f"--- step {number} removed {step[1]}")
            continue
        if verb == "raw":
            started = time.monotonic()
            reply = request(step[1], step[2])
            print(f"--- step {number} raw {step[1]} {json.dumps(step[2])} ({time.monotonic() - started:.3f}s)")
            print(json.dumps(reply)[: args.max_bytes])
            continue
        started = time.monotonic()
        sent = {"name": step[1], "arguments": step[2]} if args.as_written else dialect.params(step[1], step[2])
        reply = request("tools/call", sent)
        elapsed = time.monotonic() - started
        print(f"--- step {number} {sent['name']} {json.dumps(sent['arguments'])} ({elapsed:.3f}s)")
        if "error" in reply:
            print("JSON-RPC ERROR:", json.dumps(reply["error"]))
            continue
        result = reply["result"]
        text = "\n".join(part.get("text", "") for part in result.get("content", []))
        extra = sorted(key for key in result if key not in ("content", "isError"))
        print(f"isError={result.get('isError', False)} bytes={len(text.encode())} extra={extra}")
        data = text.encode()
        print(data[: args.max_bytes].decode(errors="ignore"))
        if len(data) > args.max_bytes:
            print(f"[... client cut {len(data) - args.max_bytes} bytes]")
        if sent["name"] in ("index_repo", "index_root") and 'status="building"' in text.split("\n", 1)[0]:
            waited = time.monotonic()
            text, failed = parity.wait_built(ask, text, bool(result.get("isError")))
            print(f"--- step {number} waited {time.monotonic() - waited:.3f}s for the build: isError={failed} "
                  f"{text.splitlines()[0][: args.max_bytes] if text else ''}")

    proc.stdin.close()
    proc.wait(timeout=60)
    stderr.seek(0)
    text = stderr.read().decode(errors="replace")
    print("=== exit", proc.returncode, "stderr:", repr(text[-1500:]))


if __name__ == "__main__":
    sys.exit(main())
