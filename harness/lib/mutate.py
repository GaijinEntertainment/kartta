#!/usr/bin/env python3
"""usage: harness proof mutate [--rev <commit>] [--log <file>] [--dump <tree>
       [--bin edges|sites|implementors|includes|extracts|ambiguous|unbound] [--language L[,L...]] [--threads N]]
       <scratch-worktree> <target-dir> <change>...
       -- <cargo test args | go test ... | vp test ... | sh <script> ...>

Shows that a test pins a behavior: applies a change that disables the behavior in a clean scratch worktree, runs the
tests, puts the files the change touched back as they were, after an interrupt too, and reports whether the tests
failed, which is the wanted outcome, with every failing test (`failing=N`) and five panic lines. A run that fails with
no failing test (a change that does not build, a test that aborts, or a cargo argument it refuses) reports BROKEN and
counts as unpinned. A tracked file that is not as it was after a change is put back ends the run with its path, as the
old path of a rename does: write such a patch with `git diff --no-renames`.

A change is a substitution file (`*.sub`, see `harness proof substitute --help`), which still applies after an edit
moves its lines, or a `git diff` patch. Changes joined by `+` (`a.sub+b.sub`) apply together as one mutation, for a
control that needs both at once. A change that does not apply reads STALE before anything builds and counts as unpinned.

The target directory holds the last mutation's artifacts, and cargo takes them as fresh in another worktree of the same
sources, so never build your unit's worktree into it. A change that only a suite outside the cargo arguments pins reads
as PASSED, so name the suites that hold the tests. The run passes `--locked -q --no-fail-fast`, and drops a copy of each
from the cargo arguments before their `--`, which cargo would refuse. The exit status is the check: through a pipe, read
`unpinned=` in the last line instead.

A command after `--` that starts with `go` runs as given in `bindings/go` in place of `cargo test`, for a mutation of
the Go binding: `-- go test -race -run Test_X ./...`, with `CGO_LDFLAGS` naming a built `libkartta_ffi.a` in the
environment. One that starts with `vp` runs in `bindings/node`, for the Node binding (`-- vp test run <file>`; the
worktree needs its node_modules and built addon), and vitest's `FAIL` lines name the failing tests. A Go package
that does not build (`[build failed]`) and a vitest run that collects no test (a file that does not transform) read
BROKEN, with their compiler lines. One that starts with `sh`, `bash` or `zsh` runs as given in the worktree, for a
script, and any non-zero exit reads as pinned.

MUTATE_TIMEOUT=<seconds> bounds each test run: a run past it is killed with every process it started and reads HUNG, a
test the change deadlocks (one that waits on a handle the mutated code never releases). A hang is not counted as pinned,
since CI shows it only as its own timeout: read the hanging test. The last line is `== done unpinned=N hung=M`, and the
exit status is N + M. HARNESS_WRAPPER names a command that runs each test command, as `harness gates rust --help` says;
its wait counts toward MUTATE_TIMEOUT. --rev <commit> first checks the scratch worktree out at that commit, detached, so
a rerun after a fold tests the folded commit; without it the run tests the worktree's HEAD as it stands. --log <file>
appends each line the run prints to stdout to the file as it prints it, so a caller killed before the end keeps every
result so far.

--dump <tree> shows whether a change the tests do not pin moves a real tree's dump: it dumps the unchanged scratch
worktree, then each change that reads PASSED, through `harness dump one <scratch-worktree> <tree>` with --bin (edges by
default), --language and --threads passed on, and prints under the PASSED line whether the mutant's dump equals the
unchanged one's, row for row, and when it does not, the delta that the bin's comparer prints. Each mutant's bins build
under their own dump cache key.
"""
import argparse
import contextlib
import os
import re
import signal
import subprocess
import sys
import time
from pathlib import Path

import gates
import substitute
from system import stop_call

COMPARERS = {**dict.fromkeys(("edges", "sites", "implementors", "includes"), ("edges", "delta")),
             "extracts": ("symbols", "extracts"), "ambiguous": ("edges", "ambiguous"), "unbound": ("edges", "unbound")}
SCRIPTS = ("sh", "bash", "zsh")
DIRECTORIES = {"go": "bindings/go", "vp": "bindings/node", **dict.fromkeys(SCRIPTS, ".")}
OWN_ARGUMENTS = ("--locked", "-q", "--quiet", "--no-fail-fast")
STOPS = [getattr(signal, name) for name in ("SIGINT", "SIGTERM", "SIGHUP", "SIGBREAK") if hasattr(signal, name)]
COLOR = r"(?:\x1b\[[0-9;]*m)*"
# constraint: vitest's FAIL names a test (`file > test`) or a file (`file [ file ]`), where Go's names a package
FAILING = re.compile(rf"---- .+ stdout ----$|\s*--- FAIL: \S+ \([\d.]+s\)|{COLOR}\s*FAIL\s.*(?: > | \[ .+ \])")
NO_TESTS = re.compile(rf"{COLOR}\s*Tests\s.*no tests")
PANIC = re.compile(r".*panicked at")
RUNNING = re.compile(r"test .* has been running|running")
BUILD_ERROR = re.compile(rf"error|\s*Caused by|\S+\.go:\d+:\d+: |{COLOR}\w*Error{COLOR}: |\[[A-Z_]+\] ")


def on_stop(action):
    for each in STOPS:
        signal.signal(each, action)


def interrupt(signum, _frame):
    sys.exit(128 + signum)


def git_apply(worktree, patch, *options):
    return subprocess.run(["git", "-C", str(worktree), "apply", *options, str(patch)], check=True,
                          stdout=subprocess.PIPE, encoding="utf-8").stdout


@contextlib.contextmanager
def applied(worktree, change):
    """Holds the change in the worktree, and puts back the content that each file it touches had before. Ends the run
    when git then reads a tracked file as changed."""
    before = {}

    def keep(name):
        path = worktree / name
        before.setdefault(path, path.read_bytes() if path.exists() else None)
    try:
        for part in (Path(part).resolve() for part in change.split("+")):
            if part.suffix == ".sub":
                located = substitute.locate(worktree, part, False)
                keep(located[0])
                substitute.write(worktree, *located)
            else:
                for name in re.findall(r"\t([^\t\0]+)\0", git_apply(worktree, part, "--numstat", "-z")):
                    keep(name)
                git_apply(worktree, part)
        yield
    finally:
        on_stop(signal.SIG_IGN)
        failures = []
        for path, content in before.items():
            try:
                if content is None:
                    path.unlink(missing_ok=True)
                else:
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_bytes(content)
            except OSError as error:
                failures.append(f"cannot put {path} back: {error}")
        on_stop(interrupt)
        if changed := gates.git(worktree, "status", "--porcelain", "-uno"):
            failures.append(f"{worktree} is not as it was before {change}:\n{changed}")
        if failures:
            sys.exit("\n".join(failures))


def test_command(worktree, tests):
    """The command that runs the tests and the directory it runs in."""
    if tests and tests[0] in DIRECTORIES:
        return tests, worktree / DIRECTORIES[tests[0]]
    split = tests.index("--") if "--" in tests else len(tests)
    return ["cargo", "test", "--locked", "-q", "--no-fail-fast",
            *(each for each in tests[:split] if each not in OWN_ARGUMENTS), *tests[split:]], worktree


def run_tests(command, directory, limit):
    """The exit status of the tests, None for a run stopped at the limit, and the lines they printed."""
    child = subprocess.Popen(gates.wrapped(command), cwd=directory, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                             stderr=subprocess.STDOUT, encoding="utf-8", errors="replace", start_new_session=True)
    stop = stop_call(child)
    deadline = time.monotonic() + limit
    output = None
    try:
        while output is None and time.monotonic() < deadline:
            # constraint: on Windows Python acts on a signal only once the wait it is in ends
            with contextlib.suppress(subprocess.TimeoutExpired):
                output = child.communicate(timeout=1)[0]
    finally:
        with contextlib.suppress(ProcessLookupError):
            stop()
    if output is None:
        return None, child.communicate()[0].splitlines()
    return child.returncode, output.splitlines()


def matching(pattern, output):
    return [line for line in output if pattern.match(line)]


def failing_lines(names, output):
    panics = matching(PANIC, output)
    return [*names, *panics[:5], *([f"... {len(panics) - 5} more panic lines"] if len(panics) > 5 else [])]


def judge(status, output, is_script, limit):
    """What the run of a mutation shows, why in a few words, and the lines that say more."""
    names = matching(FAILING, output)
    if status is None:
        return "HUNG", f"(the run outlived MUTATE_TIMEOUT={limit:g} s and was killed: a test hangs under it)", \
            matching(RUNNING, output)[:5]
    if status == 0:
        return "PASSED", "(the tests do not pin it)", []
    if is_script:
        return "FAILED", f"(pinned: the script exited {status})", output[-3:]
    if names and not matching(NO_TESTS, output):
        return "FAILED", f"(pinned) failing={len(names)}", failing_lines(names, output)
    return "BROKEN", "(the run fails with no failing test, so it proves nothing)", matching(BUILD_ERROR, output)[:3]


def harness(*args, **streams):
    return subprocess.run([sys.executable, os.environ["HARNESS"], *args], stdout=subprocess.PIPE, encoding="utf-8",
                          errors="replace", **streams)


def dump(worktree, tree, arguments):
    """The path of the worktree's dump of the tree, or None when it failed, which `dump one` explains on stderr."""
    done = harness("dump", "one", str(worktree), tree, *arguments)
    return None if done.returncode else Path(done.stdout.splitlines()[-1])


def rows(path):
    with path.open("rb") as lines:
        return sorted(lines)


def main():
    parser = argparse.ArgumentParser(usage=__doc__.split("\n\n")[0].removeprefix("usage: "), allow_abbrev=False)
    for name in ("--rev", "--log", "--dump", "--language", "--threads"):
        parser.add_argument(name)
    parser.add_argument("--bin", choices=COMPARERS)
    parser.add_argument("worktree", type=Path)
    parser.add_argument("target", type=Path)
    parser.add_argument("changes", nargs="+")
    if "--" not in sys.argv:
        parser.error("name the tests after --")
    split = sys.argv.index("--")
    options = parser.parse_args(sys.argv[1:split])
    tests, worktree, tree = sys.argv[split + 1:], options.worktree, options.dump
    dump_arguments = [word for name in ("bin", "language", "threads") if (value := getattr(options, name))
                      for word in (f"--{name}", value)]
    if dump_arguments and not tree:
        parser.error("--bin, --language and --threads go with --dump <tree>")
    kind = options.bin or "edges"
    gates.refuse_changes(worktree)
    if options.rev:
        gates.check_out(worktree, options.rev)
    say = gates.reporter(options.log)
    os.environ["CARGO_TARGET_DIR"] = str(options.target.resolve())
    limit = float(os.environ.get("MUTATE_TIMEOUT") or 0) or float("inf")
    on_stop(interrupt)

    unpinned = hung = 0
    fresh = []
    for change in options.changes:
        try:
            with applied(worktree, change):
                fresh.append(change)
        except (OSError, LookupError, ValueError, subprocess.CalledProcessError) as error:
            say(f"STALE {change} (it does not apply, so it proves nothing): {error}")
            unpinned += 1

    def finish():
        say(f"== done unpinned={unpinned} hung={hung}")
        sys.exit(unpinned + hung)

    if not fresh:
        finish()
    say(f"== testing {gates.git(worktree, 'log', '-1', '--format=%h %s')}")
    command, directory = test_command(worktree, tests)
    status, output = run_tests(command, directory, limit)
    if status is None:
        say(f"the unchanged tree's tests outlived MUTATE_TIMEOUT={limit:g} s, so no mutation can be read against it")
        sys.exit(2)
    if status:
        names = matching(FAILING, output)
        say("the unchanged tree fails these tests, so no mutation can show that it pins anything: "
            f"failing={len(names)}")
        for line in failing_lines(names, output) if names else [
                "no test failed: the test command refused an argument or the tree does not build:",
                *matching(BUILD_ERROR, output)[:3]]:
            say(f"   {line}")
        sys.exit(2)
    if tree:
        unchanged = dump(worktree, tree, dump_arguments)
        if not unchanged:
            say(f"the unchanged tree's {kind} dump of {tree} failed: dump one's stderr says why")
            sys.exit(2)
        unchanged_rows = rows(unchanged)

    for number, change in enumerate(fresh, 1):
        print(f"== change {number} of {len(fresh)}: {change}", file=sys.stderr)
        with applied(worktree, change):
            status, output = run_tests(command, directory, limit)
            verdict, reason, details = judge(status, output, command[0] in SCRIPTS, limit)
            say(f"{verdict} {change} {reason}")
            for line in details:
                say(f"   {line}")
            unpinned += verdict in ("PASSED", "BROKEN")
            hung += verdict == "HUNG"
            if verdict != "PASSED" or not tree:
                continue
            mutant = dump(worktree, tree, dump_arguments)
        if not mutant:
            say(f"   the mutant's {kind} dump of {tree} failed: dump one's stderr says why")
        elif rows(mutant) == unchanged_rows:
            say(f"   the mutant's {kind} dump of {tree} equals the unchanged tree's: the change moves no row of it")
        else:
            comparer = [*COMPARERS[kind], str(unchanged), str(mutant)]
            say(f"   the mutant moves the {kind} dump of {tree}: harness {' '.join(comparer)}")
            for line in harness(*comparer, stderr=subprocess.STDOUT).stdout.splitlines():
                say(f"   {line}")
    finish()


if __name__ == "__main__":
    main()
