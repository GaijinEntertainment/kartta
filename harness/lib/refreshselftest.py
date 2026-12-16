#!/usr/bin/env python3
"""usage: harness refresh selftest

Runs `refresh revisions` through the router over a throwaway repository under a temporary directory: a one-commit
shallow clone at a detached HEAD whose tree holds regular files, an executable, a symlink and a submodule. Checks the
chain of revisions it commits, what it draws from, that it leaves the source and the clone's work tree alone, and what
it refuses. It reads no configured tree and needs no configuration.
"""
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HARNESS = Path(__file__).resolve().parent.parent / "harness"
REGULAR = {"a.txt", "b/c.go", "b/d.go", "e.go"}


def git(repo, *args, stdin=None):
    return subprocess.run(["git", "-C", str(repo), "-c", "user.name=selftest", "-c", "user.email=selftest@x", *args],
                          input=stdin, check=True, capture_output=True).stdout


class Revisions(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        held = tempfile.TemporaryDirectory(prefix="refresh-selftest.")
        cls.addClassCleanup(held.cleanup)
        cls.root = Path(held.name)
        origin = cls.root / "origin"
        origin.mkdir()
        git(origin, "init", "-q", "-b", "main")
        for rel in REGULAR:
            (origin / rel).parent.mkdir(parents=True, exist_ok=True)
            (origin / rel).write_bytes(f"package {rel}\n".encode())
        git(origin, "add", "-A")
        git(origin, "update-index", "--chmod=+x", "e.go")
        target = git(origin, "hash-object", "-w", "--stdin", stdin=b"a.txt").strip().decode()
        git(origin, "update-index", "--add", "--cacheinfo", f"120000,{target},link")
        git(origin, "commit", "-q", "-m", "first")
        first = git(origin, "rev-parse", "HEAD").strip().decode()
        git(origin, "update-index", "--add", "--cacheinfo", f"160000,{first},sub")
        git(origin, "commit", "-q", "-m", "second")
        cls.source = cls.root / "source"
        git(cls.root, "clone", "-q", "--depth", "1", f"file://{origin.as_posix()}", str(cls.source))
        git(cls.source, "checkout", "-q", "--detach")
        cls.base = git(cls.source, "rev-parse", "HEAD").strip().decode()

    def revisions(self, name, *args):
        out = self.root / name
        done = subprocess.run([sys.executable, "-I", str(HARNESS), "refresh", "revisions", str(self.source), str(out),
                               *args], capture_output=True, text=True, stdin=subprocess.DEVNULL)
        return out, done

    def changed(self, out, older, newer):
        return set(git(out, "diff", "--name-only", "--no-renames", older, newer).decode().split())

    def test_each_revision_appends_a_line_feed_to_m_files_of_its_parent(self):
        out, done = self.revisions("chain", "3", "2")
        self.assertEqual(done.returncode, 0, done.stderr)
        lines = [line.split() for line in done.stdout.splitlines()]
        self.assertEqual([tag for tag, _ in lines], ["rev-0", "rev-1", "rev-2", "rev-3"])
        self.assertEqual(lines[0][1], self.base)
        for (older, older_hash), (newer, _) in zip(lines, lines[1:]):
            self.assertEqual(git(out, "rev-parse", f"{newer}^").strip().decode(), older_hash)
            paths = self.changed(out, older, newer)
            self.assertEqual(len(paths), 2)
            self.assertLessEqual(paths, REGULAR)
            for path in paths:
                self.assertEqual(git(out, "show", f"{newer}:{path}"), git(out, "show", f"{older}:{path}") + b"\n")
        self.assertEqual(git(out, "diff", "--summary", "rev-0", "rev-3"), b"")
        self.assertEqual(git(out, "rev-parse", "HEAD").strip().decode(), self.base)
        self.assertEqual(git(out, "status", "--porcelain"), b"")
        self.assertEqual(git(self.source, "rev-parse", "HEAD").strip().decode(), self.base)
        self.assertEqual(git(self.source, "status", "--porcelain"), b"")
        self.assertEqual(git(self.source, "tag"), b"")
        slot = self.root / "slot"
        git(self.root, "clone", "-q", str(out), str(slot))
        git(slot, "checkout", "-q", "rev-2")
        self.assertEqual(git(slot, "rev-parse", "HEAD").strip().decode(), lines[2][1])

    def test_symlinks_and_submodules_are_never_drawn(self):
        out, done = self.revisions("whole", "1", "4")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(self.changed(out, "rev-0", "rev-1"), REGULAR)
        self.assertIn("drawn from 4 regular files; 2 symlinks and submodules set aside", done.stderr)

    def test_pathspecs_restrict_the_draw(self):
        out, done = self.revisions("go", "2", "3", "--", "*.go")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(self.changed(out, "rev-0", "rev-1"), REGULAR - {"a.txt"})
        self.assertEqual(self.changed(out, "rev-1", "rev-2"), REGULAR - {"a.txt"})

    def test_the_same_inputs_give_the_same_hashes_and_the_seed_moves_the_draw(self):
        _, first = self.revisions("same-a", "4", "1", "--seed", "7")
        _, second = self.revisions("same-b", "4", "1", "--seed", "7")
        _, other = self.revisions("other-seed", "4", "1", "--seed", "8")
        for done in first, second, other:
            self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(first.stdout, second.stdout)
        self.assertNotEqual(first.stdout, other.stdout)

    def test_an_m_past_the_draw_is_refused_before_anything_is_written(self):
        out, done = self.revisions("past", "1", "4", "--", "*.go")
        self.assertEqual(done.returncode, 2)
        self.assertIn("past the 3 regular files the draw holds", done.stderr)
        self.assertFalse(out.exists())

    def test_an_existing_out_is_refused(self):
        out = self.root / "existing"
        out.mkdir()
        _, done = self.revisions("existing", "1", "1")
        self.assertEqual(done.returncode, 2)
        self.assertIn("exists", done.stderr)
        self.assertEqual(list(out.iterdir()), [])

    def test_an_out_inside_the_source_is_refused(self):
        out, done = self.revisions("source/inside", "1", "1")
        self.assertEqual(done.returncode, 2)
        self.assertIn("would change it", done.stderr)
        self.assertFalse(out.exists())
        self.assertEqual(git(self.source, "status", "--porcelain"), b"")

    def test_a_count_below_one_is_refused(self):
        out, done = self.revisions("zero", "0", "1")
        self.assertEqual(done.returncode, 2)
        self.assertIn("0 is not a positive count", done.stderr)
        self.assertFalse(out.exists())


def main():
    if "--help" in sys.argv[1:] or "-h" in sys.argv[1:]:
        print(__doc__)
        sys.exit(0)
    passed = unittest.main(module=__name__, argv=[sys.argv[0], *sys.argv[1:]], exit=False).result.wasSuccessful()
    sys.exit(0 if passed else 1)


if __name__ == "__main__":
    main()
