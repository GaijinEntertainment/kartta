#!/usr/bin/env python3 -I
"""usage: GO_DIR=<Go package dir> linkab.py <rounds> <header dir> <work dir> <label>=<archive dir>...

Links one C program and one Go test binary against each archive, in turn, under /usr/bin/time -l on macOS. Prints each
archive's size and, per link, the median wall seconds, peak footprint and output size.
"""
import os
import re
import statistics
import subprocess
import sys

rounds = int(sys.argv[1])
header, work = sys.argv[2], sys.argv[3]
sides = dict(arg.split("=", 1) for arg in sys.argv[4:])
go_dir = os.environ["GO_DIR"]
main = os.path.join(work, "main.c")
with open(main, "w", encoding="utf8") as file:
    file.write('#include "kartta.h"\nint main(void) { return kartta_abi_version() != KARTTA_ABI_VERSION; }\n')


def timed(command, cwd, env=None):
    done = subprocess.run(["/usr/bin/time", "-l", *command], cwd=cwd, env=env, capture_output=True, text=True, check=True)
    real = float(re.search(r"([\d.]+) real", done.stderr).group(1))
    peak = int(re.search(r"(\d+)\s+peak memory footprint", done.stderr).group(1))
    return real, peak


def link_c(label, directory):
    out = os.path.join(work, f"c-{label}")
    command = ["cc", f"-I{header}", main, f"-L{directory}", "-lkartta_ffi", "-framework", "CoreServices", "-framework",
               "CoreFoundation", "-liconv", "-o", out]
    return timed(command, work) + (out,)


def link_go(label, directory):
    out = os.path.join(work, f"go-{label}")
    env = dict(os.environ, CGO_LDFLAGS=f"-L{directory}", GOMAXPROCS="2", GOFLAGS="-p=2")
    return timed(["go", "test", "-c", "-o", out, "."], go_dir, env) + (out,)


rows = {}
for index in range(rounds):
    order = list(sides.items())
    if index % 2:
        order.reverse()
    for label, directory in order:
        for kind, link in (("c", link_c), ("go", link_go)):
            rows.setdefault((label, kind), []).append(link(label, directory))

for label, directory in sides.items():
    print(label, os.path.getsize(os.path.join(directory, "libkartta_ffi.a")) / 1e6, "MB archive")
    for kind in ("c", "go"):
        runs = rows[(label, kind)]
        real = statistics.median(run[0] for run in runs)
        peak = statistics.median(run[1] for run in runs) / 1e6
        size = os.path.getsize(runs[0][2]) / 1e6
        print(f"  {kind}: {real:.2f} s (min {min(run[0] for run in runs):.2f}), peak {peak:.0f} MB, output {size:.2f} MB")
