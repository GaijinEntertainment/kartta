#!/usr/bin/env python3
"""usage: harness gates selftest

Runs `gates rust` through the router over the commits of a throwaway repository that holds one crate without
dependencies, and checks the lines it prints, the exit status and the records it keeps. It builds with the toolchain
rust-toolchain.toml pins, and needs no configuration.
"""
import os
import shlex
import subprocess
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path

import gates

ROUTER = Path(__file__).resolve().parent.parent / "harness"
TOOLCHAIN = (ROUTER.parent.parent / "rust-toolchain.toml").read_text(encoding="utf-8")
CHANNEL = tomllib.loads(TOOLCHAIN)["toolchain"]["channel"]
CRATE = {
    ".gitattributes": "* text=auto eol=lf\n",
    ".gitignore": "target*\n",
    "rust-toolchain.toml": TOOLCHAIN,
    "Cargo.toml": f'[package]\nname = "tiny"\nversion = "0.1.0"\nedition = "2024"\nrust-version = "{CHANNEL}"\n',
    "Cargo.lock": 'version = 4\n\n[[package]]\nname = "tiny"\nversion = "0.1.0"\n',
    "src/lib.rs": "//! Tiny.\n",
    "tests/a.rs": "#[test]\nfn first() {}\n",
    "tests/b.rs": "#[test]\nfn middle() {}\n",
    "tests/c.rs": "#[test]\nfn last() {}\n",
    "notices/generate.py": "open('notices/all.txt', 'w', newline='').write('generated\\n')\n",
    "notices/all.txt": "generated\n",
}
FAILS_ONCE = """#[test]
fn fails_once() {
    let ran_before = std::path::Path::new("target-fails-once");
    if !ran_before.exists() {
        std::fs::write(ran_before, "").unwrap();
        panic!("first run");
    }
}
"""
ABORTS_LATER = """#[test]
fn fails_once() {
    let ran_before = std::path::Path::new("target-aborts-later");
    if ran_before.exists() {
        std::process::abort();
    }
    std::fs::write(ran_before, "").unwrap();
}
"""
WRAPPER = """import subprocess, sys
with open(sys.argv[1], "a") as log:
    print(*sys.argv[2:], file=log)
sys.exit(subprocess.run(sys.argv[2:]).returncode)
"""


class Gates(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        held = tempfile.TemporaryDirectory(prefix="gates-selftest.", ignore_cleanup_errors=True)
        cls.addClassCleanup(held.cleanup)
        cls.root = Path(held.name).resolve()
        cls.repo, cls.target = cls.root / "repo", cls.root / "target"
        cls.repo.mkdir()
        cls.git("init", "-q", "-b", "main")
        cls.commit("base", CRATE)
        cls.git("checkout", "-q", "--detach")

    @classmethod
    def git(cls, *args):
        return subprocess.run(["git", "-C", str(cls.repo), "-c", "user.name=selftest", "-c", "user.email=selftest@x",
                               *args], check=True, stdout=subprocess.PIPE, encoding="utf-8").stdout.strip()

    @classmethod
    def commit(cls, subject, files):
        for name, text in files.items():
            (cls.repo / name).parent.mkdir(parents=True, exist_ok=True)
            (cls.repo / name).write_text(text, encoding="utf-8", newline="\n")
        cls.git("add", "-A")
        cls.git("commit", "-q", "-m", subject)
        return cls.git("rev-parse", "HEAD")

    def commit_on_base(self, subject, files):
        self.git("checkout", "-q", "--detach", "main")
        return self.commit(subject, files)

    def gate(self, *args, **env):
        done = subprocess.run([sys.executable, str(ROUTER), "gates", "rust", *map(str, args)], encoding="utf-8",
                              env={**os.environ, **env}, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE)
        return done, done.stdout.splitlines()

    def gate_commits(self, *commits, **env):
        return self.gate(self.repo, self.target, 2, *commits, **env)

    def test_the_rule_file_lists_each_gate(self):
        self.assertEqual(list(gates.listed_gates()),
                         ["fmt", "width", "clippy", "msrv", "doc", "test", "deny", "notices"])

    def test_no_gate_writes_the_lock(self):
        for name in ("clippy", "msrv", "doc", "test", "deny"):
            self.assertIn(" --locked ", gates.listed_gates()[name], name)

    def test_a_long_line_fails_the_width_alone(self):
        long_line = "// " + "é" * 118
        commit = self.commit_on_base("long", {
            "go/a.go": f"{long_line}\n", "web/a.ts": f"// {'é' * 117}\n{long_line}\n"})
        named = [f"   go/a.go:1:{long_line}", f"   web/a.ts:2:{long_line}"]
        done, lines = self.gate_commits(commit)
        self.assertEqual(done.returncode, 1, done.stderr)
        skipped = "   the commit changes neither the dependencies nor the toolchain"
        self.assertEqual(lines, [
            f"== {commit} long", f"PASS fmt {commit}", f"FAIL width {commit}", *named,
            f"PASS clippy {commit}", f"PASS msrv {commit}", f"PASS doc {commit}", f"PASS test {commit}",
            "   passed=3 failed=0 suites=5", f"SKIP deny {commit}", skipped, f"SKIP notices {commit}", skipped,
            "== done fail=1"])
        log = self.root / "width.log"
        done, lines = self.gate("--log", log, "--width", self.repo, "main", commit)
        base = self.git("rev-parse", "main")
        self.assertEqual((done.returncode, lines), (1, [
            f"== {base} base", f"PASS width {base}", f"== {commit} long", f"FAIL width {commit}",
            *named, "== done fail=1"]), done.stderr)
        self.assertEqual(log.read_text(encoding="utf-8").splitlines(), lines)

    def test_a_failed_suite_stops_no_other(self):
        commit = self.commit_on_base("broken", {
            "tests/b.rs": "#[test]\nfn middle() {\n    assert_eq!(1, 2, \"why\");\n}\n",
            "tests/d.rs": "#[test]\nfn aborts() {\n    std::process::abort();\n}\n"})
        done, lines = self.gate_commits(commit)
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(lines[6:11], [
            f"FAIL test {commit}", "   passed=2 failed=1 suites=5", "   middle: failed, then did not pass alone",
            "   --test d: ended without a result", f"SKIP deny {commit}"])
        self.assertIn(": why", done.stderr)
        self.assertNotIn("test first ... ok", done.stderr)

    def test_a_test_that_passes_alone_reads_flaky_and_the_commit_is_recorded(self):
        commit = self.commit_on_base("flaky", {"tests/b.rs": FAILS_ONCE})
        wrapper, wrapped = self.root / "wrapper.py", self.root / "wrapped.log"
        wrapper.write_text(WRAPPER, encoding="utf-8")
        words = [Path(sys.executable).as_posix(), wrapper.as_posix(), wrapped.as_posix()]
        done, lines = self.gate_commits(commit, HARNESS_WRAPPER=shlex.join(words))
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(lines[6:9], [
            f"FLAKY test {commit}", "   passed=2 failed=1 suites=5", "   fails_once: failed, then passed alone"])
        self.assertEqual([line.split()[1] for line in wrapped.read_text().splitlines()],
                         ["clippy", f"+{CHANNEL}", "doc", "test", "test"])
        done, lines = self.gate_commits(commit)
        self.assertEqual((done.returncode, len(lines)), (0, 3), done.stderr)
        self.assertRegex(lines[1], f"^SKIP {commit}: it passed every gate before")

    def test_a_relative_revision_keeps_its_commit_after_a_checkout(self):
        parent = self.commit_on_base("parent", {"web/a.ts": f"// {'x' * 118}\n"})
        child = self.commit("child", {"web/b.ts": "//\n"})
        done, lines = self.gate_commits("HEAD~1", "HEAD")
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual([line for line in lines if line.startswith("==") or " width " in line], [
            f"== {parent} parent", f"FAIL width {parent}", f"== {child} child", f"PASS width {child}",
            "== done fail=1"])

    def test_a_repeat_that_ends_early_is_no_flake(self):
        commit = self.commit_on_base("aborts later", {
            "tests/b.rs": FAILS_ONCE.replace("target-fails-once", "target-fails-beside-an-abort"),
            "tests/d.rs": ABORTS_LATER})
        done, lines = self.gate_commits(commit)
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(lines[6:10], [
            f"FAIL test {commit}", "   passed=3 failed=1 suites=6", "   fails_once: failed, then passed alone",
            "   --test d: ended without a result"])

    def test_a_run_of_no_test_fails(self):
        commit = self.commit_on_base("no test", {f"tests/{name}.rs": "//! Empty.\n" for name in "abc"})
        done, lines = self.gate_commits(commit)
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(lines[6:9], [f"FAIL test {commit}", "   passed=0 failed=0 suites=5", "   no test ran"])

    def test_a_worktree_with_changes_is_refused(self):
        (self.repo / "tests/a.rs").write_text("", encoding="utf-8")
        self.addCleanup(self.git, "checkout", "-q", "--", "tests/a.rs")
        done, lines = self.gate_commits("main")
        self.assertEqual((done.returncode, len(lines)), (1, 1), done.stdout)
        self.assertIn("has changes", done.stderr)

    def test_a_notices_generator_that_fails_leaves_no_output(self):
        commit = self.commit_on_base("generator", {
            "notices/generate.py": "open('notices/all.txt', 'w').write('part')\nraise SystemExit(3)\n"})
        done, lines = self.gate_commits(commit)
        self.assertEqual((done.returncode, lines[-2:]), (1, [f"FAIL notices {commit}", "== done fail=1"]), done.stderr)
        self.assertEqual(self.git("status", "--porcelain"), "")

    def test_a_change_to_a_manifest_runs_deny(self):
        commit = self.commit_on_base("manifest", {"Cargo.toml": CRATE["Cargo.toml"] + "\n[dependencies]\n"})
        done, _ = self.gate_commits(commit)
        self.assertRegex(done.stdout, rf"(?m)^(PASS|FAIL) deny {commit}$")

    def test_notices_that_differ_fail_and_are_put_back(self):
        commit = self.commit_on_base("notices", {"notices/all.txt": "edited by hand\n"})
        done, lines = self.gate_commits(commit)
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(lines[-3:-1], [
            f"FAIL notices {commit}", "   notices/all.txt is not what `python notices/generate.py` writes"])
        self.assertEqual(self.git("status", "--porcelain"), "")

    def test_a_worktree_on_a_branch_is_refused(self):
        self.git("checkout", "-q", "main")
        self.addCleanup(self.git, "checkout", "-q", "--detach")
        done, _ = self.gate_commits("main")
        self.assertEqual(done.returncode, 1)
        self.assertIn("is on branch main", done.stderr)


def main():
    if "--help" in sys.argv[1:] or "-h" in sys.argv[1:]:
        print(__doc__)
        sys.exit(0)
    passed = unittest.main(module=__name__, argv=[sys.argv[0], *sys.argv[1:]], exit=False).result.wasSuccessful()
    sys.exit(0 if passed else 1)


if __name__ == "__main__":
    main()
