#!/usr/bin/env -S python3 -I
"""usage: harness parity stats <kartta-mcp> <tree> <cache-dir|-> <threads>

Builds <tree> on a fresh server with the watch off and KARTTA_CACHE_DIR set to <cache-dir> (none for -), waits for the
index, prints the build's seconds and index_stats {"coverage": true} whole, then, once the server has exited, the bytes
the cache directory holds. A build or an index_stats call that fails exits 1 after the answer that says so."""
import sys
import time
from pathlib import Path

import parity

binary, tree, cache, threads = sys.argv[1], str(Path(sys.argv[2]).resolve()), sys.argv[3], int(sys.argv[4])
server = parity.Server([binary], parity.server_env(cache_dir=None if cache == "-" else cache, threads=threads))
started = time.monotonic()
text, failed = server.call("index_repo", {"root": tree})
text, failed = parity.wait_built(server.call, text, failed)
print(f"built in {time.monotonic() - started:.1f} s")
if failed:
    server.close()
    sys.exit(f"harness parity stats: the build failed: {text}")
stats, failed = server.call("index_stats", {"coverage": True})
print(stats)
server.close()
if failed:
    sys.exit("harness parity stats: index_stats failed")
if cache != "-":
    print(f"cache {cache}: {sum(path.stat().st_size for path in Path(cache).rglob('*') if path.is_file())} bytes")
