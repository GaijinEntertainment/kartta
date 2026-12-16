#!/usr/bin/env python3
"""usage: harness proof selftest

Runs `proof substitute` over substitution files in a temporary directory and checks its exit status, its output and
the file it changes. It reads no configured tree and needs no configuration.
"""
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SUBSTITUTE = Path(__file__).resolve().parent / "substitute.py"
SOURCE = "fn a() {}\nfn b() {}\nfn b() {}\n"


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

    def test_apply_then_reverse_restores_the_file(self):
        once = self.sub("once.sub", "fn a() {}")
        done = self.run_substitute(str(self.root), once)
        self.assertEqual((done.returncode, done.stdout), (0, "src/lib.rs\n"), done.stderr)
        self.assertEqual((self.root / "src/lib.rs").read_text(encoding="utf-8"), SOURCE.replace("fn a", "fn x", 1))
        done = self.run_substitute("--reverse", str(self.root), once)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual((self.root / "src/lib.rs").read_text(encoding="utf-8"), SOURCE)


def main():
    if "--help" in sys.argv[1:] or "-h" in sys.argv[1:]:
        print(__doc__)
        sys.exit(0)
    passed = unittest.main(module=__name__, argv=[sys.argv[0], *sys.argv[1:]], exit=False).result.wasSuccessful()
    sys.exit(0 if passed else 1)


if __name__ == "__main__":
    main()
