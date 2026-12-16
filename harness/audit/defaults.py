#!/usr/bin/env python3
"""One kartta-mcp build under /usr/bin/time -l with a chosen content cache and content index, then timed grep calls.

usage: harness audit defaults <binary> <tree> <threads> [--cache DIR] [--index memory|file|mmap] [--index-dir DIR]
                   [--grep PATTERN ...] [--grep-limit N] [--settle S]

Prints one `build` line (secs, peak footprint, RSS after the build, max RSS, instructions retired), one `grep` line per
pattern (ms, the answer's first line), and the bytes the cache and index directories hold after the build, by
`du -sk` and by the sum of file sizes. The server's environment drops every KARTTA_ variable, then sets
KARTTA_WATCH=off, KARTTA_UPDATE_CHECK=off, KARTTA_THREADS and the options given; without --cache the binary keeps
its own cache default (no KARTTA_CACHE_DIR set at all). An index or a grep call that fails stops it.
"""
import argparse
import os
import re
import subprocess
import sys
import time
from pathlib import Path

import parity  # noqa: E402


def sizes(directory):
    if directory is None or not Path(directory).exists():
        return "absent"
    du = subprocess.run(["du", "-sk", str(directory)], capture_output=True, text=True).stdout.split()[0]
    total = files = 0
    for path in Path(directory).rglob("*"):
        if path.is_file():
            files += 1
            total += path.stat().st_size
    return f"du_kib={du} files={files} bytes={total} ({total / 2**20:.1f} MiB)"


def open_files(pid, directory):
    """The regular files the server holds open under `directory`, unlinked ones included, by `lsof`'s size column."""
    if directory is None:
        return "no index dir"
    out = subprocess.run(["lsof", "-n", "-P", "-p", str(pid)], capture_output=True, text=True).stdout
    prefix = str(Path(directory).resolve())
    total = count = 0
    for line in out.splitlines()[1:]:
        fields = line.split(None, 8)
        if len(fields) == 9 and fields[4] == "REG" and fields[8].startswith(prefix) and fields[6].isdigit():
            total += int(fields[6])
            count += 1
    return f"files={count} bytes={total} ({total / 2**20:.1f} MiB)"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("tree")
    parser.add_argument("threads")
    parser.add_argument("--cache")
    parser.add_argument("--index", choices=["memory", "file", "mmap"])
    parser.add_argument("--index-dir")
    parser.add_argument("--grep", action="append", default=[])
    parser.add_argument("--grep-limit", type=int)
    parser.add_argument("--settle", type=float, default=1)
    args = parser.parse_args()

    env = {name: value for name, value in os.environ.items() if not name.startswith("KARTTA_")}
    env["KARTTA_TOOLS"] = "explicit"
    env["KARTTA_WATCH"] = "off"
    env["KARTTA_UPDATE_CHECK"] = "off"
    env["KARTTA_THREADS"] = args.threads
    if args.cache is not None:
        env["KARTTA_CACHE_DIR"] = args.cache
    if args.index:
        env["KARTTA_GREP_INDEX"] = args.index
    if args.index_dir:
        Path(args.index_dir).mkdir(parents=True, exist_ok=True)
        env["KARTTA_GREP_INDEX_DIR"] = args.index_dir

    print(f"uptime {parity.uptime()}", flush=True)
    server = parity.Server(["/usr/bin/time", "-l", args.binary], env)
    pid = parity.child_of(server.proc.pid)
    started = time.monotonic()
    text, error = parity.wait_built(server.call, *server.call("index_repo", {"root": str(Path(args.tree).resolve())}))
    secs = time.monotonic() - started
    if error:
        server.close()
        sys.exit(f"the index failed: {text.splitlines()[0][:300] if text else ''}")
    time.sleep(args.settle)
    rss = int(subprocess.run(["ps", "-o", "rss=", "-p", str(pid)], capture_output=True, text=True).stdout.strip())
    print(f"index {text.splitlines()[0][:300]}", flush=True)
    print(f"build secs={secs:.2f} rss_after_build_mib={rss / 1024:.0f}", flush=True)
    print(f"open_files {open_files(pid, args.index_dir)}", flush=True)
    for pattern in args.grep:
        call = {"patterns": [pattern]}
        if args.grep_limit:
            call["max_results"] = args.grep_limit
        started = time.monotonic()
        answer, error = server.call("grep", call)
        ms = (time.monotonic() - started) * 1000
        print(f"grep {pattern!r} ms={ms:.0f} error={error} head={answer.splitlines()[0][:300] if answer else ''}",
              flush=True)
        if error:
            server.close()
            sys.exit(f"grep {pattern!r} failed")
    print(f"cache {sizes(args.cache)}", flush=True)
    print(f"index_dir {sizes(args.index_dir)}", flush=True)
    err = server.close()
    for name, pattern in (("peak_mib", r"(\d+)\s+peak memory footprint"),
                          ("maxrss_mib", r"(\d+)\s+maximum resident set size")):
        found = re.search(pattern, err)
        print(f"{name}={int(found.group(1)) / 2**20:.0f}" if found else f"{name}=nan")
    found = re.search(r"(\d+)\s+instructions retired", err)
    print(f"instr_g={int(found.group(1)) / 1e9:.1f}" if found else "instr_g=nan")
    print(f"uptime {parity.uptime()}")


if __name__ == "__main__":
    main()
