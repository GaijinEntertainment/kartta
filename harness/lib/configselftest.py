#!/usr/bin/env python3
"""usage: harness config selftest

Checks which configuration file the harness reads, over a throwaway repository and a linked worktree of it under a
temporary directory: the file HARNESS_CONFIG names, else the harness's own `config.toml`, else, in a linked worktree,
the main checkout's, and a bare repository's worktree its own. It needs no configuration.

For presets it runs `config tree` and `config check` through the router over configurations written to a temporary
directory: a preset prints each of its trees' field in its order, `check` lists it, a configuration without presets
reads as before, and a preset that names no configured tree, names one twice or has a tree's name stops the command.
"""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harnesscfg  # noqa: E402

ROUTER = Path(__file__).resolve().parent.parent / "harness"
CONFIG = """[kartta]
checkout = "{root}/kartta"
github = "owner/kartta"

[paths]
cache = "{root}/cache"
work = "{root}/work"
""" + "".join(f"""
[[trees]]
name = "{name}"
path = "{{root}}/{name}"
rev = "{name}-rev"
languages = ["rust"]
private = false
""" for name in ("alpha", "beta", "gamma"))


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


class Presets(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="config-selftest.")
        self.addCleanup(held.cleanup)
        self.root = Path(held.name).resolve()

    def config(self, *args, presets=None, top=""):
        path = self.root / "config.toml"
        table = "" if presets is None else "\n[presets]\n" + presets
        path.write_text(top + CONFIG.replace("{root}", self.root.as_posix()) + table, encoding="utf-8")
        return subprocess.run([sys.executable, "-I", str(ROUTER), "config", *args], capture_output=True, text=True,
                              stdin=subprocess.DEVNULL, env=dict(os.environ, HARNESS_CONFIG=str(path)))

    def test_a_preset_prints_each_trees_field_in_its_order(self):
        presets = 'pair = ["gamma", "alpha"]\n'
        paths = self.config("tree", "pair", presets=presets)
        self.assertEqual(paths.returncode, 0, paths.stderr)
        self.assertEqual([Path(line) for line in paths.stdout.splitlines()], [self.root / "gamma", self.root / "alpha"])
        revs = self.config("tree", "pair", "rev", presets=presets)
        self.assertEqual((revs.returncode, revs.stdout), (0, "gamma-rev\nalpha-rev\n"), revs.stderr)
        languages = self.config("tree", "pair", "languages", presets=presets)
        self.assertEqual((languages.returncode, languages.stdout), (0, "rust\nrust\n"), languages.stderr)

    def test_a_tree_name_prints_that_tree_alone(self):
        done = self.config("tree", "beta", "rev", presets='pair = ["gamma", "alpha"]\n')
        self.assertEqual((done.returncode, done.stdout), (0, "beta-rev\n"), done.stderr)

    def test_a_configuration_without_presets_reads_as_before(self):
        tree = self.config("tree", "beta", "rev")
        self.assertEqual((tree.returncode, tree.stdout), (0, "beta-rev\n"), tree.stderr)
        check = self.config("check")
        self.assertEqual(check.returncode, 0, check.stderr)
        self.assertFalse([line for line in check.stdout.splitlines() if line.startswith("preset ")])

    def test_check_lists_each_preset(self):
        done = self.config("check", presets='pair = ["gamma", "alpha"]\nall = ["alpha", "beta", "gamma"]\n')
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual([line for line in done.stdout.splitlines() if line.startswith("preset ")],
                         ["preset pair: gamma,alpha", "preset all: alpha,beta,gamma"])

    def test_a_preset_naming_no_tree_stops(self):
        for action in (["check"], ["tree", "alpha"]):
            done = self.config(*action, presets='pair = ["gamma", "delta", "omega"]\n')
            self.assertNotEqual(done.returncode, 0)
            self.assertIn("preset `pair` names no tree delta, omega", done.stderr)

    def test_a_preset_naming_a_tree_twice_stops(self):
        done = self.config("tree", "pair", presets='pair = ["gamma", "alpha", "gamma"]\n')
        self.assertNotEqual(done.returncode, 0)
        self.assertEqual(done.stdout, "")
        self.assertIn("preset `pair` names gamma more than once", done.stderr)

    def test_a_preset_with_a_trees_name_stops(self):
        done = self.config("tree", "alpha", presets='alpha = ["beta"]\n')
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("preset `alpha` has the name of a tree", done.stderr)

    def test_presets_that_are_no_table_stop(self):
        done = self.config("check", top="presets = []\n")
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("`presets` is not a table", done.stderr)

    def test_a_preset_that_is_no_list_of_names_stops(self):
        for value in ("[]", '"alpha"', "[1]"):
            done = self.config("check", presets=f"pair = {value}\n")
            self.assertNotEqual(done.returncode, 0, value)
            self.assertIn("preset `pair` is not a list of tree names", done.stderr)


if __name__ == "__main__":
    unittest.main(argv=[sys.argv[0], "-v"])