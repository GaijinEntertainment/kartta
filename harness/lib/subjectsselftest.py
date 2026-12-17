#!/usr/bin/env python3
"""usage: harness search selftest

Runs `search subjects` over a throwaway repository under a temporary directory, with a configuration naming it as a
tree: which commits it picks, newest first, with their questions and changed files, and why it leaves each other one
out. It needs no configured tree and no network.
"""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

LIB = Path(__file__).resolve().parent

# Each commit, oldest first: its subject, then each file it writes (text) or deletes (None).
HISTORY = [
    ("[core] start", {"src/a.rs": "a", "src/b.rs": "b", "src/c.rs": "c", "README.md": "r"}),
    ("[core] Fix the parser", {"src/a.rs": "a2", "src/new.rs": "n", "tests/t.rs": "t", "src/tests.rs": "t",
                               "README.md": "r2"}),
    ("[adr] record the parser", {"src/a.rs": "a3"}),
    ("ci: run the parser", {"src/b.rs": "b2"}),
    ("fix(parser): handle a lone brace", {"src/b.rs": "b3", "src/c.rs": None}),
    ("Touch every file", {f"src/d{n}.rs": "d2" for n in range(7)}),
    ("Reword the readme", {"README.md": "r3"}),
    ("Make z faster: really", {"other/x.rs": "x"}),
    ("[core] Use the name", {"src/a.rs": "a4", "lib/x.go": "package x"}),
]


def commit_history(repo, history):
    repo.mkdir()
    git(repo, "init", "-q", "-b", "main")
    for when, (subject, files) in enumerate(history):
        for rel, text in files.items():
            path = repo / rel
            if text is None:
                path.unlink()
            else:
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(text + "\n")
        git(repo, "add", "-A")
        git(repo, "commit", "-q", "-m", subject, when=when)


def git(repo, *args, when=0):
    stamp = f"2026-01-01T00:{when:02d}:00Z"
    return subprocess.run(["git", "-C", str(repo), "-c", "user.name=selftest", "-c", "user.email=selftest@x", *args],
                          check=True, capture_output=True, text=True,
                          env=dict(os.environ, GIT_AUTHOR_DATE=stamp, GIT_COMMITTER_DATE=stamp)).stdout


def configure(root, *trees):
    config = root / "config.toml"
    config.write_text(f'[kartta]\ncheckout = "{root.as_posix()}"\n[paths]\ncache = "{root.as_posix()}/cache"\n'
                      + "".join(f'[[trees]]\nname = "{tree.name}"\npath = "{tree.as_posix()}"\n'
                                f'languages = ["rust"]\nprivate = false\n' for tree in trees))
    return config


def subjects(config, tree, *args):
    return subprocess.run([sys.executable, str(LIB / "subjects.py"), tree, *args], capture_output=True, text=True,
                          stdin=subprocess.DEVNULL, env=dict(os.environ, HARNESS_CONFIG=str(config)))


class Subjects(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        held = tempfile.TemporaryDirectory(prefix="subjects-selftest.", ignore_cleanup_errors=True)
        cls.addClassCleanup(held.cleanup)
        root = Path(held.name).resolve()
        cls.repo = repo = root / "tree"
        commit_history(repo, HISTORY)
        git(repo, "checkout", "-q", "-b", "side", "HEAD~1")
        git(repo, "commit", "-q", "--allow-empty", "-m", "an empty side commit", when=len(HISTORY))
        (repo / "src" / "b.rs").write_text("side\n")
        git(repo, "commit", "-q", "-am", "Change b on the side", when=len(HISTORY) + 1)
        git(repo, "checkout", "-q", "main")
        git(repo, "merge", "-q", "--no-ff", "-m", "Merge the side", "side", when=len(HISTORY) + 2)
        cls.config = configure(root, repo)

    def subjects(self, *args):
        return subjects(self.config, "tree", *args)

    def picked(self, *args):
        """The questions picked, newest first, each with its files, and the closing line."""
        done = self.subjects(*args)
        self.assertEqual(done.returncode, 0, done.stderr)
        *rows, closing = done.stdout.splitlines()
        picked = []
        for row in rows:
            if row.startswith("  "):
                picked[-1][1].append(row.strip())
            else:
                commit, _, asked = row.partition(" ")
                self.assertEqual(len(commit), 12, row)
                subject = subprocess.run(["git", "-C", str(self.repo), "log", "-1", "--format=%s", commit],
                                         capture_output=True, text=True, check=True).stdout.strip()
                self.assertTrue(subject.endswith(asked), (row, subject))
                picked.append((asked, []))
        return [(asked, tuple(files)) for asked, files in picked], closing

    def test_picks_each_commit_its_scope_and_file_count_let_through(self):
        picked, closing = self.picked()
        self.assertEqual(picked, [
            ("Change b on the side", ("src/b.rs",)),
            ("Use the name", ("src/a.rs",)),
            ("Make z faster: really", ("other/x.rs",)),
            ("handle a lone brace", ("src/b.rs", "src/c.rs")),
            ("Fix the parser", ("src/a.rs", "src/new.rs")),
        ])
        self.assertEqual(closing, "5 commits picked of 11 scanned in HEAD: 2 by scope, 3 outside 1-6 source files and "
                                  "1 with no parent left out")

    def test_stops_at_the_count(self):
        picked, closing = self.picked("--count", "2")
        self.assertEqual([asked for asked, _ in picked], ["Change b on the side", "Use the name"])
        self.assertEqual(closing, "2 commits picked of 3 scanned in HEAD: 0 by scope, 1 outside 1-6 source files and "
                                  "0 with no parent left out")

    def test_the_path_the_language_and_the_range_narrow_the_walk(self):
        picked, _ = self.picked("--path", "src/", "--range", "main~1")
        self.assertEqual([asked for asked, _ in picked], ["Use the name", "handle a lone brace", "Fix the parser"])
        picked, _ = self.picked("--language", "go")
        self.assertEqual(picked, [("Use the name", ("lib/x.go",))])

    def test_the_skipped_scopes_and_the_file_bounds_are_options(self):
        picked, closing = self.picked("--skip-scopes", "", "--files", "1-7", "--range", "main~1")
        self.assertIn(("record the parser", ("src/a.rs",)), picked)
        self.assertIn(("run the parser", ("src/b.rs",)), picked)
        self.assertIn(("Touch every file", tuple(f"src/d{n}.rs" for n in range(7))), picked)
        self.assertIn(" 0 by scope, ", closing)

    def test_a_range_git_cannot_walk_stops_the_command(self):
        done = self.subjects("--range", "no-such-revision")
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("git log no-such-revision failed", done.stderr)

    def test_an_unknown_language_stops_the_command(self):
        done = self.subjects("--language", "klingon")
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("no language klingon", done.stderr)


def main():
    if "--help" in sys.argv[1:] or "-h" in sys.argv[1:]:
        print(__doc__)
        sys.exit(0)
    passed = unittest.main(module=__name__, argv=[sys.argv[0], *sys.argv[1:]], exit=False).result.wasSuccessful()
    sys.exit(0 if passed else 1)


if __name__ == "__main__":
    main()
