#!/usr/bin/env python3
"""usage: harness gates rust [--log <file>] <detached-scratch-worktree> <target-dir> <jobs> <commit>...
       harness gates rust [--log <file>] --width <repo> <commit>...

Runs the gates that `.claude/rules/rust.md` lists under `<verification>` on each commit given, in the scratch worktree,
one after another. It checks each commit out there, so it refuses a worktree that is on a branch or holds changes: pass
one made with `git worktree add --detach`. `deny` and `notices` run on a commit that changes a Cargo.toml, Cargo.lock,
deny.toml, rust-toolchain.toml or notices/. `width` names each line past 120 characters that the commit adds to a Rust,
TypeScript or Go file. No gate installs the toolchain that `msrv` needs.

Prints one line per gate and commit on stdout, `PASS <gate> <commit>`, `FAIL`, `FLAKY` or `SKIP`, then
`== done fail=<0|1>`, and exits with that value. What the commands print goes to stderr, without the lines of the tests
that pass. A failed gate stops no other, and a failed suite no other suite. The failed tests, the first 50 of them, run
once more one by one, and the lines under `test` name each failed test and say whether it then passed; `FLAKY`, which
counts as passed, means that every one did and nothing else failed. A documentation test is not repeated and counts as
failed. A run of no test fails.

A commit that no gate fails is recorded in <target-dir>/gates-passed by its tree, its parent's tree, this program and
the rule file, and a commit that matches a record is skipped; delete the file to run them again. --width runs the width
check alone, in any checkout of the repository, with no checkout of the commits and no build. --log <file> appends each
line of stdout to the file as it is printed, so a caller killed in the middle of a series keeps the results so far.

HARNESS_WRAPPER in the environment names a command that runs the command of `clippy`, `msrv`, `doc` and `test`,
`bash /path/to/queue.sh` say, which gets that command as its arguments.
"""
import argparse
import os
import re
import shlex
import shutil
import subprocess
import sys
from pathlib import Path
from types import SimpleNamespace

RULE = Path(__file__).resolve().parents[2] / ".claude/rules/rust.md"
MAX_WIDTH = 120
MAX_REPEATED = 50
BUILD_GATES = ("clippy", "msrv", "doc", "test")
DEPENDENCY_PATHS = ("Cargo.lock", "*Cargo.toml", "deny.toml", "rust-toolchain.toml", "notices")
PASSING = re.compile(r"$|running \d+ test|test .* \.\.\. (ok|ignored)|test result: ok|all doctests ran"
                     r"|\s+(Blocking|Compiling|Doc-tests|Finished|Running) ")


def reporter(log):
    """A function that prints a line on stdout, and appends it to the log file where there is one."""
    sys.stdout.reconfigure(encoding="utf-8")
    log = log and open(log, "a", encoding="utf-8", buffering=1)

    def say(line):
        print(line, flush=True)
        if log:
            print(line, file=log)
    return say


def git(worktree, *args):
    done = subprocess.run(["git", "-C", str(worktree), *args], stdout=subprocess.PIPE, encoding="utf-8",
                          errors="replace")
    if done.returncode:
        sys.exit(f"git {' '.join(args)} failed in {worktree}")
    return done.stdout.rstrip("\n")


def refuse_changes(worktree):
    if git(worktree, "status", "--porcelain"):
        sys.exit(f"{worktree} has changes; pass a clean scratch worktree")


def check_out(worktree, commit):
    branch = git(worktree, "branch", "--show-current")
    if branch:
        sys.exit(f"{worktree} is on branch {branch}, which a checkout of {commit} would detach. Pass a worktree made "
                 "with git worktree add --detach.")
    git(worktree, "checkout", "-q", "--detach", commit)


def located(words):
    # constraint: Windows looks for a bare name in System32 before PATH, where bash is WSL's, and adds .exe alone
    return [shutil.which(words[0]) or words[0], *words[1:]]


def wrapped(words):
    """The arguments that start a command that builds or tests, behind HARNESS_WRAPPER."""
    return located([*shlex.split(os.environ.get("HARNESS_WRAPPER", "")), *words])


def listed_gates():
    """Each gate's command by the gate's name, in the order of the rule file."""
    return dict(re.findall(r"^  - (\w+): [^`]*`([^`]+)`", RULE.read_text(encoding="utf-8"), re.MULTILINE))


def long_added_lines(worktree, commit):
    """Each line past the width that the commit adds, as <path>:<line>:<text>: a series gated from a base that CI passed
    then names each long line once, at the commit that adds it."""
    shown = git(worktree, "-c", "core.quotepath=false", "show", "--format=", "--diff-merges=first-parent", "-M", "-U0",
                "--no-color", "--no-ext-diff", "--dst-prefix=", commit, "--", "*.rs", "*.ts", "*.go")
    path, number, in_hunk = None, 0, False
    for text in shown.split("\n"):
        if text.startswith("diff --git "):
            in_hunk = False
        elif text.startswith("@@ "):
            in_hunk = True
            number = int(re.match(r"@@ -\S+ \+(\d+)", text)[1])
        elif not in_hunk:
            if text.startswith("+++ "):
                path = text[4:].rstrip("\t")
        elif text.startswith("+"):
            if len(text) > MAX_WIDTH + 1:
                yield f"{path}:{number}:{text[1:]}"
            number += 1


def rust_version(worktree):
    version = re.search(r'^rust-version = "([\d.]+)"', (worktree / "Cargo.toml").read_text(encoding="utf-8"),
                        re.MULTILINE)
    if not version:
        sys.exit(f"{worktree / 'Cargo.toml'} states no rust-version")
    return version[1] if version[1].count(".") == 2 else f"{version[1]}.0"


def start(worktree, name, command, *extra, settings, **streams):
    """Starts a gate's command line, which may set variables before the program it names."""
    words = shlex.split(command)
    while "=" in words[0]:
        variable, value = words.pop(0).split("=", 1)
        settings = {**settings, variable: value}
    if words[0] == "python":
        words[0] = sys.executable
    arguments = (wrapped if name in BUILD_GATES else located)([*words, *extra])
    return subprocess.Popen(arguments, cwd=worktree, env={**os.environ, **settings}, stdin=subprocess.DEVNULL,
                            **streams)


def run_tests(worktree, command, *extra):
    """The counts of a test run, the names of its passed and its failed tests, and the targets that ended without a
    result, as a test that aborts ends its target."""
    child = start(worktree, "test", command, *extra, settings={}, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                  encoding="utf-8", errors="replace")
    run = SimpleNamespace(passed=0, failed=0, suites=0, passed_names=set(), failed_names=set(), ended_early=[])
    in_failed_names = has_failed_result = False
    for line in map(str.rstrip, child.stdout):
        if result := re.match(r"test result: (\w+)\. (\d+) passed; (\d+) failed", line):
            run.suites += 1
            run.passed += int(result[2])
            run.failed += int(result[3])
            has_failed_result = result[1] == "FAILED"
        # constraint: on one thread a test that aborts leaves its own line open before cargo's error
        elif target := re.search(r"error: (?:doc)?test failed, to rerun pass `(.+)`", line):
            if not has_failed_result:
                run.ended_early.append(target[1])
            has_failed_result = False
        elif test := re.match(r"test (.+?)(?: - should panic)? \.\.\. ok$", line):
            run.passed_names.add(test[1])
        in_failed_names = line == "failures:" or in_failed_names and line.startswith("    ")
        if in_failed_names and line != "failures:":
            run.failed_names.add(line.strip())
        if not PASSING.match(line):
            print(line, file=sys.stderr)
    run.ok = child.wait() == 0
    return run


def test_gate(worktree, command):
    first = run_tests(worktree, command)
    counts = f"passed={first.passed} failed={first.failed} suites={first.suites}"
    if first.ok:
        return ("PASS", [counts]) if first.passed else ("FAIL", [counts, "no test ran"])
    names, ended_early = sorted(first.failed_names), first.ended_early
    passed_alone = set()
    if names:
        again = run_tests(worktree, command, "--", "--exact", "--test-threads=1", *names[:MAX_REPEATED])
        passed_alone = again.passed_names - again.failed_names
        ended_early = [*ended_early, *again.ended_early]
    is_flaky = names and not ended_early and again.ok and passed_alone.issuperset(names)
    return "FLAKY" if is_flaky else "FAIL", [
        counts,
        *(f"{name}: failed, then {'passed' if name in passed_alone else 'did not pass'} alone" for name in names),
        *(f"{target}: ended without a result" for target in ended_early)]


def run_gate(worktree, commit, name, command):
    """The verdict of one gate on the commit checked out, and the lines that say more."""
    if name == "width":
        long_lines = list(long_added_lines(worktree, commit))
        return "FAIL" if long_lines else "PASS", long_lines
    if name == "test":
        return test_gate(worktree, command)
    if name in ("deny", "notices") and not git(worktree, "show", "--format=", "--name-only",
                                               "--diff-merges=first-parent", commit, "--", *DEPENDENCY_PATHS):
        return "SKIP", ["the commit changes neither the dependencies nor the toolchain"]
    settings = {"CARGO_TERM_QUIET": "true"}
    if name == "msrv":
        command = command.replace("<version>", rust_version(worktree))
        # constraint: cargo +<version> installs a missing toolchain
        settings["RUSTUP_AUTO_INSTALL"] = "0"
    status = start(worktree, name, command, settings=settings, stdout=sys.stderr).wait()
    stale = git(worktree, "diff", "--name-only", "--", "notices").split() if name == "notices" else []
    if stale:
        git(worktree, "checkout", "-q", "--", "notices")
    if status:
        return "FAIL", []
    return "FAIL" if stale else "PASS", [f"{path} is not what `{command}` writes" for path in stale]


def main():
    parser = argparse.ArgumentParser(usage=__doc__.split("\n\n")[0].removeprefix("usage: "))
    parser.add_argument("--log")
    parser.add_argument("--width", action="store_true")
    parser.add_argument("worktree", type=Path)
    parser.add_argument("rest", nargs="+")
    options = parser.parse_args()
    worktree, commits, gates = options.worktree, options.rest, listed_gates()
    if options.width:
        gates = {"width": gates["width"]}
    elif len(commits) < 3:
        parser.error("name a target directory, a number of jobs and a commit")
    else:
        target, jobs, *commits = commits
        target = Path(target).resolve()
        os.environ |= {"CARGO_TARGET_DIR": str(target), "CARGO_BUILD_JOBS": jobs, "RUST_TEST_THREADS": jobs,
                       "RAYON_NUM_THREADS": jobs}
        records = target / "gates-passed"
        program = git(RULE.parent, "hash-object", "--", __file__, str(RULE)).split()
    say = reporter(options.log)
    fail = 0
    # constraint: a checkout moves what HEAD and a revision relative to it name
    commits = [git(worktree, "rev-parse", "-q", "--verify", f"{commit}^{{commit}}") for commit in commits]
    for commit in commits:
        say(f"== {commit} {git(worktree, 'log', '-1', '--format=%s', commit)}")
        if not options.width:
            refuse_changes(worktree)
            trees = git(worktree, "log", "-2", "--first-parent", "--format=%T", commit).split()
            record = " ".join([*program, *trees])
            if records.exists() and record in records.read_text().splitlines():
                say(f"SKIP {commit}: it passed every gate before, as {records} records")
                continue
            check_out(worktree, commit)
        commit_fails = False
        for name, command in gates.items():
            verdict, details = run_gate(worktree, commit, name, command)
            say(f"{verdict} {name} {commit}")
            for detail in details:
                say(f"   {detail}")
            commit_fails |= verdict == "FAIL"
        if not options.width and not commit_fails:
            with records.open("a") as passed:
                print(record, file=passed)
        fail |= commit_fails
    say(f"== done fail={int(fail)}")
    sys.exit(fail)


if __name__ == "__main__":
    main()
