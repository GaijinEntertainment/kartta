#!/usr/bin/env python3
"""Dump a kartta-mcp binary's tools/list and report its sizes and schema features.

usage: harness audit schema <binary>
Prints: the instructions' and the tools/list's bytes, each tool's description and schema bytes, every schema keyword
used, every parameter's type spelling, and whether any tool carries annotations, a title or an outputSchema.
Writes the tools array to <cache>/runs/tools-list.json.
"""
import collections
import json
import os
import subprocess
import sys


def main():
    env = {name: value for name, value in os.environ.items() if not name.startswith("KARTTA_")}
    env["KARTTA_TOOLS"] = "explicit"
    env["KARTTA_UPDATE_CHECK"] = "off"
    proc = subprocess.Popen([sys.argv[1]], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env)

    def rpc(ident, method, params):
        proc.stdin.write((json.dumps({"jsonrpc": "2.0", "id": ident, "method": method, "params": params}) + "\n").encode())
        proc.stdin.flush()
        return json.loads(proc.stdout.readline())

    init = rpc(1, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                 "clientInfo": {"name": "audit", "version": "1"}})
    proc.stdin.write(b'{"jsonrpc":"2.0","method":"notifications/initialized"}\n')
    proc.stdin.flush()
    tools = rpc(2, "tools/list", {})["result"]["tools"]
    proc.stdin.close()
    proc.wait()

    import harnesscfg

    out = harnesscfg.cache("runs", "tools-list.json")
    out.parent.mkdir(parents=True, exist_ok=True)
    print("tools/list written to", out)
    with open(out, "w") as handle:
        json.dump(tools, handle, indent=1)

    instructions = init["result"].get("instructions", "")
    print("instructions bytes", len(instructions.encode()))
    print("tools/list bytes", len(json.dumps(tools).encode()), "tools", len(tools))
    print("top-level tool keys", sorted({key for tool in tools for key in tool}))
    total_desc = 0
    print(f"{'tool':24} {'desc':>6} {'schema':>7} {'params':>6}")
    rows = []
    for tool in tools:
        desc = len(tool.get("description", "").encode())
        schema = len(json.dumps(tool.get("inputSchema", {})).encode())
        rows.append((desc + schema, tool["name"], desc, schema, len(tool["inputSchema"].get("properties", {}))))
        total_desc += desc
    for _, name, desc, schema, params in sorted(rows, reverse=True):
        print(f"{name:24} {desc:>6} {schema:>7} {params:>6}")
    print("descriptions total", total_desc)

    keywords = collections.Counter()

    def walk(node):
        if isinstance(node, dict):
            for key, value in node.items():
                keywords[key] += 1
                if key == "properties" and isinstance(value, dict):
                    for child in value.values():
                        walk(child)
                else:
                    walk(value)
        elif isinstance(node, list):
            for value in node:
                walk(value)

    for tool in tools:
        walk(tool["inputSchema"])
    print("schema keywords", dict(keywords))

    spellings = collections.Counter()
    for tool in tools:
        for name, prop in tool["inputSchema"].get("properties", {}).items():
            shape = {key: value for key, value in prop.items() if key not in ("description", "default")}
            spellings[(name, json.dumps(shape, sort_keys=True))] += 1
    for (name, shape), count in sorted(spellings.items()):
        print(f"{count:3} {name}: {shape}")


if __name__ == "__main__":
    main()
