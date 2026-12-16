#!/usr/bin/env python3
"""usage: harness config selftest

Checks which configuration file the harness reads, over a throwaway repository and a linked worktree of it under a
temporary directory: the file HARNESS_CONFIG names, else the harness's own `config.toml`, else, in a linked worktree,
the main checkout's, and a bare repository's worktree its own. It needs no configuration.
"""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harnesscfg  # noqa: E402


class ConfigPath(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        held = tempfile.TemporaryDirectory(prefix="config-selftest.")
        cls.addClassCleanup(held.cleanup)
        root = Path(held.name).resolve()
        cls.main = root / "kartta"
        (cls.main / "harness").mkdir(parents=True)
        cls.git("init", "-q", "-b", "main")
        cls.git("commit", "-q", "--allow-empty", "-m", "the root")
        cls.worktree = root / "unit-1"
        cls.git("worktree", "add", "-q", "-b", "unit-1", str(cls.worktree))
        (cls.worktree / "harness").mkdir()

    @classmethod
    def git(cls, *args):
        subprocess.run(["git", "-C", str(cls.main), "-c", "user.name=selftest", "-c", "user.email=selftest@x", *args],
                       check=True, capture_output=True)

    def setUp(self):
        self.root, self.named = harnesscfg.ROOT, os.environ.pop("HARNESS_CONFIG", None)
        for checkout in (self.main, self.worktree):
            (checkout / "harness" / "config.toml").unlink(missing_ok=True)

    def tearDown(self):
        harnesscfg.ROOT = self.root
        if self.named is not None:
            os.environ["HARNESS_CONFIG"] = self.named

    def path_in(self, checkout):
        harnesscfg.ROOT = checkout / "harness"
        return harnesscfg.config_path().resolve()

    def test_a_worktree_without_its_own_reads_the_main_checkouts(self):
        (self.main / "harness" / "config.toml").write_text("")
        self.assertEqual(self.path_in(self.worktree), self.main / "harness" / "config.toml")

    def test_a_worktree_with_its_own_reads_it(self):
        for checkout in (self.main, self.worktree):
            (checkout / "harness" / "config.toml").write_text("")
        self.assertEqual(self.path_in(self.worktree), self.worktree / "harness" / "config.toml")

    def test_the_main_checkout_reads_its_own(self):
        (self.main / "harness" / "config.toml").write_text("")
        self.assertEqual(self.path_in(self.main), self.main / "harness" / "config.toml")

    def test_harness_config_names_the_file_wherever_it_runs(self):
        for checkout in (self.main, self.worktree):
            (checkout / "harness" / "config.toml").write_text("")
        os.environ["HARNESS_CONFIG"] = str(self.worktree / "named.toml")
        try:
            self.assertEqual(self.path_in(self.worktree), self.worktree / "named.toml")
        finally:
            del os.environ["HARNESS_CONFIG"]

    def test_with_no_file_anywhere_it_names_the_harnesss_own(self):
        self.assertEqual(self.path_in(self.worktree), self.worktree / "harness" / "config.toml")

    def test_a_worktree_of_a_bare_repository_reads_its_own(self):
        with tempfile.TemporaryDirectory(prefix="config-selftest-bare-repo.") as held:
            root = Path(held).resolve()
            run = ["git", "-c", "user.name=selftest", "-c", "user.email=selftest@x"]
            subprocess.run([*run, "clone", "-q", "--bare", str(self.main), str(root / "repo.git")], check=True)
            subprocess.run([*run, "-C", str(root / "repo.git"), "worktree", "add", "-q", str(root / "main"), "main"],
                           check=True)
            (root / "main" / "harness").mkdir()
            (root / "repo.git" / "harness").mkdir()
            (root / "repo.git" / "harness" / "config.toml").write_text("")
            self.assertEqual(self.path_in(root / "main"), root / "main" / "harness" / "config.toml")

    def test_outside_git_it_names_the_harnesss_own(self):
        with tempfile.TemporaryDirectory(prefix="config-selftest-bare.") as held:
            alone = Path(held).resolve()
            (alone / "harness").mkdir()
            self.assertEqual(self.path_in(alone), alone / "harness" / "config.toml")


if __name__ == "__main__":
    unittest.main(argv=[sys.argv[0], "-v"])
