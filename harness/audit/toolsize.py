#!/usr/bin/env -S python3 -I
"""Measure a kartta-mcp binary's tools/list without writing anything, or compare two binaries' lists.

usage: harness audit toolsize <binary> [<binary-b>]
One binary: the raw tools/list result's bytes as the server sent it, the instructions' bytes, then per tool its
description bytes, its inputSchema bytes (compact JSON), its keys and whether it carries annotations, sorted by
description size. Ends with the bytes repeated by each parameter name across tools.

Two binaries: per tool, each side's whole entry in bytes (compact JSON) and description in characters, which is how
Claude Code cuts a description, with b's change; then the totals and the instructions of each side. index_repo and
index_root (kartta #170 on) pair as one tool; a tool only one side lists shows - on the other.
"""
import collections
import json
import os
import subprocess
import sys

COMPACT = (",", ":")
# The index tool's name on each side of kartta #170, paired so a comparison across it lines the tool up.
RENAMED = {"index_root": "index_repo"}


def listing(binary):
    """The raw tools/list line, the initialize result and the tools, from one server that indexes nothing."""
    env = {name: value for name, value in os.environ.items() if not name.startswith("KARTTA_")}
    env["KARTTA_TOOLS"] = "explicit"
    env["KARTTA_UPDATE_CHECK"] = "off"
    proc = subprocess.Popen([binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env)

    def rpc(ident, method, params):
        proc.stdin.write((json.dumps({"jsonrpc": "2.0", "id": ident, "method": method, "params": params}) + "\n").encode())
        proc.stdin.flush()
        return proc.stdout.readline()

    init = json.loads(rpc(1, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                            "clientInfo": {"name": "toolsize", "version": "1"}}))
    proc.stdin.write(b'{"jsonrpc":"2.0","method":"notifications/initialized"}\n')
    proc.stdin.flush()
    raw = rpc(2, "tools/list", {})
    proc.stdin.close()
    proc.wait(timeout=30)
    return raw, init["result"], json.loads(raw)["result"]["tools"]


def one(binary):
    raw, init, tools = listing(binary)
    result_bytes = len(json.dumps(json.loads(raw)["result"], separators=COMPACT).encode())
    instructions = init.get("instructions", "")
    print(f"raw_line_bytes={len(raw)} result_compact_bytes={result_bytes} tools={len(tools)} "
          f"instructions_bytes={len(instructions.encode())}")
    rows = []
    per_param = collections.Counter()
    for tool in tools:
        desc = len(tool.get("description", "").encode())
        schema = len(json.dumps(tool.get("inputSchema", {}), separators=COMPACT).encode())
        whole = len(json.dumps(tool, separators=COMPACT).encode())
        props = tool.get("inputSchema", {}).get("properties", {})
        for name, spec in props.items():
            per_param[name] += len(json.dumps(spec, separators=COMPACT).encode())
        rows.append((desc, schema, whole, tool["name"], sorted(tool.keys()), "annotations" in tool))
    for desc, schema, whole, name, keys, annotated in sorted(rows, reverse=True):
        print(f"{name:22} desc={desc:5} schema={schema:5} whole={whole:5} keys={','.join(keys)} annotations={annotated}")
    print("per-parameter bytes over all tools:", ", ".join(f"{k}={v}" for k, v in per_param.most_common(8)))


def sizes(tools):
    """Each tool, its index tool under one name, mapped to (entry bytes, description characters, listed name)."""
    return {RENAMED.get(tool["name"], tool["name"]): (len(json.dumps(tool, separators=COMPACT).encode()),
                                                      len(tool.get("description", "")), tool["name"])
            for tool in tools}


def two(binary_a, binary_b):
    (raw_a, init_a, tools_a), (raw_b, init_b, tools_b) = listing(binary_a), listing(binary_b)
    a, b = sizes(tools_a), sizes(tools_b)
    print(f"a: {binary_a}\nb: {binary_b}")
    print(f"{'tool':26} {'a_bytes':>8} {'b_bytes':>8} {'delta':>7} {'a_chars':>8} {'b_chars':>8} {'delta':>7}")

    def cell(value):
        return "-" if value is None else str(value)

    totals = [0, 0, 0, 0]
    for key in sorted(a.keys() | b.keys(), key=lambda key: -max(a.get(key, (0, 0))[0], b.get(key, (0, 0))[0])):
        ab, ac, an = a.get(key, (None, None, None))
        bb, bc, bn = b.get(key, (None, None, None))
        name = an or bn if an == bn or not (an and bn) else f"{an}>{bn}"
        delta_bytes = bb - ab if ab is not None and bb is not None else None
        delta_chars = bc - ac if ac is not None and bc is not None else None
        totals = [total + (value or 0) for total, value in zip(totals, (ab, bb, ac, bc))]
        print(f"{name:26} {cell(ab):>8} {cell(bb):>8} {cell(delta_bytes):>7} {cell(ac):>8} {cell(bc):>8} "
              f"{cell(delta_chars):>7}")
    print(f"{'total':26} {totals[0]:8} {totals[1]:8} {totals[1] - totals[0]:7} {totals[2]:8} {totals[3]:8} "
          f"{totals[3] - totals[2]:7}")
    ia, ib = init_a.get("instructions", ""), init_b.get("instructions", "")
    print(f"{'instructions':26} {len(ia.encode()):8} {len(ib.encode()):8} {len(ib.encode()) - len(ia.encode()):7} "
          f"{len(ia):8} {len(ib):8} {len(ib) - len(ia):7}")
    print(f"tools/list raw line bytes: a={len(raw_a)} b={len(raw_b)} delta={len(raw_b) - len(raw_a)}")


def main():
    if len(sys.argv) not in (2, 3) or sys.argv[1] in ("-h", "--help"):
        sys.exit(__doc__)
    if len(sys.argv) == 2:
        one(sys.argv[1])
    else:
        two(sys.argv[1], sys.argv[2])


if __name__ == "__main__":
    sys.exit(main())
