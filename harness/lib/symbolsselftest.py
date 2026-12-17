#!/usr/bin/env python3
"""usage: harness symbols selftest

Runs `symbols rewritten` over a throwaway tree with a stand-in for the `extract` bin, and checks which copy of each file
the bin reads, in which order and batches, and that a substitution that does not apply runs nothing. Runs
`symbols rowdiff` over two fixture outputs of `extract --rows` and checks its counts, its receiver bytes and its sample.
It reads no configured tree and needs no configuration.
"""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import rewritten  # noqa: E402 -- a sibling script, imported by path

ROUTER = Path(__file__).resolve().parent.parent / "harness"

STAND_IN = """import os, sys
rows = sys.argv[1:2] == ["--rows"]
files = sys.argv[1 + rows:]
print("batch", len(files), rows, os.getcwd())
for path in files:
    with open(path, encoding="utf-8", newline="") as source:
        print(path, repr(source.read()))
"""


class Rewritten(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="symbols-selftest.")
        self.addCleanup(held.cleanup)
        self.root = Path(held.name) / "tree"
        self.files = {"a/x.rs": "fn a() {}\nfn b() {}\n", "b/y.rs": "fn y() {}\n", "z.rs": "fn z() {}\n",
                      "notes.md": "text\n"}
        for path, text in self.files.items():
            (self.root / path).parent.mkdir(parents=True, exist_ok=True)
            (self.root / path).write_text(text, encoding="utf-8", newline="")
        self.stand_in = Path(held.name) / "stand_in.py"
        self.stand_in.write_text(STAND_IN, encoding="utf-8")
        self.out = Path(held.name) / "out"

    def sub(self, name, path, find, replace):
        sub = self.root.parent / name
        sub.write_text(f"path: {path}\n--- find\n{find}\n--- replace\n{replace}\n", encoding="utf-8")
        return sub

    def run_rewritten(self, files, globs, subs, rows=True):
        command = [sys.executable, "-I", str(self.stand_in), *(["--rows"] if rows else [])]
        counts = rewritten.run(command, self.root, files, globs, subs, self.out)
        return counts, self.out.read_text(encoding="utf-8").splitlines()

    def assert_tree_unchanged(self):
        held = sorted(path.relative_to(self.root).as_posix() for path in self.root.rglob("*") if path.is_file())
        self.assertEqual(held, sorted(self.files))
        for path, text in self.files.items():
            self.assertEqual((self.root / path).read_bytes(), text.encode("utf-8"))

    def test_reads_each_rewritten_file_from_its_copy_and_every_other_in_place(self):
        first = self.sub("first.sub", "a/x.rs", "fn a() {}", "fn a2() {}")
        second = self.sub("second.sub", "./a/x.rs", "fn a2() {}\nfn b() {}", "fn a3() {}\nfn b2() {}")
        counts, lines = self.run_rewritten(["b/y.rs"], ["*.rs"], [first, second])
        self.assertEqual(counts, (3, 1))
        copied, in_place = lines[0].split(" ", 3), lines[2].split(" ", 3)
        self.assertEqual(copied[:3], ["batch", "1", "True"])
        self.assertEqual(in_place[:3], ["batch", "2", "True"])
        self.assertEqual(Path(in_place[3]).resolve(), self.root.resolve())
        self.assertNotEqual(Path(copied[3]).resolve(), self.root.resolve())
        self.assertFalse(Path(copied[3]).exists(), "the scratch copy outlives the run")
        self.assertEqual([lines[1], *lines[3:]], [
            "a/x.rs 'fn a3() {}\\nfn b2() {}\\n'",
            "b/y.rs 'fn y() {}\\n'",
            "z.rs 'fn z() {}\\n'",
        ])
        self.assert_tree_unchanged()

    def test_runs_the_bin_on_batches_in_path_order(self):
        self.addCleanup(setattr, rewritten, "BATCH", rewritten.BATCH)
        rewritten.BATCH = 2
        counts, lines = self.run_rewritten(["z.rs", "notes.md", "b/y.rs", "a/x.rs"], [], [], rows=False)
        self.assertEqual(counts, (4, 0))
        self.assertEqual([line.split(" ")[:3] for line in lines if line.startswith("batch ")],
                         [["batch", "2", "False"], ["batch", "2", "False"]])
        self.assertEqual([line.split(" ")[0] for line in lines if not line.startswith("batch ")],
                         ["a/x.rs", "b/y.rs", "notes.md", "z.rs"])

    def test_a_substitution_that_does_not_apply_runs_nothing(self):
        nowhere = self.sub("nowhere.sub", "a/x.rs", "fn c() {}", "fn d() {}")
        with self.assertRaises(SystemExit) as stopped:
            self.run_rewritten(["z.rs"], [], [nowhere])
        self.assertEqual(stopped.exception.code, 2)
        self.assertFalse(self.out.exists(), "the bin ran")
        self.assert_tree_unchanged()

    def test_a_path_that_is_no_file_of_the_tree_runs_nothing(self):
        (self.root.parent / "outside.rs").write_text("fn o() {}\n", encoding="utf-8")
        escaping = self.sub("escaping.sub", "../outside.rs", "fn o() {}", "fn p() {}")
        round_trip = self.sub("round_trip.sub", "../tree/z.rs", "fn z() {}", "fn q() {}")
        for files, subs in ((["z.rs", "gone.rs"], []), (["z.rs", "../outside.rs"], []), (["z.rs"], [escaping]),
                            (["z.rs"], [round_trip])):
            with self.subTest(files=files, subs=subs), self.assertRaises(SystemExit) as stopped:
                self.run_rewritten(files, [], subs)
            self.assertEqual(stopped.exception.code, 2)
            self.assertFalse(self.out.exists(), "the bin ran")
        self.assertEqual((self.root.parent / "outside.rs").read_text(encoding="utf-8"), "fn o() {}\n")
        self.assert_tree_unchanged()

    def test_the_files_substitutions_name_are_the_set_without_other_files(self):
        first = self.sub("first.sub", "a/x.rs", "fn a() {}", "fn a2() {}")
        counts, lines = self.run_rewritten([], [], [first])
        self.assertEqual(counts, (1, 1))
        self.assertEqual(lines[0].split(" ")[:3], ["batch", "1", "True"])
        self.assertEqual(lines[1:], ["a/x.rs 'fn a2() {}\\nfn b() {}\\n'"])

    @unittest.skipIf(os.name == "nt", "the stand-in runs by its shebang line")
    def test_the_command_line_writes_out_and_counts(self):
        bin_path = self.root.parent / "stand_in_bin"
        bin_path.write_text(f"#!{sys.executable}\n{STAND_IN}", encoding="utf-8")
        bin_path.chmod(0o755)
        first = self.sub("first.sub", "a/x.rs", "fn a() {}", "fn a2() {}")
        done = subprocess.run([sys.executable, "-I", str(ROUTER), "symbols", "rewritten", str(bin_path), str(self.root),
                               "--sub", str(first), "b/y.rs", "--rows", "--out", str(self.out)], capture_output=True,
                              text=True, stdin=subprocess.DEVNULL)
        self.assertEqual((done.returncode, done.stdout), (0, f"{self.out}\n"), done.stderr)
        self.assertTrue(done.stderr.endswith("files=2 rewritten=1\n"), done.stderr)
        lines = self.out.read_text(encoding="utf-8").splitlines()
        self.assertEqual([lines[0].split(" ")[:3], lines[2].split(" ")[:3]],
                         [["batch", "1", "True"], ["batch", "1", "True"]])
        self.assertEqual([lines[1], lines[3]], ["a/x.rs 'fn a2() {}\\nfn b() {}\\n'", "b/y.rs 'fn y() {}\\n'"])
        self.assert_tree_unchanged()


BASE_ROWS = [
    "a.rs\tsymbol\tmain\t-\t1\t-\tkind=Function",
    "a.rs\tcall\tf\tpath:T\t3\tmain\tcalls_a_method=true",
    "a.rs\tcall\tg\t-\t4\tmain",
    "a.rs\tcall\th\tpath:Vec\t5\tmain",
    "a.rs\tuse\tx\town\t6\tmain\taccess=Read",
    "a.rs\tcall\tnew\tpath:A\t8\tmain",
    "a.rs\tcall\tnew\tpath:B\t8\tmain",
]
HEAD_ROWS = [
    "a.rs\tsymbol\tmain\t-\t1\t-\tkind=Function",
    "a.rs\tcall\tf\tpath:Thing\t3\tmain\tcalls_a_method=true",
    "a.rs\tcall\tg\t-\t4\tmain\tin_closure=true",
    "a.rs\tcall\tk\tpath:\u00dc\t7\tmain",
    "a.rs\tuse\tx\town\t6\tmain\taccess=Read",
    "a.rs\tcall\tnew\tpath:C\t8\tmain",
    "a.rs\tcall\tnew\tpath:A\t8\tmain",
]


class Rowdiff(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="symbols-selftest.")
        self.addCleanup(held.cleanup)
        self.base, self.head = Path(held.name) / "base.tsv", Path(held.name) / "head.tsv"
        self.base.write_text("".join(f"{row}\n" for row in BASE_ROWS), encoding="utf-8")
        self.head.write_text("".join(f"{row}\n" for row in HEAD_ROWS), encoding="utf-8")

    def run_rowdiff(self, *args):
        done = subprocess.run([sys.executable, "-I", str(ROUTER), "symbols", "rowdiff", str(self.base), str(self.head),
                               *args],
                              capture_output=True, encoding="utf-8", stdin=subprocess.DEVNULL)
        self.assertEqual((done.returncode, done.stderr), (0, ""))
        return done.stdout.splitlines()

    def test_counts_each_kind_and_its_receiver_bytes(self):
        self.assertEqual(self.run_rowdiff(), [
            "call rows=5->5 added=1 removed=1 moved=3 moved_receiver=2 moved_fields=1 receivers=4->4 bytes=6->9 (+3)",
            "symbol rows=1->1 added=0 removed=0 moved=0 moved_receiver=0 moved_fields=0 receivers=0->0 bytes=0->0 (+0)",
            "use rows=1->1 added=0 removed=0 moved=0 moved_receiver=0 moved_fields=0 receivers=1->1 bytes=0->0 (+0)",
        ])

    def test_shows_the_moved_rows_of_one_kind(self):
        moved = [
            "a.rs:3 call f [main] path:T -> path:Thing",
            "a.rs:4 call g [main] - -> - +in_closure=true",
            "a.rs:8 call new [main] path:B -> path:C",
        ]
        self.assertEqual(self.run_rowdiff("--kind", "call", "--show", "moved"), [
            "call rows=5->5 added=1 removed=1 moved=3 moved_receiver=2 moved_fields=1 receivers=4->4 bytes=6->9 (+3)",
            "-- moved: 3 of 3",
            *moved,
        ])
        drawn = self.run_rowdiff("--kind", "call", "--show", "moved", "--sample", "2")[1:]
        self.assertEqual(drawn[0], "-- moved: 2 of 3")
        self.assertEqual(len(drawn), 3)
        self.assertLessEqual(set(drawn[1:]), set(moved))
        self.assertEqual(drawn[1:], sorted(drawn[1:]))

    def test_shows_the_added_and_removed_rows(self):
        self.assertEqual(self.run_rowdiff("--show", "added")[3:],
                         ["-- added: 1 of 1", "a.rs:7 call k [main] path:\u00dc"])
        self.assertEqual(self.run_rowdiff("--show", "removed")[3:],
                         ["-- removed: 1 of 1", "a.rs:5 call h [main] path:Vec"])


if __name__ == "__main__":
    unittest.main()
