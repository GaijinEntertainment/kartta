#!/usr/bin/env python3
"""usage: harness proof mutate-selftest

Runs `proof mutate` through the router over a throwaway repository that holds one crate without dependencies, and
checks what it reports for each change and that every file holds its first content after a run, a hang and an
interrupt. It builds with the toolchain rust-toolchain.toml pins, and needs no configuration.
"""
import os
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

import mutate

ROUTER = Path(__file__).resolve().parent.parent / "harness"
LIBRARY = """pub fn add(a: u32, b: u32) -> u32 {
    a + b
}

pub fn double(a: u32) -> u32 {
    a * 2
}
"""
CRATE = {
    ".gitattributes": "* text=auto eol=lf\n",
    ".gitignore": "/target\n",
    "rust-toolchain.toml": (ROUTER.parent.parent / "rust-toolchain.toml").read_text(encoding="utf-8"),
    "Cargo.toml": '[package]\nname = "tiny"\nversion = "0.1.0"\nedition = "2024"\n',
    "Cargo.lock": 'version = 4\n\n[[package]]\nname = "tiny"\nversion = "0.1.0"\n',
    "src/lib.rs": LIBRARY,
    "tests/add.rs": "#[test]\nfn adds() {\n    assert_eq!(tiny::add(1, 2), 3);\n}\n",
    "old.txt": "moved\nby\na\npatch\n",
    "hangs_when_mutated.sh": 'grep -q "a - b" src/lib.rs || exit 0\ntouch "$1"\nsleep 60\n',
}


def substitution(find, replace):
    return f"path: src/lib.rs\n--- find\n{find}\n--- replace\n{replace}\n"


CHANGES = {
    "pinned.sub": substitution("    a + b", "    a - b"),
    "survives.sub": substitution("    a * 2", "    a * 3"),
    "stale.sub": substitution("    a / b", "    a - b"),
    "broken.sub": substitution("    a * 2", "    a *"),
    "stale.patch": "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-    a / b\n+    a - b\n",
}


class Mutate(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="mutate-selftest.", ignore_cleanup_errors=True)
        self.addCleanup(held.cleanup)
        self.root = Path(held.name).resolve()
        self.repo = self.root / "repo"
        for directory, files in ((self.repo, CRATE), (self.root, CHANGES)):
            for name, text in files.items():
                (directory / name).parent.mkdir(parents=True, exist_ok=True)
                (directory / name).write_bytes(text.encode())
        self.git("init", "-q")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "tiny")

    def git(self, *args):
        return subprocess.run(["git", "-C", str(self.repo), "-c", "user.name=selftest", "-c", "user.email=selftest@x",
                               *args], check=True, stdout=subprocess.PIPE).stdout

    def start(self, changes, *tests, **settings):
        return subprocess.Popen(
            [sys.executable, str(ROUTER), "proof", "mutate", "--log", str(self.root / "log"), str(self.repo),
             str(self.root / "target"), *changes, "--", *tests],
            cwd=self.root, encoding="utf-8", stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, **settings)

    def mutate(self, changes, *tests, **env):
        child = self.start(changes, *tests, env={**os.environ, **env})
        out, err = child.communicate()
        self.assert_restored()
        self.assertEqual((self.root / "log").read_text(encoding="utf-8"), out)
        return child.returncode, out.splitlines(), err

    def assert_restored(self):
        for name, text in CRATE.items():
            self.assertEqual((self.repo / name).read_bytes(), text.encode(), name)
        self.assertEqual(self.git("status", "--porcelain"), b"")

    def test_each_change_reads_as_the_tests_judge_it(self):
        changes = ["pinned.sub", "survives.sub", "stale.sub", "broken.sub", "survives.sub+pinned.sub"]
        status, lines, err = self.mutate(changes, "-q", "--test", "add")
        self.assertEqual(status, 3, err)
        heads = [line for line in lines if not line.startswith("   ")]
        self.assertRegex(heads[0], r"^STALE stale\.sub .*occur 0 times in src/lib\.rs")
        self.assertRegex(heads[1], "^== testing [0-9a-f]+ tiny$")
        self.assertEqual(heads[2:], [
            "FAILED pinned.sub (pinned) failing=1", "PASSED survives.sub (the tests do not pin it)",
            "BROKEN broken.sub (the run fails with no failing test, so it proves nothing)",
            "FAILED survives.sub+pinned.sub (pinned) failing=1", "== done unpinned=3 hung=0"])
        self.assertIn("   ---- adds stdout ----", lines)

    def test_a_patch_is_taken_back_whole(self):
        self.git("mv", "old.txt", "renamed.txt")
        (self.repo / "added.txt").write_bytes(b"added\n")
        (self.repo / "tests/add.rs").unlink()
        self.git("add", "-A")
        (self.root / "moves.patch").write_bytes(self.git("diff", "--cached", "--no-renames"))
        self.git("reset", "-q", "--hard")
        status, lines, err = self.mutate(["moves.patch"], "sh", "-c", "test -e old.txt")
        self.assertEqual((status, lines[1:]), (0, [
            "FAILED moves.patch (pinned: the script exited 1)", "== done unpinned=0 hung=0"]), err)

    def test_a_patch_that_does_not_apply_stops_no_later_change(self):
        status, lines, err = self.mutate(["stale.patch", "pinned.sub"], "sh", "-c", "! grep -q 'a - b' src/lib.rs")
        self.assertRegex(lines[0], r"^STALE stale\.patch ")
        self.assertEqual((status, lines[2:]), (1, [
            "FAILED pinned.sub (pinned: the script exited 1)", "== done unpinned=1 hung=0"]), err)

    def test_a_tracked_file_left_changed_ends_the_run(self):
        self.git("mv", "old.txt", "renamed.txt")
        (self.root / "rename.patch").write_bytes(self.git("diff", "--cached", "-M"))
        self.git("reset", "-q", "--hard")
        child = self.start(["rename.patch", "pinned.sub"], "sh", "-c", "exit 0")
        out, err = child.communicate()
        self.assertEqual((child.returncode, out), (1, ""), err)
        self.assertIn("is not as it was before rename.patch:\n D old.txt\n", err)

    def test_a_file_that_cannot_be_put_back_ends_the_run(self):
        self.git("rm", "-q", "old.txt")
        (self.repo / "old.txt").mkdir()
        (self.repo / "old.txt/inner.txt").write_bytes(b"a directory in place of the file\n")
        self.git("add", "-A")
        (self.root / "directory.patch").write_bytes(self.git("diff", "--cached"))
        self.git("reset", "-q", "--hard")
        child = self.start(["directory.patch", "pinned.sub"], "sh", "-c", "exit 0")
        out, err = child.communicate()
        self.assertEqual((child.returncode, out), (1, ""), err)
        self.assertIn(f"cannot put {self.repo / 'old.txt'} back: ", err)

    def test_only_a_line_of_a_test_runner_names_a_failed_test(self):
        for line in ("---- walk::tests::reads stdout ----", "---- src/lib.rs - add (line 5) stdout ----",
                     "--- FAIL: TestRound (0.01s)", "    --- FAIL: TestRound/a_case (0.00s)",
                     " FAIL  test/wire.test.ts > reads a file", " FAIL  test/wire.test.ts [ test/wire.test.ts ]",
                     "\x1b[41m\x1b[1m FAIL \x1b[22m\x1b[49m test/wire.test.ts\x1b[2m > \x1b[22mreads"):
            self.assertEqual(mutate.judge(1, [line], False, 1)[0], "FAILED", line)
        for line in ("---- build output ----", "---- ", "--- FAIL", "FAIL\tkartta [build failed]",
                     "  × Unexpected token"):
            self.assertEqual(mutate.judge(1, [line], False, 1)[0], "BROKEN", line)

    def test_a_hang_is_stopped_at_the_limit(self):
        started = time.monotonic()
        status, lines, err = self.mutate(["pinned.sub"], "sh", "hangs_when_mutated.sh", "../ran", MUTATE_TIMEOUT="3")
        self.assertLess(time.monotonic() - started, 30)
        self.assertEqual((status, lines[-1]), (1, "== done unpinned=0 hung=1"), err)
        self.assertTrue(lines[-2].startswith("HUNG pinned.sub "))

    def test_an_interrupt_puts_the_file_back(self):
        on_windows = os.name == "nt"
        child = self.start(["pinned.sub"], "sh", "hangs_when_mutated.sh", "../ran",
                           creationflags=subprocess.CREATE_NEW_PROCESS_GROUP if on_windows else 0)
        self.addCleanup(child.kill)
        deadline = time.monotonic() + 30
        while not (self.root / "ran").exists():
            self.assertIsNone(child.poll())
            self.assertLess(time.monotonic(), deadline)
            time.sleep(0.05)
        self.assertNotEqual((self.repo / "src/lib.rs").read_bytes(), LIBRARY.encode())
        child.send_signal(signal.CTRL_BREAK_EVENT if on_windows else signal.SIGTERM)
        out, err = child.communicate(timeout=30)
        self.assertEqual(child.returncode, 128 + (signal.SIGBREAK if on_windows else signal.SIGTERM), out + err)
        self.assert_restored()


def main():
    if "--help" in sys.argv[1:] or "-h" in sys.argv[1:]:
        print(__doc__)
        sys.exit(0)
    passed = unittest.main(module=__name__, argv=[sys.argv[0], *sys.argv[1:]], exit=False).result.wasSuccessful()
    sys.exit(0 if passed else 1)


if __name__ == "__main__":
    main()
