#!/usr/bin/python3 -I
"""Usage: native.py <checkout>. Lists every package the artifacts reach through normal edges that compiles or links
foreign code: a `links` key or a build dependency on cc/cmake/bindgen, and the C-family files it holds."""
import json
import os
import subprocess
import sys

root = sys.argv[1]
m = json.loads(
    subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--offline"],
        cwd=root,
        capture_output=True,
        text=True,
    ).stdout
)
pk = {p["id"]: p for p in m["packages"]}
nodes = {n["id"]: n for n in m["resolve"]["nodes"]}
work = set(m["workspace_members"])
seen = set()
stack = [i for i in work if pk[i]["name"] in ("kartta-mcp", "kartta-ffi", "kartta-node")]
while stack:
    i = stack.pop()
    if i in seen:
        continue
    seen.add(i)
    for d in nodes[i]["deps"]:
        if any(k["kind"] is None for k in d["dep_kinds"]):
            stack.append(d["pkg"])
EXT = (".c", ".cc", ".cpp", ".h", ".hpp", ".s", ".S", ".asm")
for i in sorted(seen - work, key=lambda x: pk[x]["name"]):
    p = pk[i]
    d = os.path.dirname(p["manifest_path"])
    build = [x["name"] for x in p["dependencies"] if x["kind"] == "build"]
    native = [b for b in build if b in ("cc", "cmake", "bindgen", "pkg-config", "vcpkg")]
    files = []
    for w, _, fs in os.walk(d):
        files += [os.path.relpath(os.path.join(w, f), d) for f in fs if f.endswith(EXT)]
    if p.get("links") or native or files:
        print(p["name"], p["version"], "links=" + str(p.get("links")), "build=" + ",".join(native), len(files))
        top = sorted({os.path.dirname(f) or "." for f in files})
        print("   dirs:", " ".join(top[:14]))
