#!/usr/bin/env python3
"""usage: harness proof selftest

Runs `proof substitute` over substitution files, and `proof reduce` over fixtures with a stand-in predicate, in a
temporary directory, and checks their exit status, their output and the file they change. It checks that each
substitution file a probe keeps applying, as KEPT names them, applies to this checkout. It reads no configured tree and
needs no configuration.
"""
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SUBSTITUTE = Path(__file__).resolve().parent / "substitute.py"
ROUTER = Path(__file__).resolve().parent.parent / "harness"
SOURCE = "fn a() {}\nfn b() {}\nfn b() {}\n"
CHECKOUT = Path(__file__).resolve().parents[2]
KEPT = ("cpprepair/passes.sub", "cpprepair/example.sub", "cppmarks/marks.sub", "cppmarks/example.sub")


class Substitute(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="substitute-selftest.")
        self.addCleanup(held.cleanup)
        self.root = Path(held.name)
        (self.root / "src").mkdir()
        (self.root / "src/lib.rs").write_text(SOURCE, encoding="utf-8")

    def sub(self, name, find):
        path = self.root / name
        path.write_text(f"path: src/lib.rs\n--- find\n{find}\n--- replace\nfn x() {{}}\n", encoding="utf-8")
        return str(path)

    def run_substitute(self, *args):
        return subprocess.run([sys.executable, "-I", str(SUBSTITUTE), *args], capture_output=True, text=True,
                              stdin=subprocess.DEVNULL)

    def test_check_names_each_file_that_would_not_apply(self):
        once, nowhere, twice = self.sub("once.sub", "fn a() {}"), self.sub("nowhere.sub", "fn c() {}"), \
            self.sub("twice.sub", "fn b() {}")
        malformed = self.root / "malformed.sub"
        malformed.write_text("not a substitution\n", encoding="utf-8")
        missing = str(self.root / "missing.sub")
        elsewhere = self.root / "elsewhere.sub"
        elsewhere.write_text("path: src/gone.rs\n--- find\nfn a() {}\n--- replace\n", encoding="utf-8")
        done = self.run_substitute("--check", str(self.root), once, nowhere, str(malformed), missing, str(elsewhere),
                                   twice)
        self.assertEqual(done.returncode, 2, done.stderr)
        self.assertEqual(done.stdout, "")
        lines = done.stderr.splitlines()
        self.assertEqual([line.split(": ")[0] for line in lines],
                         [nowhere, str(malformed), missing, str(elsewhere), twice])
        self.assertIn("occur 0 times", lines[0])
        self.assertIn("occur 2 times", lines[4])
        self.assertEqual((self.root / "src/lib.rs").read_text(encoding="utf-8"), SOURCE)

    def test_check_passes_when_every_file_would_apply(self):
        first, second = self.sub("first.sub", "fn a() {}"), self.sub("second.sub", "fn a() {}\nfn b() {}")
        done = self.run_substitute("--check", str(self.root), first, second)
        self.assertEqual((done.returncode, done.stdout, done.stderr), (0, "", ""))
        self.assertEqual((self.root / "src/lib.rs").read_text(encoding="utf-8"), SOURCE)

    def test_apply_takes_one_file(self):
        first, second = self.sub("first.sub", "fn a() {}"), self.sub("second.sub", "fn a() {}\nfn b() {}")
        done = self.run_substitute(str(self.root), first, second)
        self.assertEqual(done.returncode, 1)
        self.assertIn("usage:", done.stderr)
        self.assertEqual((self.root / "src/lib.rs").read_text(encoding="utf-8"), SOURCE)

    def test_a_path_out_of_the_worktree_is_refused(self):
        worktree, outside = self.root / "worktree", self.root / "outside.txt"
        (worktree / "a").mkdir(parents=True)
        inside = worktree / "a" / "inside.txt"
        for kept in (outside, inside):
            kept.write_text("keep me\n", encoding="utf-8")
        paths = ["../outside.txt", str(outside), "a/../../outside.txt", "../missing.txt", str(inside)]
        try:
            (worktree / "link").symlink_to(self.root, target_is_directory=True)
            paths.append("link/outside.txt")
        except OSError:
            pass
        subs = []
        for number, path in enumerate(paths):
            sub = self.root / f"escape-{number}.sub"
            replace = "" if number == 1 else "changed\n"
            sub.write_text(f"path: {path}\n--- find\nkeep me\n--- replace\n{replace}", encoding="utf-8")
            subs.append(str(sub))
            for mode in ((), ("--reverse",)):
                done = self.run_substitute(*mode, str(worktree), str(sub))
                self.assertEqual((done.returncode, done.stdout), (2, ""), done.stderr)
                self.assertIn(f"{path} is absolute or leads out of the worktree", done.stderr)
        done = self.run_substitute("--check", str(worktree), *subs)
        self.assertEqual((done.returncode, done.stdout), (2, ""), done.stderr)
        self.assertEqual([line.split(": ")[0] for line in done.stderr.splitlines()], subs)
        self.assertTrue(all(line.endswith(" is absolute or leads out of the worktree")
                            for line in done.stderr.splitlines()), done.stderr)
        for kept in (outside, inside):
            self.assertEqual(kept.read_text(encoding="utf-8"), "keep me\n")

    def test_apply_then_reverse_restores_the_file(self):
        once = self.sub("once.sub", "fn a() {}")
        done = self.run_substitute(str(self.root), once)
        self.assertEqual((done.returncode, done.stdout), (0, "src/lib.rs\n"), done.stderr)
        self.assertEqual((self.root / "src/lib.rs").read_text(encoding="utf-8"), SOURCE.replace("fn a", "fn x", 1))
        done = self.run_substitute("--reverse", str(self.root), once)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual((self.root / "src/lib.rs").read_text(encoding="utf-8"), SOURCE)


class Kept(unittest.TestCase):
    def test_each_kept_probe_substitution_applies_to_this_checkout(self):
        done = subprocess.run([sys.executable, "-I", str(SUBSTITUTE), "--check", str(CHECKOUT),
                               *(str(CHECKOUT / "harness/probes" / name) for name in KEPT)],
                              capture_output=True, text=True, stdin=subprocess.DEVNULL)
        self.assertEqual((done.returncode, done.stderr), (0, ""))


class Reduce(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="reduce-selftest.")
        self.addCleanup(held.cleanup)
        self.root = Path(held.name)
        self.fixture = self.root / "fixture.txt"

    def reduce(self, text, predicate):
        self.fixture.write_bytes(text.encode())
        script = self.root / "predicate.py"
        script.write_text("import sys\ntext = open(sys.argv[1], encoding='utf-8', newline='').read()\n"
                          "print('predicate-out')\nprint('predicate-err', file=sys.stderr)\n"
                          f"sys.exit(0 if {predicate} else 1)\n", encoding="utf-8")
        done = subprocess.run([sys.executable, "-I", str(ROUTER), "proof", "reduce", str(self.fixture), "--",
                               sys.executable, "-I", str(script), str(self.fixture)], capture_output=True, text=True,
                              stdin=subprocess.DEVNULL)
        self.assertNotIn("predicate-", done.stdout + done.stderr)
        return done

    def test_reduce_keeps_only_the_lines_the_predicate_needs(self):
        text = "".join(f"filler {n}\r\n" if n not in (4, 13) else ("open\r\n" if n == 4 else "needle\r\n")
                       for n in range(20))
        done = self.reduce(text, "text.find('open') != -1 and text.find('open') < text.find('needle')")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertRegex(done.stdout, rf"^reduced {re.escape(str(self.fixture))}: 20 -> 2 lines, \d+ runs\n$")
        self.assertEqual(self.fixture.read_bytes(), b"open\r\nneedle\r\n")

    def test_reduce_repeats_single_lines_until_none_can_go(self):
        done = self.reduce("a\nb\nc\n", "'c' in text and ('b' not in text or 'a' in text)")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(self.fixture.read_text(encoding="utf-8"), "c\n")

    def test_reduce_refuses_a_file_the_predicate_fails_on(self):
        done = self.reduce("a\nb\n", "'needle' in text")
        self.assertEqual((done.returncode, done.stdout), (2, ""), done.stderr)
        self.assertIn("fails on the file as it is", done.stderr)
        self.assertEqual(self.fixture.read_text(encoding="utf-8"), "a\nb\n")


def main():
    if "--help" in sys.argv[1:] or "-h" in sys.argv[1:]:
        print(__doc__)
        sys.exit(0)
    passed = unittest.main(module=__name__, argv=[sys.argv[0], *sys.argv[1:]], exit=False).result.wasSuccessful()
    sys.exit(0 if passed else 1)


if __name__ == "__main__":
    main()
