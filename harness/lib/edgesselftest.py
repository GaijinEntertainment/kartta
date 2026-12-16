#!/usr/bin/env python3
"""usage: harness edges selftest

Runs `edges ambiguous` over pairs of `ambiguous` dumps written under a temporary directory, one pair as the bin wrote it
for a Rust fixture before and after a third method joins an ambiguous call, and checks the definitions it counts as
moved, by direction, and those it samples. It runs `edges delta` and `edges edgenorm` over hand-written dumps and
checks the counts, pools, classes and samples they print. It builds and dumps nothing, reads no configured tree and
needs no configuration.
"""
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

READER = Path(__file__).resolve().parent / "ambiguousdiff.py"
SOURCE = """\
pub struct Alpha {
    pub size: usize,
}
pub struct Beta {
    pub size: usize,
}

impl Alpha {
    pub fn go(&self) {}
}

impl Beta {
    pub fn go(&self, step: u8) {}
}

pub fn drive<T>(value: T) {
    value.go();
    let _ = value.size;
}

pub struct Gamma;

impl Gamma {
    pub fn go(&self) {}
}
"""
BASE = (
    "src/lib.rs\tAlpha::go\t9\t1\t1\t0\tcall:src/lib.rs:17\n"
    "src/lib.rs\tBeta::go\t13\t1\t1\t0\tcall:src/lib.rs:17\n"
)
TIP = BASE + "src/lib.rs\tGamma::go\t24\t1\t1\t0\tcall:src/lib.rs:17\n"

DELTA = Path(__file__).resolve().parent / "delta.py"
EDGES_BASE = (
    "a.rs\tmain\t1\tb.rs\thelper\t10\t3\t2\n"
    "a.rs\tmain\t1\tb.rs\thelper\t10\t3\t4\n"
    "a.rs\tmain\t1\tb.rs\told_name\t20\t3\t5\n"
    "a.rs\trun\t30\tb.rs\thelper\t10\t2\t31\n"
    "a.rs\tmain\t1\tc.rs\tgone\t5\t1\t6\n"
    "a.rs\tmain\t1\tc.rs\ttiered\t7\t1\t7\n"
)
EDGES_HEAD = (
    "a.rs\tmain\t1\tb.rs\thelper\t10\t3\t2\n"
    "a.rs\tmain\t1\tb.rs\tnew_name\t20\t3\t5\n"
    "a.rs\tRunner::run\t30\tb.rs\thelper\t10\t2\t31\n"
    "a.rs\tmain\t1\tc.rs\ttiered\t7\t3\t7\n"
    "a.rs\tmain\t1\tc.rs\tfresh\t9\t2\t8\n"
)
SITES_BASE = "a.rs\tmain\t1\tb.rs\tOld\t10\t3\t4\tread\na.rs\tmain\t1\tb.rs\tKeep\t12\t3\t5\tread\n"
SITES_HEAD = "a.rs\tmain\t1\tb.rs\tNew\t10\t3\t4\tread\na.rs\tmain\t1\tb.rs\tKeep\t12\t3\t5\tread\n"
EDGENORM = Path(__file__).resolve().parent / "edgenorm.py"


class Ambiguous(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="edges-selftest.")
        self.addCleanup(held.cleanup)
        self.root = Path(held.name)
        self.write("tree/src/lib.rs", SOURCE)

    def write(self, rel, text):
        path = self.root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return str(path)

    def compare(self, base, tip, *args):
        done = subprocess.run([sys.executable, str(READER), self.write("base.tsv", base), self.write("tip.tsv", tip),
                               *args], capture_output=True, text=True, encoding="utf-8")
        self.assertEqual(done.returncode, 0, done.stderr)
        return done.stdout.splitlines()

    def test_the_one_definition_whose_count_moved_is_named_alone(self):
        lines = self.compare(BASE, TIP, "--sample", "30", "--root", str(self.root / "tree"))
        self.assertEqual(lines[0], "definitions base=2 tip=3 moved=1 up=0 down=0 from_0=1 to_0=0")
        self.assertEqual(lines[3:], [
            "sampled 1 of 1 moved, seed 203",
            "from_0 src/lib.rs:24 Gamma::go ambiguous 0->1 calls 0->1 uses 0->0",
            "    | pub fn go(&self) {}",
            "  + call src/lib.rs:17 | value.go();",
        ])

    def test_an_unchanged_pair_reports_no_move(self):
        lines = self.compare(TIP, TIP, "--sample", "30")
        self.assertEqual(lines, [
            "definitions base=3 tip=3 moved=0 up=0 down=0 from_0=0 to_0=0",
            "base ambiguous=3 calls=3 uses=0",
            "tip ambiguous=3 calls=3 uses=0",
        ])

    def test_each_direction_is_counted_and_sampled(self):
        base = ("a.py\tup\t1\t1\t1\t0\tcall:a.py:9\n"
                "a.py\tdown\t2\t3\t1\t2\tcall:a.py:9\tread:a.py:10\twrite:a.py:11\n"
                "a.py\tgone\t3\t2\t0\t2\tread:a.py:10\twrite:a.py:11\n"
                "a.py\tkept\t4\t5\t5\t0\tcall:a.py:9\n")
        tip = ("a.py\tup\t1\t2\t2\t0\tcall:a.py:9\tcall:a.py:12\n"
               "a.py\tdown\t2\t1\t1\t0\tcall:a.py:9\n"
               "a.py\tnew\t5\t1\t0\t1\tupdate:a.py:13\n"
               "a.py\tkept\t4\t5\t5\t0\tcall:a.py:9\n")
        lines = self.compare(base, tip, "--sample", "30")
        self.assertEqual(lines[:3], [
            "definitions base=4 tip=4 moved=4 up=1 down=1 from_0=1 to_0=1",
            "base ambiguous=11 calls=7 uses=4",
            "tip ambiguous=9 calls=8 uses=1",
        ])
        self.assertEqual(lines[4:], [
            "down a.py:2 down ambiguous 3->1 calls 1->1 uses 2->0",
            "  - read a.py:10",
            "  - write a.py:11",
            "to_0 a.py:3 gone ambiguous 2->0 calls 0->0 uses 2->0",
            "  - read a.py:10",
            "  - write a.py:11",
            "from_0 a.py:5 new ambiguous 0->1 calls 0->0 uses 0->1",
            "  + update a.py:13",
            "up a.py:1 up ambiguous 1->2 calls 1->2 uses 0->0",
            "  + call a.py:12",
        ])
        drawn = self.compare(base, tip, "--sample", "1", "--seed", "1")
        self.assertEqual(drawn[3], "sampled 1 of 4 moved, seed 1")
        rows = [line for line in drawn[4:] if not line.startswith(" ")]
        self.assertEqual(len(rows), 1)
        self.assertIn(rows[0].split()[2], {"up", "down", "gone", "new"})

    def test_root_reads_an_escaped_path(self):
        self.write("tree/d\\e.py", "def f():\n    g()\n")
        lines = self.compare("", "d\\\\e.py\tf\t1\t1\t1\t0\tcall:d\\\\e.py:2\n", "--sample", "1", "--root",
                             str(self.root / "tree"))
        self.assertEqual(lines[-3:], [
            "from_0 d\\\\e.py:1 f ambiguous 0->1 calls 0->1 uses 0->0",
            "    | def f():",
            "  + call d\\\\e.py:2 | g()",
        ])

    def test_a_site_splits_at_its_first_and_last_colon(self):
        lines = self.compare("", "d:x/a.rs\tf\\tg\t1\t1\t0\t1\tread:d:x/a.rs:7\n", "--sample", "1")
        self.assertEqual(lines[-2:], [
            "from_0 d:x/a.rs:1 f\\tg ambiguous 0->1 calls 0->0 uses 0->1",
            "  + read d:x/a.rs:7",
        ])


class Delta(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="edges-selftest.")
        self.addCleanup(held.cleanup)
        self.root = Path(held.name)

    def compare(self, script, *args, base=EDGES_BASE, head=EDGES_HEAD):
        paths = []
        for name, text in (("base.tsv", base), ("head.tsv", head)):
            path = self.root / name
            path.write_text(text, encoding="utf-8")
            paths.append(str(path))
        done = subprocess.run([sys.executable, str(script), *paths, *args], capture_output=True, text=True,
                              encoding="utf-8")
        self.assertEqual(done.returncode, 0, done.stderr)
        return done.stdout.splitlines()

    def test_an_all_removed_delta_says_its_added_sample_is_empty(self):
        self.assertEqual(self.compare(DELTA, "--sample", "2", head="")[-1], "added sample: 0 of 0 pairs")

    def test_a_sample_names_its_pool_and_size(self):
        self.assertIn("removed sample: 1 of 3 pairs", self.compare(DELTA, "--show", "removed", "--sample", "1"))

    def test_an_empty_pool_says_so(self):
        lines = self.compare(DELTA, "--show", "moved", "--tier", "1", "--sample", "5")
        self.assertEqual(lines[-1], "moved sample: 0 of 0 pairs at tier 1")

    def headers(self, *args):
        return [line for line in self.compare(DELTA, *args, "--sample", "5") if " sample: " in line]

    def test_show_takes_a_list_or_all(self):
        self.assertEqual(self.headers("--show", "removed,moved"),
                         ["removed sample: 3 of 3 pairs", "moved sample: 1 of 1 pairs"])
        self.assertEqual(self.headers("--show", "all"), [
            "added sample: 3 of 3 pairs",
            "removed sample: 3 of 3 pairs",
            "moved sample: 1 of 1 pairs",
            "renamed sample: 2 of 2 pairs",
        ])

    def test_each_pool_draws_as_it_does_alone(self):
        alone = self.compare(DELTA, "--show", "removed", "--sample", "2")
        listed = self.compare(DELTA, "--show", "added,removed", "--sample", "2")
        header = "removed sample: 2 of 3 pairs"
        self.assertEqual(listed[listed.index(header):], alone[alone.index(header):])

    def test_rows_are_counted_beside_pairs(self):
        self.assertEqual(self.compare(DELTA)[0], "pairs base=5 head=5 added=3 removed=3 moved=1; "
                         "rows (pair and line) base=6 head=5 added=3 removed=4")
        self.assertEqual(self.compare(DELTA, base=SITES_BASE, head=SITES_HEAD)[0], "pairs base=2 head=2 added=1 "
                         "removed=1 moved=0; rows (pair and line) base=2 head=2 added=1 removed=1")

    def test_renames_are_counted_by_kind(self):
        self.assertEqual(self.compare(DELTA)[6], "removed pairs whose caller or target kept its file and definition "
                         "line under another name (renamed): 2 (caller 1, target 1, both 0)")

    def test_a_renamed_pair_shows_the_pair_it_replaces(self):
        self.assertEqual(self.compare(DELTA, "--show", "renamed", "--sample", "5")[-3:], [
            "renamed sample: 2 of 2 pairs",
            "  2 a.rs:31 Runner::run -> helper @ b.rs:10  was:   2 a.rs:31 run -> helper @ b.rs:10",
            "  3 a.rs:5 main -> new_name @ b.rs:20  was:   3 a.rs:5 main -> old_name @ b.rs:20",
        ])
        lines = self.compare(DELTA, "--show", "renamed", "--sample", "5", base=SITES_BASE, head=SITES_HEAD)
        self.assertEqual(lines[-1], "  3 a.rs:4 main -> read New @ b.rs:10  was:   3 a.rs:4 main -> read Old @ b.rs:10")

    def test_a_renamed_pair_prints_at_the_line_it_shares(self):
        base = "a.rs\tmain\t1\tb.rs\tOld\t10\t3\t4\na.rs\tmain\t1\tb.rs\tOld\t10\t3\t7\n"
        head = "a.rs\tmain\t1\tb.rs\tNew\t10\t3\t4\na.rs\tmain\t1\tb.rs\tNew\t10\t3\t9\n"
        lines = self.compare(DELTA, "--show", "renamed", "--sample", "5", base=base, head=head)
        self.assertEqual(lines[-1], "  3 a.rs:4 main -> New @ b.rs:10  was:   3 a.rs:4 main -> Old @ b.rs:10")

    def test_edgenorm_sets_a_renamed_callee_aside(self):
        lines = self.compare(EDGENORM)
        for line in ("rebound: 0", "caller-renamed: 1", "callee-renamed: 1"):
            self.assertIn(line, lines)

    def test_edgenorm_reads_a_callee_moved_to_another_place_as_rebound(self):
        base = "a.rs\tmain\t1\tb.rs\tbefore\t20\t3\t5\na.rs\tmain\t1\tb.rs\tstays\t30\t3\t6\n"
        head = "a.rs\tmain\t1\tb.rs\tafter\t40\t3\t5\na.rs\tmain\t1\tc.rs\tmoved\t30\t3\t6\n"
        lines = self.compare(EDGENORM, base=base, head=head)
        for line in ("rebound: 2", "callee-renamed: 0"):
            self.assertIn(line, lines)


if __name__ == "__main__":
    unittest.main()
