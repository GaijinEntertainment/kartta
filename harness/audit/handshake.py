#!/usr/bin/env python3
"""What protocol version a kartta-mcp binary answers to each version a client asks for.

usage: harness audit handshake <binary>
"""
import json
import os
import subprocess
import sys

for version in ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25", "2026-07-28", "2099-01-01"]:
    proc = subprocess.Popen([sys.argv[1]], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                            env=dict(os.environ, KARTTA_UPDATE_CHECK="off"))
    message = {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": version, "capabilities": {"roots": {"listChanged": True}},
        "clientInfo": {"name": "audit", "version": "1"}}}
    proc.stdin.write((json.dumps(message) + "\n").encode())
    proc.stdin.flush()
    reply = json.loads(proc.stdout.readline())
    result = reply.get("result", {})
    print(version, "->", result.get("protocolVersion"), reply.get("error"))
    proc.stdin.write(b'{"jsonrpc":"2.0","method":"notifications/initialized"}\n')
    proc.stdin.flush()
    proc.stdin.close()
    proc.wait(timeout=10)
