#!/usr/bin/env python3 -I
"""Run the `run` steps of ci.yml's `package` job on a checkout, each to its own exit status.

Usage: packagejob.py <checkout> <ci.yml> <target-dir> <threads> [--no-verify]

`ci.yml` is passed apart from the checkout, so the job of a tip runs on a base that has no such job. The steps run as
GitHub runs them: `bash -e`, and `bash -e -o pipefail` for a step that sets `shell: bash`. Prints
`step <rc> <seconds> <name>` per step and exits 1 when any step failed.
"""

import os
import re
import subprocess
import sys
import time

(checkout, workflow, target, threads) = sys.argv[1:5]
no_verify = "--no-verify" in sys.argv[5:]

text = open(workflow, encoding="utf-8").read()
job = text.split("\n  package:\n", 1)[1].split("\n  # constraint: the target is one watch.rs", 1)[0]

steps = []
for block in re.split(r"\n      - ", "\n" + job)[1:]:
    env = dict(re.findall(r"^          (RUST\w+): (.+)$", block, re.M))
    name = re.search(r"^name: (.+)$", block, re.M)
    multi = re.search(r"run: \|\n((?:          .*\n?)+)", block)
    single = re.search(r"^(?:\s*)run: (.+)$", block, re.M)
    if multi:
        command = "\n".join(line[10:] for line in multi.group(1).splitlines())
    elif single:
        command = single.group(1).strip()
        if command.startswith('"') and command.endswith('"'):
            command = command[1:-1]
    else:
        continue
    if "rustup toolchain" in command:
        continue
    pipefail = re.search(r"^ +shell: bash$", block, re.M) is not None
    steps.append((name.group(1) if name else command, command, env, pipefail))

failed = 0
for name, command, env, pipefail in steps:
    if no_verify and command.startswith("cargo package"):
        command += " --no-verify"
    command = re.sub(r"\btarget/", target + "/", command)
    environment = dict(os.environ, CARGO_TARGET_DIR=target, CARGO_BUILD_JOBS=threads, RAYON_NUM_THREADS=threads, **env)
    begin = time.monotonic()
    shell = ["bash", "-e", *(["-o", "pipefail"] if pipefail else [])]
    status = subprocess.run([*shell, "-c", command], cwd=checkout, env=environment).returncode
    print(f"step {status} {time.monotonic() - begin:.1f} {name}", flush=True)
    failed |= status != 0
sys.exit(1 if failed else 0)
