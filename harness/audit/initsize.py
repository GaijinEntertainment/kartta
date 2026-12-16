#!/usr/bin/env -S python3 -I
"""The bytes of a kartta-mcp binary's initialize answer: the raw JSON-RPC line and its instructions.

usage: harness audit initsize <binary>...
"""
import json
import subprocess
import sys

for binary in sys.argv[1:]:
    proc = subprocess.Popen([binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                            env={"KARTTA_TOOLS": "explicit", "KARTTA_WATCH": "off", "KARTTA_UPDATE_CHECK": "off",
                                 "KARTTA_CACHE_DIR": "",
                                 "KARTTA_GREP_INDEX": ""})
    message = {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "audit", "version": "1"}}}
    proc.stdin.write((json.dumps(message) + "\n").encode())
    proc.stdin.flush()
    line = proc.stdout.readline()
    instructions = json.loads(line)["result"].get("instructions", "")
    print(f"initialize_line_bytes={len(line)} instructions_bytes={len(instructions.encode())} {binary}")
    proc.stdin.close()
    proc.wait(timeout=10)
