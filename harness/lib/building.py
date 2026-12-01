#!/usr/bin/env python3 -I
"""usage: harness parity building <kartta-mcp> <tree> [threads]

Times one index_repo of <tree> on a fresh server with KARTTA_WATCH=off, prints its first line, then polls index_stats
each second until the index is ready and prints the build's whole wall time. Shows whether index_repo answered before
the build ended."""
import sys
import time
from pathlib import Path

import parity

binary, tree = sys.argv[1], str(Path(sys.argv[2]).resolve())
threads = int(sys.argv[3]) if len(sys.argv) > 3 else None
server = parity.Server([binary], parity.server_env(threads=threads))
started = time.monotonic()
text, error = server.call("index_repo", {"root": tree})
print(f"index_repo answered after {time.monotonic() - started:.1f} s, error={error}: {text.splitlines()[0][:300]}")
text, error = parity.wait_built(server.call, text, error)
server.close()
if error:
    sys.exit(f"index failed after {time.monotonic() - started:.1f} s: {text.splitlines()[0][:300]}")
print(f"index ready after {time.monotonic() - started:.1f} s: {text.splitlines()[0][:300]}")
