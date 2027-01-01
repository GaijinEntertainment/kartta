#!/usr/bin/env -S python3 -I
"""Memory of a kartta-mcp server as it indexes one root after another, or several at once.

usage: harness time roots [--at-once] [--settle S] <kartta-mcp> <threads> <root>...

Starts the server with every KARTTA_ variable removed, the watch, the content cache and the grep
index off, and KARTTA_THREADS=<threads>. Indexes each root in turn (index_root, or index_repo on a server without
roots), waiting until index_stats shows it built; with --at-once it sends every index call before it waits for any.
After each root is ready it waits --settle seconds (default 2) and prints the server's resident set and, on macOS,
its physical footprint. At the end it prints the maximum resident set, the peak memory, the CPU seconds and, on macOS,
the instructions retired. Memory is in MB of 10^6 bytes.
"""

import argparse
import json
import os
import re
import subprocess
import sys
import tempfile
import time

from measure import Measured


class Server:
    def __init__(self, binary, threads):
        env = {name: value for name, value in os.environ.items() if not name.startswith("KARTTA_")}
        env.update({"KARTTA_TOOLS": "explicit", "KARTTA_WATCH": "off", "KARTTA_UPDATE_CHECK": "off",
                    "KARTTA_CACHE_DIR": "",
                    "KARTTA_GREP_INDEX": "", "KARTTA_THREADS": str(threads)})
        self.stderr = tempfile.TemporaryFile()
        self.proc = Measured([binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.stderr, env=env)
        self.next_id = 1
        self.pending = {}
        self.request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                    "clientInfo": {"name": "memroots", "version": "0"}})
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        tools = self.request("tools/list", {})["tools"]
        self.rooted = any(tool["name"] == "index_root" for tool in tools)

    def send(self, message):
        self.proc.stdin.write((json.dumps(message) + "\n").encode())
        self.proc.stdin.flush()

    def start(self, method, params):
        ident = self.next_id
        self.next_id += 1
        self.send({"jsonrpc": "2.0", "id": ident, "method": method, "params": params})
        return ident

    def wait(self, ident):
        while ident not in self.pending:
            line = self.proc.stdout.readline()
            if not line:
                self.stderr.seek(0)
                raise RuntimeError("the server closed stdout: " + self.stderr.read().decode()[-2000:])
            message = json.loads(line)
            if "id" in message:
                self.pending[message["id"]] = message
        message = self.pending.pop(ident)
        if "error" in message:
            raise RuntimeError(json.dumps(message["error"]))
        if message["result"].get("isError"):
            raise RuntimeError(self.text(message["result"])[:500])
        return message["result"]

    def request(self, method, params):
        return self.wait(self.start(method, params))

    def text(self, result):
        return "\n".join(part.get("text", "") for part in result.get("content", []))

    def index_call(self, root):
        tool = "index_root" if self.rooted else "index_repo"
        return self.start("tools/call", {"name": tool, "arguments": {"root": root}})

    def stats(self, root):
        arguments = {"root": root} if self.rooted else {}
        return self.text(self.request("tools/call", {"name": "index_stats", "arguments": arguments}))

    def close(self):
        self.proc.stdin.close()
        self.proc.wait(timeout=600)


def footprint_mb(pid):
    shown = subprocess.run(["footprint", "-p", str(pid)], capture_output=True, text=True).stdout
    match = re.search(r"phys_footprint:\s*([0-9.]+)\s*([KMG]B)", shown) or re.search(
        r"Footprint:\s*([0-9.]+)\s*([KMG]B)", shown)
    if not match:
        return float("nan")
    return float(match.group(1)) * {"KB": 2**10, "MB": 2**20, "GB": 2**30}[match.group(2)] / 1e6


def first_line(text):
    return text.split("\n", 1)[0][:160]


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--at-once", action="store_true")
    parser.add_argument("--settle", type=float, default=2.0)
    parser.add_argument("binary")
    parser.add_argument("threads", type=int)
    parser.add_argument("roots", nargs="+")
    args = parser.parse_args()
    roots = [os.path.abspath(root) for root in args.roots]
    server = Server(args.binary, args.threads)
    started = time.monotonic()
    batches = [roots] if args.at_once else [[root] for root in roots]
    for batch in batches:
        calls = [server.index_call(root) for root in batch]
        for call in calls:
            server.wait(call)
        for root in batch:
            while 'status="building"' in first_line(server.stats(root)):
                time.sleep(0.5)
            print(f"ready {time.monotonic() - started:7.1f}s {first_line(server.stats(root))}", flush=True)
        time.sleep(args.settle)
        footprint = f", footprint {footprint_mb(server.proc.program_pid()):.0f} MB" if sys.platform == "darwin" else ""
        print(f"after {len(batch)} more: rss {server.proc.rss_mb():.0f} MB{footprint}", flush=True)
    server.close()
    for field, value in {"maxrss_mb": server.proc.maxrss_mb(), **server.proc.cost()}.items():
        print(f"{field}: {round(value, 1)}")
    print(f"wall {time.monotonic() - started:.1f}s", flush=True)


if __name__ == "__main__":
    sys.exit(main())
