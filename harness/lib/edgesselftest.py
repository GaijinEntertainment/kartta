#!/usr/bin/env python3
"""usage: harness edges selftest

Runs `edges ambiguous` over pairs of `ambiguous` dumps written under a temporary directory, one pair as the bin wrote it
for a Rust fixture before and after a third method joins an ambiguous call, and checks the definitions it counts as
moved, by direction, and those it samples. It runs `edges delta` and `edges edgenorm` over hand-written dumps and checks
the counts, pools, classes and samples they print. It runs `edges unbound` over pairs of `unbound` lists and `edges`
dumps, and checks the sites it keeps, the moves it counts between reasons, those it samples and the rows it joins to a
miss. It runs `edges calls` over a pair of `calls` dumps and checks the kind each call lands in, the calls one side
alone holds and the samples. It runs `edges pooled` over hand-written dumps of a small tree and checks the added,
removed and moved pairs it counts, those its tier sets, floors, source and declaration filters keep, and the verdicts it
carries from an earlier `pooled` or `delta` sample, and `edges between` over one such dump and checks the pairs its
source and tier filters keep and the rows it cannot read. It runs `edges delta --context` and `edges pooled --context`
over a C# fixture of the field, property, parameter, local and cast receivers ADR 3.242 lists, and over a Rust local
call and a Go method, with a stand-in for the `extract` bin, and checks the receiver, target and owner they print under
each pair, what they say of a file, a call or a definition missing, and the bin's runs. It runs `edges interact` over
four `edges` dumps and checks the pairs one base alone adds.
It runs `edges fields` over a hand-written delta and tree, and checks the keys it tallies
by owner and field, the rows it sets apart and the owners it finds declared twice. It runs `edges reach` over a
hand-written delta, `includes` dump and tree, and checks the class each pair lands in, the unresolved includes it
tallies as reaching a callee and what its sample prints per class.
It checks which lines of hand-written C# the directive reader of `builds.py` selects in a build, and the builds its
project reader finds in throwaway projects, with each symbol's state in them.
It runs `edges builds` over a hand-written delta and a throwaway tree of C# files and projects, and checks the score it
gives each row's call and target lines over the builds of their projects, and what it counts as not followed.
It runs `edges uncalled` over a hand-written `defs` and `edges` dump, and checks the definitions it counts per kind as
called by none but themselves and those it samples.
It runs `edges declsite` and `edges passed` short of their arguments, and checks the usage line and exit status they
give.
It builds and dumps nothing, reads no configured tree and needs no configuration.
"""
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from collections import Counter
from pathlib import Path

import builds

READER = Path(__file__).resolve().parent / "ambiguousdiff.py"
UNBOUND = Path(__file__).resolve().parent / "unbounddiff.py"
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
SITES_BASE = "a.rs\tmain\t1\tb.rs\tOld\t10\t3\t4\tread\tfield\na.rs\tmain\t1\tb.rs\tKeep\t12\t3\t5\tread\tfield\n"
SITES_HEAD = "a.rs\tmain\t1\tb.rs\tNew\t10\t3\t4\tread\tfield\na.rs\tmain\t1\tb.rs\tKeep\t12\t3\t5\tread\tconst\n"
EDGENORM = Path(__file__).resolve().parent / "edgenorm.py"
UNCALLED = Path(__file__).resolve().parent / "uncalled.py"


def kinded(dump, kind):
    """Rows of eight columns as the `edges` bin writes them, with the target's kind last."""
    return "".join(f"{row}\t{kind}\n" for row in dump.splitlines())



POOLED = Path(__file__).resolve().parent / "pooled.py"
TREE = {
    "src/a.rs": "fn main() {\n    std::mem::take(x);\n    helper();\n    Thing::new();\n}\n",
    "src/b.rs": "pub fn helper() {}\nimpl Ext for Foo { fn take() {} }\npub enum Thing { A }\nfn new() {}\n",
    "src/inc.c": '#include "b.h"\n',
    "src/long.rs": "fn f() { " + "x" * 200 + "(); needle(); }\n",
}
POOLED_BASE = (
    "src/a.rs\tmain\t1\tsrc/b.rs\thelper\t1\t95\t3\n"
    "src/a.rs\tmain\t1\tsrc/b.rs\tFoo::take\t2\t85\t2\n"
    "src/a.rs\tmain\t1\tsrc/b.rs\tnew\t4\t90\t4\n"
)
POOLED_HEAD = (
    "src/a.rs\tmain\t1\tsrc/b.rs\thelper\t1\t95\t3\n"
    "src/a.rs\tmain\t1\tsrc/b.rs\tnew\t4\t95\t4\n"
    "src/a.rs\tmain\t1\tsrc/b.rs\tThing\t3\t90\t4\n"
    "src/a.rs\tmain\t1\tsrc/b.rs\tExt::take\t2\t95\t2\n"
)
INCLUDES = "src/inc.c\tincludes\t0\tsrc/b.h\tfile\t0\t0\t0\nsrc/gone.c\tincludes\t0\tsrc/b.h\tfile\t0\t0\t0\n"
VERDICTS = (
    " 85 src/a.rs:4 main -> Thing @ src/b.rs:7  was: nothing at that line => wrong\n"
    "      | Thing::new();\n"
    "[tree]  95 src/a.rs:2 main -> Ext::take @ src/b.rs:2  was: nothing at that line => right\n"
    "[other]  95 src/a.rs:2 main -> Ext::take @ src/b.rs:2  was: nothing at that line => wrong\n"
    " 95 src/a.rs:2 main -> Ext::take @ src/b.rs:2  now: nothing at that line => wrong\n"
)
BETWEEN = Path(__file__).resolve().parent / "between.py"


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

    def test_an_edges_row_keys_without_its_kind(self):
        base, head = kinded(EDGES_BASE, "func"), kinded(EDGES_HEAD, "method")
        self.assertEqual(self.compare(DELTA, base=base, head=head)[0], self.compare(DELTA)[0])

    def test_a_name_reads_back_from_its_escapes_and_prints_on_one_line(self):
        head = ("a.ts\tApp\\\\tests\t1\tb.ts\ttakes\\ta tab\t10\t3\t2\tfunc\n"
                "a.ts\tApp\\\\tests\t1\tb.ts\ttakes\\na line\t20\t3\t4\tfunc\n")
        lines = self.compare(DELTA, "--sample", "5", "--target", "takes\ta", base="", head=head)
        self.assertEqual(lines[-1], "  3 a.ts:2 App\\tests -> takes\\ta tab @ b.ts:10  was: nothing at that line")
        lines = self.compare(DELTA, "--by-caller", "1", "--by-target", "2", "--sample", "5", base="", head=head)
        self.assertIn("       2 App\\tests @ a.ts", lines)
        self.assertIn("       1 takes\\na line @ b.ts", lines)
        self.assertEqual(lines[-1], "  3 a.ts:4 App\\tests -> takes\\na line @ b.ts:20  was: nothing at that line")

    def test_a_sites_dump_without_its_kind_is_refused(self):
        legacy = self.root / "legacy.tsv"
        legacy.write_text("".join(row.rsplit("\t", 1)[0] + "\n" for row in SITES_BASE.splitlines()), encoding="utf-8")
        done = subprocess.run([sys.executable, str(DELTA), str(legacy), str(legacy)], capture_output=True, text=True,
                              encoding="utf-8")
        self.assertEqual(done.returncode, 1)
        self.assertIn("dump it again", done.stderr)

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

    def test_defs_split_the_pairs_moved_to_another_caller_by_its_span(self):
        base = ("a.rs\t\\\\App\\\\run\t30\tb.rs\thelper\t10\t2\t31\na.rs\tinner\t40\tb.rs\thelper\t10\t2\t41\n"
                "a.rs\tleft\t60\tb.rs\thelper\t10\t2\t61\na.rs\tlost\t90\tb.rs\thelper\t10\t2\t91\n")
        head = ("a.rs\tRunner::run\t30\tb.rs\thelper\t10\t2\t31\na.rs\touter\t38\tb.rs\thelper\t10\t2\t41\n"
                "a.rs\tright\t70\tb.rs\thelper\t10\t2\t61\na.rs\tghost\t88\tb.rs\thelper\t10\t2\t91\n")
        defs = []
        for name, text in (("base-defs.tsv", "a.rs\t\\\\App\\\\run\tfunc\t30\t35\na.rs\tinner\tfunc\t40\t42\n"
                                             "a.rs\tleft\tfunc\t60\t62\na.rs\tlost\tfunc\t90\t92\n"),
                           ("head-defs.tsv", "a.rs\tRunner::run\tmethod\t30\t35\na.rs\touter\tfunc\t38\t50\n"
                                             "a.rs\tright\tfunc\t70\t80\n")):
            (self.root / name).write_text(text, encoding="utf-8")
            defs.append(str(self.root / name))
        lines = self.compare(DELTA, "--defs", *defs, base=base, head=head)
        self.assertEqual(lines[5], "removed pairs whose line binds the same target under another caller: 4")
        self.assertEqual(lines[6], "  of those, the new caller's span against the old one's: same 1, enclosing 1, "
                         "elsewhere 1, unknown 1")
        self.assertNotIn("of those", "\n".join(self.compare(DELTA, base=base, head=head)))

    def test_defs_mark_the_pairs_whose_selected_definition_shares_its_line(self):
        base = "a.js\tmain\t1\tb.js\tf\t1\t3\t4\tread\tfunc\na.js\tmain\t1\tb.js\tg\t2\t3\t5\tread\tfunc\n"
        head = "a.js\tmain\t1\tb.js\tg\t2\t3\t5\tread\tfunc\na.js\tmain\t1\tb.js\th\t2\t3\t6\tread\tfunc\n"
        defs = []
        for name, text in (("base-defs.tsv", "b.js\tf\tfunc\t1\t1\nb.js\tf\tfunc\t1\t1\nb.js\tg\tfunc\t2\t2\n"),
                           ("head-defs.tsv", "b.js\tg\tfunc\t2\t2\nb.js\th\tfunc\t2\t2\n")):
            (self.root / name).write_text(text, encoding="utf-8")
            defs.append(str(self.root / name))
        lines = self.compare(DELTA, "--defs", *defs, "--show", "added,removed", "--sample", "5", "--brief",
                             base=base, head=head)
        self.assertIn("pairs whose selected definition shares its file, name and start line with another: added 0, "
                      "removed 1", lines)
        self.assertEqual(lines[-3:], ["  3 a.js:6 main -> read h @ b.js:2", "removed sample: 1 of 1 pairs",
                                      "  3 a.js:4 main -> read f @ b.js:1  [shares its line]"])

    def uncalled(self, *args):
        (self.root / "defs.tsv").write_text(
            "a.rs\tmain\tfunc\t1\t9\na.rs\tnever\tfunc\t20\t25\na.rs\tselfish\tfunc\t30\t35\n"
            "b.rs\thelper\tfunc\t10\t12\nb.rs\t\\\\SHAPE\tmacro\t40\t44\nb.rs\thelper\tfunc\t50\t52\n",
            encoding="utf-8")
        (self.root / "edges.tsv").write_text(
            "a.rs\tmain\t1\tb.rs\thelper\t10\t3\t2\tfunc\na.rs\tselfish\t30\ta.rs\tselfish\t30\t3\t31\tfunc\n"
            "a.rs\tmain\t1\tb.rs\t\\\\SHAPE\t40\t3\t4\n", encoding="utf-8")
        tree = self.root / "tree"
        (tree / "a.rs").parent.mkdir(exist_ok=True)
        (tree / "a.rs").write_text("\n" * 19 + "fn never() {}\n", encoding="utf-8")
        done = subprocess.run([sys.executable, str(UNCALLED), str(self.root / "defs.tsv"), str(self.root / "edges.tsv"),
                               *args], capture_output=True, text=True, encoding="utf-8")
        return done

    def test_uncalled_counts_each_kind_s_definitions_no_other_caller_calls(self):
        done = self.uncalled("--kind", "func,macro,method")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(done.stdout.splitlines(), ["func: definitions=5 uncalled=4", "macro: definitions=1 uncalled=0",
                                                    "method: definitions=0 uncalled=0"])

    def test_uncalled_samples_with_source_lines_and_refuses_a_negative_sample(self):
        done = self.uncalled("--kind", "func", "--sample", "1", "--seed", "1", "--root", str(self.root / "tree"))
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(done.stdout.splitlines()[1:], ["func uncalled sample: 1 of 4", "a.rs:20 never func",
                                                        "      | fn never() {}"])
        both = self.uncalled("--kind", "func,macro", "--sample", "1", "--seed", "1")
        self.assertEqual(both.stdout.splitlines()[2:], ["func uncalled sample: 1 of 4", "a.rs:20 never func",
                                                        "macro uncalled sample: 0 of 0"])
        everything = self.uncalled("--kind", "func", "--sample", "9", "--root", str(self.root / "tree"))
        self.assertEqual(everything.stdout.splitlines()[1:], [
            "func uncalled sample: 4 of 4", "a.rs:1 main func", "      | ", "a.rs:20 never func",
            "      | fn never() {}", "a.rs:30 selfish func", "      | ?", "b.rs:50 helper func", "      | ?"])
        self.assertEqual(self.uncalled("--kind", "func", "--sample", "-1").returncode, 2)

    def test_uncalled_prints_a_name_that_holds_a_line_feed_on_one_line(self):
        (self.root / "defs.tsv").write_text("b.ts\ttakes\\na line\tmethod\t20\t21\n", encoding="utf-8")
        (self.root / "edges.tsv").write_text("", encoding="utf-8")
        done = subprocess.run([sys.executable, str(UNCALLED), str(self.root / "defs.tsv"), str(self.root / "edges.tsv"),
                               "--kind", "method", "--sample", "1"], capture_output=True, text=True, encoding="utf-8")
        self.assertEqual(done.stdout.splitlines()[2:], ["b.ts:20 takes\\na line method"])

    def test_uncalled_matches_a_callee_by_the_kind_its_row_names(self):
        (self.root / "defs.tsv").write_text("a.rs\tm\tfunc\t1\t2\na.rs\tm\tmacro\t1\t2\n", encoding="utf-8")
        counts = []
        for row in ("b.rs\tmain\t1\ta.rs\tm\t1\t3\t5\tfunc\n", "b.rs\tmain\t1\ta.rs\tm\t1\t3\t5\n"):
            (self.root / "edges.tsv").write_text(row, encoding="utf-8")
            done = subprocess.run([sys.executable, str(UNCALLED), str(self.root / "defs.tsv"),
                                   str(self.root / "edges.tsv"), "--kind", "func,macro"],
                                  capture_output=True, text=True, encoding="utf-8")
            counts.append(done.stdout.splitlines())
        self.assertEqual(counts, [["func: definitions=1 uncalled=0", "macro: definitions=1 uncalled=1"],
                                  ["func: definitions=1 uncalled=0", "macro: definitions=1 uncalled=0"]])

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


APP = """\
def run(store):
    store.save()
    helper()
    store.save()
    print("x")
    log(); log()
"""
UNBOUND_BASE = (
    "Ambiguous\tapp.py:2\trun\tsave\tstore\n"
    "Undefined\tapp.py:3\trun\thelper\t<none>\n"
    "Ambiguous\tapp.py:4\trun\tsave\tstore\n"
    "Undefined\tapp.py:6\trun\tlog\t<none>\n"
    "Undefined\tapp.py:6\trun\tlog\t<none>\n"
)
UNBOUND_TIP = (
    "Undefined\tapp.py:2\trun\tsave\tstore\n"
    "Ambiguous\tapp.py:4\tRunner.run\tsave\tstore\n"
    "NotAdmitted\tapp.py:5\tRunner.run\tprint\t<none>\n"
    "Ambiguous\tapp.py:6\tRunner.run\tlog\t<none>\n"
    "Undefined\tapp.py:6\tRunner.run\tlog\t<none>\n"
)


class Unbound(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="edges-selftest.")
        self.addCleanup(held.cleanup)
        self.root = Path(held.name)
        self.write("tree/app.py", APP)

    def write(self, rel, text):
        path = self.root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return str(path)

    def compare(self, base, tip, *args):
        done = subprocess.run([sys.executable, str(UNBOUND), self.write("base.tsv", base), self.write("tip.tsv", tip),
                               *args], capture_output=True, text=True, encoding="utf-8")
        self.assertEqual(done.returncode, 0, done.stderr)
        return done.stdout.splitlines()

    def test_each_move_between_reasons_is_counted_by_site(self):
        self.assertEqual(self.compare(UNBOUND_BASE, UNBOUND_TIP), [
            "sites base=5 tip=5 kept=2 moved=2 added=1 removed=1",
            "moves base -> tip:",
            "       1 - -> NotAdmitted",
            "       1 Ambiguous -> Undefined",
            "       1 Undefined -> -",
            "       1 Undefined -> Ambiguous",
        ])

    def test_a_site_is_its_path_line_callee_and_receiver(self):
        base = "Ambiguous\ta.py:1\tf\tsave\tone\nUndefined\tb.py:1\tf\tsave\tone\n"
        tip = ("Ambiguous\ta.py:1\tf\tsave\ttwo\nAmbiguous\ta.py:1\tf\tload\tone\n"
               "Undefined\tc.py:1\tf\tsave\tone\n")
        self.assertEqual(self.compare(base, tip)[0], "sites base=2 tip=3 kept=0 moved=0 added=3 removed=2")
        base = "Ambiguous\ta.py:2\tf\tsave\tone\nUndefined\ta.py:3\tf\tsave\tone\n"
        tip = "Undefined\ta.py:2\tf\tsave\tone\nAmbiguous\ta.py:3\tf\tsave\tone\n"
        self.assertEqual(self.compare(base, tip)[0], "sites base=2 tip=2 kept=0 moved=2 added=0 removed=0")

    def test_each_pool_is_sampled_with_its_source_line(self):
        tree = str(self.root / "tree")
        self.assertEqual(self.compare(UNBOUND_BASE, UNBOUND_TIP, "--show", "moved", "--sample", "30", "--root",
                                      tree)[6:], [
            "sampled 2 of 2 moved, seed 203",
            "Ambiguous -> Undefined app.py:2 run calls save on store",
            "    | store.save()",
            "Undefined -> Ambiguous app.py:6 Runner.run calls log",
            "    | log(); log()",
        ])
        self.assertEqual(self.compare(UNBOUND_BASE, UNBOUND_TIP, "--sample", "30", "--root", tree)[6:], [
            "sampled 1 of 1 added, seed 203",
            "- -> NotAdmitted app.py:5 Runner.run calls print",
            '    | print("x")',
        ])
        self.assertEqual(self.compare(UNBOUND_BASE, UNBOUND_TIP, "--show", "removed", "--sample", "30", "--root",
                                      tree)[6:], [
            "sampled 1 of 1 removed, seed 203",
            "Undefined -> - app.py:3 run calls helper",
            "    | helper()",
        ])

    def test_a_sample_below_the_pool_draws_by_its_seed(self):
        self.assertEqual(self.compare(UNBOUND_BASE, UNBOUND_TIP, "--show", "moved", "--sample", "1")[6:], [
            "sampled 1 of 2 moved, seed 203",
            "Ambiguous -> Undefined app.py:2 run calls save on store",
        ])
        self.assertEqual(self.compare(UNBOUND_BASE, UNBOUND_TIP, "--show", "moved", "--sample", "1", "--seed",
                                      "5")[6:], [
            "sampled 1 of 2 moved, seed 5",
            "Undefined -> Ambiguous app.py:6 Runner.run calls log",
        ])

    def test_root_reads_an_escaped_path(self):
        self.write("tree/d\\e.py", "def f():\n    g()\n")
        lines = self.compare("", "Undefined\td\\\\e.py:2\tf\tg\t<none>\n", "--sample", "1", "--root",
                             str(self.root / "tree"))
        self.assertEqual(lines[-2:], ["- -> Undefined d\\\\e.py:2 f calls g", "    | g()"])

    def test_a_move_names_the_caller_whose_reason_moved(self):
        base = "Ambiguous\ta.py:1\tone\tsave\tx\nAmbiguous\ta.py:1\ttwo\tsave\tx\n"
        tip = "Ambiguous\ta.py:1\tone\tsave\tx\nUndefined\ta.py:1\ttwo\tsave\tx\n"
        self.assertEqual(self.compare(base, tip, "--show", "moved", "--sample", "5")[-2:], [
            "sampled 1 of 1 moved, seed 203",
            "Ambiguous -> Undefined a.py:1 two calls save on x",
        ])
        base = "Ambiguous\ta.py:1\tone\tsave\tx\nUndefined\ta.py:1\ttwo\tsave\tx\n"
        tip = "Undefined\ta.py:1\tone\tsave\tx\nAmbiguous\ta.py:1\ttwo\tsave\tx\n"
        self.assertEqual(self.compare(base, tip, "--show", "moved", "--sample", "5"), [
            "sites base=2 tip=2 kept=0 moved=2 added=0 removed=0",
            "moves base -> tip:",
            "       1 Ambiguous -> Undefined",
            "       1 Undefined -> Ambiguous",
            "sampled 2 of 2 moved, seed 203",
            "Ambiguous -> Undefined a.py:1 one calls save on x",
            "Undefined -> Ambiguous a.py:1 two calls save on x",
        ])

    def test_reason_narrows_the_pool_and_an_empty_pool_is_named(self):
        self.assertEqual(self.compare(UNBOUND_BASE, UNBOUND_TIP, "--show", "moved", "--reason", "^Undefined",
                                      "--sample", "30")[6:], [
            "sampled 1 of 1 moved matching ^Undefined, seed 203",
            "Undefined -> Ambiguous app.py:6 Runner.run calls log",
        ])
        self.assertEqual(self.compare(UNBOUND_BASE, UNBOUND_TIP, "--show", "removed", "--reason", "Ambiguous",
                                      "--sample", "30")[6:], [
            "sampled 0 of 0 removed matching Ambiguous, seed 203",
        ])

    def test_the_rows_a_delta_moves_are_joined_to_the_miss_on_their_line(self):
        edges = (self.write("base-edges.tsv", "app.py\trun\t1\tlib.py\tStore.save\t3\t2\t2\n"
                                              "app.py\trun\t1\tlib.py\tStore.save\t3\t2\t4\n"
                                              "d\\\\e.py\trun\t1\tlib.py\tgo\t3\t2\t2\n"
                                              "app.py\trun\t1\tlib.py\thelper\t1\t2\t3\n"
                                              "app.py\trun\t1\tlib.py\told\t9\t2\t7\n"
                                              "app.py\trun\t1\tlib.py\tStore.load\t4\t2\t8\n"
                                              "app.py\trun\t1\tlib.py\tStore.fetch\t5\t2\t9\n"
                                              "app.py\trun\t1\tlib.py\tStore.keep\t2\t2\t10\n"),
                 self.write("tip-edges.tsv", "app.py\trun\t1\tlib.py\thelper2\t5\t2\t3\n"
                                             "app.py\trun\t1\tlib.py\temit\t7\t2\t5\n"
                                             "app.py\trun\t1\tlib.py\tOther.keep\t6\t2\t8\n"
                                             "app.py\trun\t1\tlib.py\tStore.keep\t2\t2\t10\n"))
        lines = self.compare("Ambiguous\tapp.py:5\trun\temit\t<none>\n",
                             "NotAdmitted\tapp.py:2\trun\tprint\t<none>\nUndefined\tapp.py:2\trun\tsave\tstore\n"
                             "NotAdmitted\tapp.py:8\trun\tmiss\t<none>\nUndefined\tapp.py:9\trun\tmiss\t<none>\n"
                             "Ambiguous\tapp.py:4\trun\tsave\tstore\nUndefined\td\\\\e.py:2\trun\tgo\t<none>\n",
                             "--edges", *edges)
        self.assertEqual(lines[-2:], [
            "removed rows=7 (pairs=6) by their line in tip: Undefined=2 binds=2 -=1 Ambiguous=1 unmatched:Undefined=1",
            "added rows=3 (pairs=3) by their line in base: binds=2 Ambiguous=1",
        ])


CALLSDIFF = Path(__file__).resolve().parent / "callsdiff.py"
CALLED_BASE = (
    "app.py\trun\t1\t2\tlog\t<none>\ttrue\t-\t-\t-\tundefined\n"
    "app.py\trun\t1\t3\tsave\tstore\tfalse\tdb.py\tStore.save\t4\t60\n"
    "app.py\trun\t1\t3\tsave\tstore\tfalse\t-\t-\t-\tambiguous\n"
    "app.py\trun\t1\t4\tload\tstore\tfalse\tdb.py\tStore.load\t8\t50\n"
    "app.py\trun\t1\t5\tstop\tstore\tfalse\tdb.py\tStore.stop\t9\t50\n"
    "app.py\trun\t1\t6\topen\tstore\tfalse\t-\t-\t-\tambiguous\n"
    "app.py\trun\t1\t7\tkeep\t<none>\ttrue\tapp.py\tkeep\t20\t80\n"
    "app.py\trun\t1\t8\tput\tstore\tfalse\t-\t-\t-\tambiguous\n"
    "app.py\trun\t1\t8\tput\tother\tfalse\tdb.py\tStore.put\t12\t60\n"
    "app.py\told\t9\t10\tkeep\t<none>\ttrue\tapp.py\tkeep\t20\t80\n"
)
CALLED_TIP = (
    "app.py\trun\t1\t2\tlog\t<none>\ttrue\tapp.py\tlog\t30\t80\n"
    "app.py\trun\t1\t3\tsave\tstore\tfalse\tdb.py\tStore.save\t4\t60\n"
    "app.py\trun\t1\t3\tsave\tstore\tfalse\tdb.py\tCache.save\t14\t90\n"
    "app.py\trun\t1\t4\tload\tstore\tfalse\tdb.py\tCache.load\t18\t50\n"
    "app.py\trun\t1\t5\tstop\tstore\tfalse\tdb.py\tStore.stop\t9\t90\n"
    "app.py\trun\t1\t6\topen\tstore\tfalse\t-\t-\t-\tundefined\n"
    "app.py\trun\t1\t7\tkeep\t<none>\ttrue\t-\t-\t-\tundefined\n"
    "app.py\trun\t1\t8\tput\tStore()|store\tfalse\tdb.py\tStore.put\t12\t85\n"
    "app.py\trun\t1\t8\tput\tother\tfalse\tdb.py\tStore.put\t12\t60\n"
    "app.py\tnew\t9\t10\tkeep\t<none>\ttrue\tapp.py\tkeep\t20\t80\n"
    "app.py\tnew\t9\t11\tkeep\t<none>\ttrue\tapp.py\tkeep\t20\t80\n"
)


class Calls(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="calls-selftest.")
        self.addCleanup(held.cleanup)
        self.root = Path(held.name)
        (self.root / "app.py").write_text("def run(store):\n    log()\n    store.save(); store.save()\n"
                                          "    store.load()\n", encoding="utf-8")

    def compare(self, *args, base=CALLED_BASE, tip=CALLED_TIP):
        for name, text in (("base.tsv", base), ("tip.tsv", tip)):
            (self.root / name).write_text(text, encoding="utf-8")
        return subprocess.run([sys.executable, str(CALLSDIFF), str(self.root / "base.tsv"), str(self.root / "tip.tsv"),
                               *args], capture_output=True, text=True, encoding="utf-8")

    def test_each_pair_lands_in_one_kind_and_the_calls_of_one_side_are_counted_apart(self):
        done = self.compare()
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(done.stdout.splitlines(), [
            "calls base=10 tip=11 paired=9 respelled=1 only_base=1 only_tip=2",
            "gained=3 (ambiguous -> 85: 1, ambiguous -> 90: 1, undefined -> 80: 1)",
            "lost=1 (80 -> undefined: 1)",
            "moved=1 (50 -> 50: 1)",
            "confidence=1 (50 -> 90: 1)",
            "reason=1 (ambiguous -> undefined: 1)",
            "kept=2",
        ])

    def test_calls_left_over_pair_in_the_order_of_the_dump(self):
        row = "app.py\trun\t1\t2\tsave\t{}\tfalse\tdb.py\tStore.save\t{}\t80\n"
        base, tip = ("".join(row.format(receiver, line) for line, receiver in enumerate(receivers, 1))
                     for receivers in ("aba", "axy"))
        self.assertEqual(self.compare(base=base, tip=tip).stdout.splitlines(), [
            "calls base=3 tip=3 paired=3 respelled=2 only_base=0 only_tip=0",
            "gained=0", "lost=0", "moved=0", "confidence=0", "reason=0", "kept=3",
        ])

    def test_a_sample_names_both_bindings_and_the_source_line(self):
        done = self.compare("--sample", "9", "--root", str(self.root))
        self.assertEqual(done.returncode, 0, done.stderr)
        lines = done.stdout.splitlines()[7:]
        self.assertEqual(sorted(lines[1:7]), [
            "    | ?",
            "    | log()",
            "    | store.save(); store.save()",
            "app.py:2 run calls log: undefined -> 80 log @ app.py:30",
            "app.py:3 run calls save on store: ambiguous -> 90 Cache.save @ db.py:14",
            "app.py:8 run calls put on Store()|store: ambiguous -> 85 Store.put @ db.py:12",
        ])
        self.assertEqual([lines[0], *lines[7:]], [
            "gained sample: 3 of 3 calls, seed 203",
            "lost sample: 1 of 1 calls, seed 203",
            "app.py:7 run calls keep: 80 keep @ app.py:20 -> undefined",
            "    | ?",
            "moved sample: 1 of 1 calls, seed 203",
            "app.py:4 run calls load on store: 50 Store.load @ db.py:8 -> 50 Cache.load @ db.py:18",
            "    | store.load()",
        ])

    def test_a_sample_below_its_pool_draws_by_its_seed(self):
        drawn = {seed: self.compare("--sample", "1", "--seed", str(seed)).stdout.splitlines()[8] for seed in range(8)}
        self.assertEqual(len(set(drawn.values())), 3, drawn)
        self.assertEqual(self.compare("--sample", "1", "--seed", "3").stdout.splitlines()[8], drawn[3])

    def test_a_name_reads_back_from_its_escapes_and_prints_on_one_line(self):
        row = "a.php\tApp\\\\tests\t1\t2\tgo\t'a\\tb'\tfalse\t"
        done = self.compare("--sample", "1", base=row + "-\t-\t-\tundefined\n", tip=row + "b.php\tApp\\\\go\t3\t60\n")
        self.assertIn("a.php:2 App\\tests calls go on 'a\\tb': undefined -> 60 App\\go @ b.php:3",
                      done.stdout.splitlines())

    def test_another_dump_and_a_negative_sample_are_refused(self):
        done = self.compare(base=EDGES_BASE)
        self.assertEqual(done.returncode, 1, done.stdout)
        self.assertIn("base.tsv: a row without the 11 cells of a `calls` dump", done.stderr)
        self.assertEqual(self.compare("--sample", "-1").returncode, 2)


class Tree(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="edges-selftest.")
        self.addCleanup(held.cleanup)
        self.root = Path(held.name)
        for rel, text in TREE.items():
            self.write(f"tree/{rel}", text)

    def write(self, rel, text):
        path = self.root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return str(path)

    def lines(self, script, *args):
        done = subprocess.run([sys.executable, str(script), *args], capture_output=True, text=True, encoding="utf-8")
        self.assertEqual(done.returncode, 0, done.stderr)
        return done.stdout.splitlines()

    def pooled(self, *args, base=POOLED_BASE, head=POOLED_HEAD):
        pair = f"{self.write('base.tsv', base)}={self.write('head.tsv', head)}@{self.root / 'tree'}"
        return self.lines(POOLED, pair, *args)


class Pooled(Tree):
    def test_tier_takes_a_set_or_a_floor(self):
        lines = self.pooled("--sample", "5", "--tier", "85,95")
        self.assertEqual(lines[0], "tree: added=1 removed=1 moved=1")
        sampled = [line for line in lines if line.startswith("[tree]")]
        self.assertEqual(len(sampled), 1)
        self.assertIn(" -> Ext::take @ ", sampled[0])
        self.assertEqual(self.pooled("--sample", "0", "--tier", "95+")[0], "tree: added=1 removed=0 moved=1")
        lines = self.pooled("--sample", "0", "--show", "removed", "--tier", "85")
        self.assertEqual(lines[0], "tree: added=0 removed=1 moved=0")
        lines = self.pooled("--sample", "0", "--show", "removed", "--tier", "90")
        self.assertEqual(lines[0], "tree: added=1 removed=0 moved=0")

    def test_from_tier_takes_a_set_or_a_floor(self):
        lines = self.pooled("--sample", "0", "--show", "removed", "--from-tier", "85,90")
        self.assertEqual(lines[0], "tree: added=0 removed=1 moved=1")
        lines = self.pooled("--sample", "0", "--show", "moved", "--from-tier", "85,90")
        self.assertEqual(lines[0], "tree: added=0 removed=1 moved=1")
        lines = self.pooled("--sample", "0", "--show", "moved", "--from-tier", "95+")
        self.assertEqual(lines[0], "tree: added=0 removed=0 moved=0")

    def test_each_tree_counts_its_added_removed_and_moved_pairs(self):
        lines = self.pooled("--sample", "0")
        self.assertEqual(lines[:2], ["tree: added=2 removed=1 moved=1", "all: added=2 removed=1 moved=1"])

    def test_source_narrows_each_count(self):
        lines = self.pooled("--sample", "0", "--source", "std::")
        self.assertEqual(lines[:2], ["tree: added=1 removed=1 moved=0", "all: added=1 removed=1 moved=0"])

    def test_source_counts_an_includes_pair_whose_file_cannot_be_read(self):
        lines = self.pooled("--sample", "0", "--source", ".", base="", head=INCLUDES)
        self.assertEqual(lines[0], "tree: added=1 removed=0 moved=0 unread=1")

    def test_target_decl_reads_the_target_line_in_the_root(self):
        self.assertEqual(self.pooled("--sample", "0", "--target-decl", "enum")[0], "tree: added=1 removed=0 moved=0")
        lines = self.pooled("--sample", "0", "--target-decl", "^impl Ext")
        self.assertEqual(lines[0], "tree: added=1 removed=1 moved=0")

    def test_target_decl_drops_includes_pairs_uncounted(self):
        lines = self.pooled("--sample", "0", "--target-decl", ".", base="", head=INCLUDES)
        self.assertEqual(lines[0], "tree: added=0 removed=0 moved=0")

    def test_a_listing_whose_every_tree_was_skipped_says_so(self):
        row = "SKIPPED\t{}\tsame extracts on every side\t/dumps/{}.tsv\n"
        listing = self.write("listing.tsv", row.format("/trees/a", "a") + row.format("/trees/b", "b"))
        self.assertEqual(self.lines(POOLED, "--from", listing),
                         ["no pairs: --from lists 2 SKIPPED trees and no dumps, each skipped by dump many "
                          "--skip-same-extracts because its sides' extracts dumps are equal"])

    def test_a_listing_counts_its_skipped_trees_beside_its_pairs(self):
        tree = self.root / "tree"
        listing = self.write("listing.tsv", f"base\t{tree}\t{self.write('base.tsv', POOLED_BASE)}\n"
                             f"head\t{tree}\t{self.write('head.tsv', POOLED_HEAD)}\n"
                             "SKIPPED\t/trees/b\tsame extracts on every side\t/dumps/b.tsv\n")
        lines = self.lines(POOLED, "--from", listing, "--sample", "0")
        self.assertEqual(lines[:2], ["tree: added=2 removed=1 moved=1",
                                     "all: added=2 removed=1 moved=1 skipped_trees=1"])

    def test_a_row_that_only_starts_with_skipped_is_no_skipped_tree(self):
        listing = self.write("listing.tsv", "SKIPPED\n")
        done = subprocess.run([sys.executable, str(POOLED), "--from", listing], capture_output=True, text=True)
        self.assertEqual(done.returncode, 2)
        self.assertIn("no pairs: pass BASE=HEAD arguments or --from", done.stderr)

    def verdicts(self, text, *args):
        return self.pooled("--verdicts", self.write("verdicts.txt", text), *args)

    def test_verdicts_carry_from_pooled_and_delta_lines(self):
        lines = self.verdicts(VERDICTS)
        self.assertIn("verdicts carried: 2 of 2", lines)
        self.assertIn("[tree]  90 src/a.rs:4 main -> Thing @ src/b.rs:3  was:  90 src/a.rs:4 main -> new @ src/b.rs:4"
                      " => wrong", lines)
        self.assertIn("[tree]  95 src/a.rs:2 main -> Ext::take @ src/b.rs:2  was:  85 src/a.rs:2 main -> Foo::take"
                      " @ src/b.rs:2 => right", lines)

    def test_a_delta_sample_carries(self):
        sample = self.lines(DELTA, self.write("base.tsv", POOLED_BASE), self.write("head.tsv", POOLED_HEAD),
                            "--sample", "5")
        self.assertIn("verdicts carried: 2 of 2", self.verdicts("".join(f"{line} => right\n" for line in sample
                                                                          if " -> " in line)))

    def test_a_verdict_keeps_to_its_target_file(self):
        other = "[tree]  95 src/a.rs:2 main -> Ext::take @ src/c.rs:2  was: nothing at that line => right\n"
        self.assertIn("verdicts carried: 0 of 2", self.verdicts(other))

    def test_a_verdict_keeps_to_its_tree_and_kind(self):
        other = "[other]  95 src/a.rs:2 main -> Ext::take @ src/b.rs:2  was: nothing at that line => wrong\n"
        self.assertIn("verdicts carried: 0 of 2", self.verdicts(other))
        moved = "[tree]  95 src/a.rs:4 main -> new @ src/b.rs:4  (was 90) => right\n"
        self.assertIn("verdicts carried: 1 of 1", self.verdicts(moved, "--show", "moved"))
        removed = "[tree]  85 src/a.rs:2 main -> Foo::take @ src/b.rs:2  now: nothing at that line => right\n"
        self.assertIn("verdicts carried: 1 of 1", self.verdicts(removed, "--show", "removed"))

    def test_a_line_that_names_no_kind_carries_nothing(self):
        self.assertIn("verdicts carried: 0 of 2", self.verdicts(" 90 src/a.rs:4 main -> Thing @ src/b.rs:3 => wrong\n"))

    def test_a_line_with_no_verdict_carries_nothing(self):
        blank = "[tree]  95 src/a.rs:2 main -> Ext::take @ src/b.rs:2  was: nothing at that line => \n"
        self.assertIn("verdicts carried: 0 of 2", self.verdicts(blank))

    def test_counts_alone_carry_nothing(self):
        lines = self.verdicts(VERDICTS, "--sample", "0")
        self.assertFalse([line for line in lines if line.startswith("verdicts carried")])

    def test_a_sampled_line_names_its_pair(self):
        code = ("import sys; sys.path.insert(0, sys.argv[1]); from pooled import sampled_pair; "
                "print(sampled_pair(sys.argv[2]))")
        for line, named in (
            ("[tree]  95 src/a b.rs:2 main -> take @ src/b c.rs:2  was: 85 src/a b.rs:2 main -> x @ y.rs:1",
             "('tree', 'added', ('src/a b.rs', '2', 'main', 'take', 'src/b c.rs'))"),
            ("[src]copy]  90 a.cc:3 f -> ns::operator == @ b.h:7  was: -",
             "('src]copy', 'added', ('a.cc', '3', 'f', 'ns::operator ==', 'b.h'))"),
        ):
            done = subprocess.run([sys.executable, "-c", code, str(POOLED.parent), line], capture_output=True,
                                  text=True, encoding="utf-8")
            self.assertEqual(done.stdout.strip(), named, done.stderr)


class Between(Tree):
    def between(self, dump, *args):
        return self.lines(BETWEEN, self.write("edges.tsv", dump), *args)

    def test_source_filters_a_whole_dump(self):
        lines = self.between(POOLED_HEAD, "--source", "std::", "--root", str(self.root / "tree"))
        self.assertEqual(lines[:3], ["pairs=1 caller-files=1", "confidence 95: 1", "      1 Ext::take"])

    def test_tier_keeps_the_pairs_at_its_confidences(self):
        lines = self.between(POOLED_HEAD + "src/a.rs\tmain\t1\tsrc/b.rs\thelper\t1\t85\t3\n", "--tier", "85,90")
        self.assertEqual(lines[:3], ["pairs=2 caller-files=1", "confidence 90: 1", "confidence 85: 1"])

    def test_a_row_with_its_kind_is_a_pair(self):
        self.assertEqual(self.between(kinded(POOLED_HEAD, "func"))[0], self.between(POOLED_HEAD)[0])

    def test_a_sites_dump_without_its_kind_is_refused(self):
        legacy = self.write("legacy.tsv", "".join(row.rsplit("\t", 1)[0] + "\n" for row in SITES_BASE.splitlines()))
        done = subprocess.run([sys.executable, str(BETWEEN), legacy], capture_output=True, text=True, encoding="utf-8")
        self.assertEqual((done.returncode, "dump it again" in done.stderr), (1, True), done.stderr)

    def test_source_counts_a_row_it_cannot_read(self):
        gone = POOLED_HEAD.splitlines(keepends=True)[0] + (
            "src/gone.rs\tmain\t1\tsrc/b.rs\thelper\t1\t95\t3\n"
            "src/gone.rs\tmain\t1\tsrc/b.rs\thelper\t1\t95\t4\n"
            "src/a.rs\tmain\t1\tsrc/b.rs\thelper\t1\t95\t99\n"
        )
        lines = self.between(gone, "--source", ".", "--root", str(self.root / "tree"))
        self.assertEqual(lines[0], "pairs=1 caller-files=1 unread=3")

    def test_source_keeps_the_dump_order(self):
        dump = (
            "src/a.rs\tmain\t1\tsrc/b.rs\tfirst\t1\t95\t2\n"
            "src/long.rs\tf\t1\tsrc/b.rs\tsecond\t1\t95\t1\n"
            "src/a.rs\tmain\t1\tsrc/b.rs\tthird\t1\t95\t3\n"
        )
        lines = self.between(dump, "--source", ".", "--root", str(self.root / "tree"), "--show", "3")
        self.assertEqual([line.split()[3] for line in lines[-3:]], ["first", "second", "third"])

    def test_source_searches_the_whole_line(self):
        lines = self.between("src/long.rs\tf\t1\tsrc/b.rs\thelper\t1\t95\t1\n", "--source", "needle", "--root",
                             str(self.root / "tree"))
        self.assertEqual(lines[0], "pairs=1 caller-files=1")


INTERACT = Path(__file__).resolve().parent / "interact.py"


class Interact(Tree):
    def test_a_pair_only_the_new_base_adds_is_counted(self):
        pair = "a.rs\tmain\t1\tb.rs\thelper\t10\t3\t2\tfunc\n"
        other = "a.rs\tmain\t1\tb.rs\tother\t20\t3\t4\tmethod\n"
        sides = (("old-base.tsv", ""), ("old-tip.tsv", pair), ("new-base.tsv", ""),
                 ("new-tip.tsv", pair.replace("func", "method") + other))
        dumps = [self.write(name, text) for name, text in sides]
        self.assertEqual(self.lines(INTERACT, *dumps, "--sample", "0")[0], "added on the new base only: 1")

    def test_a_sites_dump_without_its_kind_is_refused(self):
        legacy = self.write("legacy.tsv", "".join(row.rsplit("\t", 1)[0] + "\n" for row in SITES_BASE.splitlines()))
        done = subprocess.run([sys.executable, str(INTERACT), *[legacy] * 4], capture_output=True, text=True,
                              encoding="utf-8")
        self.assertEqual((done.returncode, "dump it again" in done.stderr), (1, True), done.stderr)


FIELDS = Path(__file__).resolve().parent / "fields.py"
FIELD_TREE = {
    "a.rs": "pub struct Pack { writer: Writer }\nimpl Pack {\n    fn send(&self) {\n        self.writer.publish();\n"
            "        helper();\n        self.writer.flush(); self.other.flush();\n        helper2();\n"
            "        self.writer.close(); self.other.open();\n    }\n}\n",
    "b.rs": "pub struct Pack;\nimpl Pack { fn new() { helper(); } }\n",
    "c.rs": "struct Solo { writer: Cache }\nimpl Solo {\n    fn run(&self) { self.writer.child().get(1); }\n"
            "    fn other(&self) { get(); self.writer.get(2); }\n    fn bare(&self) { self.writer.get(3); go(); }\n"
            "}\n",
}
FIELDS_BASE = "a.rs\tPack::send\t3\th.rs\thelper\t1\t3\t5\nb.rs\tPack::new\t2\th.rs\thelper\t1\t3\t2\n"
FIELDS_HEAD = FIELDS_BASE + (
    "a.rs\tPack::send\t3\tw.rs\tWriter::publish\t2\t2\t4\n"
    "a.rs\tPack::send\t3\tw.rs\tWriter::flush\t3\t2\t6\n"
    "a.rs\tPack::send\t3\th.rs\thelper2\t2\t3\t7\n"
    "a.rs\tPack::send\t3\th.rs\thelper\t1\t3\t6\n"
    "a.rs\tPack::send\t3\tw.rs\tWriter::close\t4\t2\t8\n"
    "a.rs\tPack::send\t3\tw.rs\tWriter::publish\t2\t2\t8\n"
    "c.rs\tSolo::run\t3\tk.rs\tCache::get\t1\t2\t3\n"
    "c.rs\tSolo::other\t4\tk.rs\tCache::get\t1\t2\t4\n"
    "c.rs\tSolo::bare\t5\tk.rs\tCache::get\t1\t2\t5\n"
    "c.rs\tSolo::bare\t5\tk.rs\tgo\t2\t2\t5\n"
    "gone.rs\tLost::run\t1\tk.rs\tCache::get\t1\t2\t2\n"
)


class Fields(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="edges-selftest.")
        self.addCleanup(held.cleanup)
        self.root = Path(held.name)
        for name, text in FIELD_TREE.items():
            (self.root / name).write_text(text, encoding="utf-8")

    def tally(self, base, head, *args, command=None):
        paths = []
        for name, text in (("base.tsv", base), ("head.tsv", head)):
            path = self.root / name
            path.write_text(text, encoding="utf-8")
            paths.append(str(path))
        done = subprocess.run([sys.executable, *(command or (str(FIELDS),)), *paths, str(self.root), *args],
                              capture_output=True, text=True, encoding="utf-8")
        self.assertEqual(done.returncode, 0, done.stderr)
        return done.stdout.splitlines()

    def test_added_rows_are_keyed_on_the_owner_and_the_field_before_the_target(self):
        self.assertEqual(self.tally(FIELDS_BASE, FIELDS_HEAD), [
            "added pairs=10 rows=11 read_a_field=4 keys=2 no_field=4 mixed=2 unread=1",
            "keys whose owner two or more files declare: 1, rows=2",
            "       2 Pack .writer declared_in=2 -> close, publish",
            "       2 Solo .writer declared_in=1 -> get",
        ])

    def test_removed_rows_count_declarations_in_the_files_the_base_dump_names(self):
        self.assertEqual(self.tally(FIELDS_HEAD, FIELDS_BASE, "--show", "removed"), [
            "removed pairs=10 rows=11 read_a_field=4 keys=2 no_field=4 mixed=2 unread=1",
            "keys whose owner two or more files declare: 1, rows=2",
            "       2 Pack .writer declared_in=2 -> close, publish",
            "       2 Solo .writer declared_in=1 -> get",
        ])

    def test_top_names_the_keys_it_leaves_out(self):
        self.assertEqual(self.tally(FIELDS_BASE, FIELDS_HEAD, "--top", "1")[2:], [
            "       2 Pack .writer declared_in=2 -> close, publish",
            "(1 more keys, rows=2)",
        ])

    def test_the_router_runs_it_and_refuses_a_negative_top(self):
        command = (str(FIELDS.parent.parent / "harness"), "edges", "fields")
        self.assertEqual(self.tally(FIELDS_BASE, FIELDS_HEAD, "--top", "0", command=command), [
            "added pairs=10 rows=11 read_a_field=4 keys=2 no_field=4 mixed=2 unread=1",
            "keys whose owner two or more files declare: 1, rows=2",
            "(2 more keys, rows=4)",
        ])
        done = subprocess.run([sys.executable, str(FIELDS), "a", "b", "c", "--top", "-1"], capture_output=True,
                              text=True, encoding="utf-8")
        self.assertEqual(done.returncode, 2)
        self.assertIn("--top takes 0 or more", done.stderr)


class Directives(unittest.TestCase):
    def select(self, text, **symbols):
        unparsed = set()
        return builds.select(text.splitlines(), lambda name: symbols.get(name, False), unparsed), unparsed

    def test_a_group_selects_one_branch_and_an_unknown_symbol_leaves_its_lines_unknown(self):
        group = "#if A\na\n#elif B\nb\n#else\nc\n#endif\n"
        self.assertEqual(self.select(group, A=True), ([True, True, True, False, True, False, True], set()))
        self.assertEqual(self.select(group, A=None)[0], [True, None, True, False, True, None, True])
        self.assertEqual(self.select(group, A=None, B=True)[0], [True, None, True, None, True, False, True])

    def test_define_and_undef_hold_from_their_line_and_under_an_unknown_group_turn_unknown(self):
        text = "#define X\n#if X\nx\n#endif\n#undef X\n#if X\ny\n#endif\n#if U\n#define Z\n#endif\n#if Z\nz\n#endif\n"
        lines = self.select(text, U=None)[0]
        self.assertEqual([lines[2], lines[6], lines[12]], [True, False, None])

    def test_an_expression_follows_the_grammar_and_one_that_does_not_parse_is_counted(self):
        text = "#if (A || B) && !C == true // a comment\nab\n#endif\n#if A ||\nbad\n#endif\n"
        self.assertEqual(self.select(text, A=True), ([True, True, True, True, None, True], {4}))
        self.assertEqual(self.select("#if A != B\nx\n#endif\n", A=True)[0][1], True)
        self.assertEqual(self.select("#if A || B && C\nx\n#endif\n", A=True)[0][1], True)

    def test_a_symbol_tested_twice_keeps_the_later_branch_unknown_and_a_stray_endif_is_a_line(self):
        self.assertEqual(self.select("#if A\na\n#elif A\nb\n#endif\n", A=None)[0][3], None)
        text = "#if false\n#if true\ns\n#endif\n#endif\n#endif\nt\n"
        self.assertEqual(self.select(text)[0][2:], [False, False, True, True, True])


class ProjectBuilds(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="edges-selftest.")
        self.addCleanup(held.cleanup)
        self.root = Path(held.name).resolve()

    def builds(self, files, project):
        for name, text in files:
            (self.root / name).parent.mkdir(parents=True, exist_ok=True)
            (self.root / name).write_text(text, encoding="utf-8")
        counts, empty = Counter(), set()
        return builds.project_builds(self.root / project, self.root, {}, counts, empty), counts, empty

    def states(self, found, *names):
        return [tuple(build.state(name) for name in names) for build in found]

    def test_each_configuration_and_framework_is_a_build_with_its_symbols(self):
        found, counts, _ = self.builds((
            ("Directory.Build.props", "<Project><PropertyGroup><DefineConstants>$(DefineConstants);SHARED"
                                      "</DefineConstants></PropertyGroup></Project>\n"),
            ("common.props", "<Project><PropertyGroup><DefineConstants>$(DefineConstants);COMMON</DefineConstants>"
                             "</PropertyGroup></Project>\n"),
            ("p/P.csproj", '<Project Sdk="Microsoft.NET.Sdk"><Import Project="../common.props" /><PropertyGroup>'
                           "<TargetFrameworks>net8.0;net472</TargetFrameworks></PropertyGroup><PropertyGroup "
                           "Condition=\"'$(TargetFramework)' == 'net8.0'\"><DefineConstants>$(DefineConstants);FAST"
                           "</DefineConstants></PropertyGroup></Project>\n"),
        ), "p/P.csproj")
        names = ("DEBUG", "FAST", "SHARED", "COMMON", "NETFRAMEWORK", "NET8_0_OR_GREATER", "TRACE")
        self.assertEqual(self.states(found, *names), [
            (True, False, True, True, True, False, None),
            (True, True, True, True, False, True, None),
            (False, False, True, True, True, False, None),
            (False, True, True, True, False, True, None),
        ])
        self.assertEqual((counts["builds"], counts["builds_unknown"], counts["imports_not_followed"]), (4, 0, 0))
        found, _, _ = self.builds((("d/D.csproj", '<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>'
                                                  "net8.0-android</TargetFramework></PropertyGroup></Project>\n"),),
                                  "d/D.csproj")
        self.assertEqual(self.states(found, "ANDROID", "IOS", "NET8_0_ANDROID"), [(True, False, None)] * 2)

    def test_what_the_evaluation_cannot_read_is_unknown_and_counted(self):
        sdk = ('<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework>'
               "</PropertyGroup>")
        found, counts, empty = self.builds((
            ("m/M.csproj", sdk + "<PropertyGroup Condition=\"Exists('x')\"><DefineConstants>$(DefineConstants);MAYBE"
                                 "</DefineConstants></PropertyGroup><PropertyGroup Condition=\"'$(Configuration)' == "
                                 "'Nightly'\"><DefineConstants>$(DefineConstants);$(Extra)</DefineConstants>"
                                 "</PropertyGroup></Project>\n"),
        ), "m/M.csproj")
        self.assertEqual(self.states(found, "MAYBE", "DEBUG", "NET8_0"),
                         [(None, True, True), (None, None, True), (None, False, True)])
        self.assertEqual((counts["conditions_unknown"], counts["builds_unknown"], empty), (1, 0, {"Extra"}))
        lost = "<Import Project=\"$([MSBuild]::GetPathOfFileAbove('x.props'))\" />"
        found, counts, _ = self.builds((("l/L.csproj", sdk + lost + lost + "</Project>\n"),), "l/L.csproj")
        self.assertEqual(self.states(found, "ANY", "NET8_0"), [(None, None), (None, None)])
        self.assertEqual((counts["imports_not_followed"], counts["builds_unknown"]), (2, 2))
        found, counts, _ = self.builds((("b/B.csproj", "<Project>\n"),), "b/B.csproj")
        self.assertEqual((found, counts["projects_unread"]), ([builds.OPEN], 1))


BUILDS = Path(__file__).resolve().parent / "builds.py"
BUILD_TREE = {
    "Directory.Build.props": "<Project><PropertyGroup><DefineConstants>$(DefineConstants);SHARED</DefineConstants>"
                             "</PropertyGroup></Project>\n",
    "common.props": "<Project><PropertyGroup><DefineConstants>$(DefineConstants);COMMON</DefineConstants>"
                    "</PropertyGroup></Project>\n",
    "lib/Lib.csproj": """\
<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFrameworks>net8.0;net472</TargetFrameworks>
  </PropertyGroup>
  <PropertyGroup Condition="'$(TargetFramework)' == 'NET8.0'">
    <DefineConstants>$(DefineConstants);FAST</DefineConstants>
  </PropertyGroup>
  <Choose>
    <When Condition="'Shipping' == '$(Configuration)' or true and false">
      <PropertyGroup><DefineConstants>$(DefineConstants);SHIP</DefineConstants></PropertyGroup>
    </When>
  </Choose>
  <PropertyGroup Condition="Exists('x.txt')">
    <DefineConstants>$(DefineConstants);MAYBE</DefineConstants>
  </PropertyGroup>
</Project>
""",
    "lib/A.cs": """\
#define LOCAL
namespace N {
class A {
    void Run() {
        Helper();
#if FAST
        Helper();
#endif
#if NETFRAMEWORK && !(FAST || NEVER)
        Fast();
#elif FAST
        Helper();
#else
        Helper();
#endif
#if DEBUG
        Helper();
#endif
#if SHARED && LOCAL && NET8_0_OR_GREATER == FAST // net8.0 defines both, net472 neither
        Helper();
#endif
#if MAYBE
        Helper();
#endif
#if SHIP
        Helper();
#endif
#if NETSTANDARD
        Helper();
#endif
    }
#if FAST
    void Fast() {}
#endif
    void Helper() {}
}}
""",
    "loose/B.cs": "class B {\n#if ANY\n    void Go() {}\n#endif\n}\n",
    "app/App.csproj": """\
<Project Sdk="Microsoft.NET.Sdk">
  <Import Project="..\\common.props" />
  <Import Project="$(Missing)/other.props" Condition="'$(Missing)' != ''" />
  <PropertyGroup>
    <TargetFramework>netstandard2.0</TargetFramework>
    <DefineConstants>OWN</DefineConstants>
  </PropertyGroup>
  <PropertyGroup Condition="'$(Missing)' == 'x'">
    <DefineConstants>$(DefineConstants);GIVEN</DefineConstants>
  </PropertyGroup>
  <Import Project="nightly.props" />
</Project>
""",
    "app/nightly.props": "<Project><PropertyGroup Condition=\"'$(Configuration)' == 'Nightly'\">"
                         "<DefineConstants>$(DefineConstants);NIGHTLY</DefineConstants></PropertyGroup></Project>\n",
    "app/G.cs": "#if GIVEN\nclass G {}\n#endif\n",
    "app/C.cs": """\
class C {
#if OWN && NETSTANDARD2_0_OR_GREATER && !NETSTANDARD2_1 && !SHARED && !COMMON
    void Own() {}
#endif
#if DEBUG
    void Dbg() {}
#endif
#if OWN || (
    void Bad() {}
#endif
#if OWN || (
    void Worse() {}
#endif
}
""",
}
CALLS = "".join(f"lib/A.cs\tN.A.Run\t4\tlib/A.cs\tN.A.Helper\t35\t3\t{line}\n"
                for line in (5, 7, 12, 14, 17, 20, 23, 26, 29))
BUILDS_HEAD = CALLS + (
    "lib/A.cs\tN.A.Run\t4\tlib/A.cs\tN.A.Fast\t33\t3\t10\n"
    "lib/A.cs\tN.A.Run\t4\tloose/B.cs\tB.Go\t3\t2\t5\n"
    "app/C.cs\tC.Own\t3\tapp/C.cs\tC.Dbg\t6\t3\t3\n"
    "app/C.cs\tC.Bad\t9\tapp/C.cs\tC.Own\t3\t3\t9\n"
    "src/x.rs\tmain\t1\tsrc/y.rs\tf\t1\t3\t2\n"
    "lib/Gone.cs\tGone.Run\t1\tlib/A.cs\tN.A.Helper\t35\t3\t2\n"
)


class Builds(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="edges-selftest.")
        self.addCleanup(held.cleanup)
        self.root = Path(held.name)
        self.write(BUILD_TREE.items())

    def write(self, files):
        for name, text in files:
            (self.root / "tree" / name).parent.mkdir(parents=True, exist_ok=True)
            (self.root / "tree" / name).write_text(text, encoding="utf-8")

    def score(self, base, head, *args, command=None):
        paths = []
        for name, text in (("base.tsv", base), ("head.tsv", head)):
            (self.root / name).write_text(text, encoding="utf-8")
            paths.append(str(self.root / name))
        done = subprocess.run([sys.executable, *(command or (str(BUILDS),)), *paths, str(self.root / "tree"), *args],
                              capture_output=True, text=True, encoding="utf-8")
        self.assertEqual(done.returncode, 0, done.stderr)
        return done.stdout.splitlines()

    def test_each_line_scores_over_the_builds_of_its_project(self):
        self.assertEqual(self.score("", BUILDS_HEAD)[2:8], [
            "       6 call=1 target=2 both=1",
            "       2 call=0 target=2 both=0",
            "       2 call=2 target=2 both=2",
            "       1 call=1 target=1 both=0",
            "       1 call=2 target=1 both=-",
            "       1 call=2 target=1 both=1",
        ])

    def test_the_counts_name_what_the_evaluation_did_not_follow(self):
        self.assertEqual(self.score("", BUILDS_HEAD)[:2], [
            "added rows=15 pairs=7 csharp=13 other=1 unread=1",
            "projects=2 builds=9 files_without_project=1 imports_not_followed=0 projects_unread=0 builds_unknown=0 "
            "conditions_unknown=1 compile_items=0 directives_unread=2 read_empty=Missing",
        ])
        self.assertTrue(self.score("", BUILDS_HEAD, "--property", "Missing=x")[1].endswith(" read_empty=-"))
        self.assertTrue(self.score("", BUILDS_HEAD, "--property", "TargetFramework=net8.0")[1].startswith(
            "projects=2 builds=6 "))
        given = "app/G.cs\tG\t2\tapp/G.cs\tG\t2\t3\t2\n"
        self.assertEqual(self.score("", given)[2], "       1 call=0 target=0 both=0")
        self.assertEqual(self.score("", given, "--property", "Missing=x")[2], "       1 call=2 target=2 both=2")

    def test_rows_below_2_are_listed_by_score(self):
        self.assertEqual(self.score("", BUILDS_HEAD)[8:], [
            "call=2 target=1 both=- 2 lib/A.cs:5 N.A.Run -> B.Go @ loose/B.cs:3",
            "call=0 target=2 both=0 3 lib/A.cs:14 N.A.Run -> N.A.Helper @ lib/A.cs:35",
            "call=0 target=2 both=0 3 lib/A.cs:29 N.A.Run -> N.A.Helper @ lib/A.cs:35",
            "call=1 target=1 both=0 3 lib/A.cs:10 N.A.Run -> N.A.Fast @ lib/A.cs:33",
            "call=1 target=2 both=1 3 app/C.cs:9 C.Bad -> C.Own @ app/C.cs:3",
            "call=1 target=2 both=1 3 lib/A.cs:7 N.A.Run -> N.A.Helper @ lib/A.cs:35",
            "call=1 target=2 both=1 3 lib/A.cs:12 N.A.Run -> N.A.Helper @ lib/A.cs:35",
            "call=1 target=2 both=1 3 lib/A.cs:17 N.A.Run -> N.A.Helper @ lib/A.cs:35",
            "call=1 target=2 both=1 3 lib/A.cs:23 N.A.Run -> N.A.Helper @ lib/A.cs:35",
            "call=1 target=2 both=1 3 lib/A.cs:26 N.A.Run -> N.A.Helper @ lib/A.cs:35",
            "call=2 target=1 both=1 3 app/C.cs:3 C.Own -> C.Dbg @ app/C.cs:6",
        ])
        self.assertEqual(self.score("", BUILDS_HEAD, "--top", "1")[8:], [
            "call=2 target=1 both=- 2 lib/A.cs:5 N.A.Run -> B.Go @ loose/B.cs:3",
            "(10 more rows scored below 2)",
        ])
        sites = "lib/A.cs\tN.A.Run\t5\tloose/B.cs\tB.Go\t3\t3\t5\tcall\tmethod\n"
        self.assertEqual(self.score("", sites)[2:], [
            "       1 call=2 target=1 both=-",
            "call=2 target=1 both=- 3 lib/A.cs:5 N.A.Run -> call B.Go @ loose/B.cs:3",
        ])

    def test_removed_and_moved_read_their_own_pools(self):
        self.assertEqual(self.score(BUILDS_HEAD, "", "--show", "removed")[0],
                         "removed rows=15 pairs=7 csharp=13 other=1 unread=1")
        moved = self.score(CALLS.replace("\t3\t", "\t2\t"), BUILDS_HEAD, "--show", "moved")
        self.assertEqual(moved[0], "moved rows=9 pairs=1 csharp=9 other=0 unread=0")
        self.assertEqual(moved[2:5], ["       5 call=1 target=2 both=1", "       2 call=0 target=2 both=0",
                                      "       2 call=2 target=2 both=2"])

    def test_framework_symbols_come_from_the_sdk_and_its_table(self):
        self.write((
            ("old/Old.csproj", "<Project><PropertyGroup><TargetFramework>net48</TargetFramework></PropertyGroup>"
                               "</Project>\n"),
            ("old/O.cs", "#if NETFRAMEWORK\nclass O {}\n#endif\n"),
            ("new/New.csproj", '<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net481'
                               "</TargetFramework></PropertyGroup></Project>\n"),
            ("new/N.cs", "#if NET48_OR_GREATER\nclass N {}\n#endif\n#if NET481_OR_GREATER\nclass M {}\n#endif\n"
                         "#if TRACE\nclass T {}\n#endif\n"),
            ("core/Core.csproj", '<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>netcoreapp3.1'
                                 "</TargetFramework></PropertyGroup></Project>\n"),
            ("core/C.cs", "#if NETCOREAPP3_1_OR_GREATER\nclass C {}\n#endif\n"
                          "#if NET5_0_OR_GREATER\nclass D {}\n#endif\n"),
        ))
        head = "new/N.cs\tN\t2\told/O.cs\tO\t2\t3\t2\nnew/N.cs\tM\t5\tnew/N.cs\tN\t2\t3\t5\n"
        self.assertEqual(self.score("", head)[2:4], ["       1 call=1 target=2 both=1",
                                                     "       1 call=2 target=0 both=-"])
        self.assertEqual(self.score("", "new/N.cs\tT\t8\tnew/N.cs\tT\t8\t3\t8\n")[2], "       1 call=1 target=1 both=1")
        core = "core/C.cs\tC\t2\tcore/C.cs\tD\t5\t3\t2\n"
        self.assertEqual(self.score("", core)[2], "       1 call=2 target=0 both=0")

    def test_each_framework_that_may_build_counts_and_an_undone_define_scores_0(self):
        self.write((
            ("opt/Opt.csproj", '<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup>'
                               "<TargetFrameworks>net8.0</TargetFrameworks>"
                               "<TargetFrameworks Condition=\"Exists('x')\">net8.0;net472</TargetFrameworks>"
                               "</PropertyGroup></Project>\n"),
            ("opt/P.cs", "#if NET8_0_OR_GREATER\nclass P {}\n#endif\n"),
            ("opt/D.cs", "#define GONE\n#undef GONE\nclass D {\n#if GONE\n    void Never() {}\n#endif\n}\n"),
            ("two/Two.csproj", '<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup>'
                               "<TargetFramework>net8.0</TargetFramework>"
                               "<TargetFramework Condition=\"Exists('x')\">net9.0</TargetFramework></PropertyGroup>"
                               "</Project>\n"),
            ("two/T.cs", "#if NET\nclass T {}\n#endif\n#if NET9_0\nclass U {}\n#endif\n"),
            ("opt/Q.cs", "#if true\n#if false\nclass Q {}\n#endif\nclass R {}\n#endif\n"
                         "#if false\n#if true\nclass S {}\n#endif\n#else\nclass T {}\n#endif\n"),
            ("mix/Mix.csproj", '<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup>'
                               "<TargetFrameworks>net8.0;net472</TargetFrameworks>"
                               "<TargetFrameworks Condition=\"Exists('y')\"></TargetFrameworks></PropertyGroup>"
                               "<PropertyGroup Condition=\"'$(TargetFramework)' == 'net8.0'\">"
                               "<DefineConstants>$(DefineConstants);FAST</DefineConstants></PropertyGroup>"
                               "</Project>\n"),
            ("mix/M.cs", "#if FAST\nclass M {}\n#endif\n#if NET8_0_OR_GREATER\nclass N {}\n#endif\n"),
            ("mix/K.cs", "#if NETFRAMEWORK\nclass K {}\n#endif\n"),
        ))
        head = "opt/D.cs\tD.Never\t5\topt/P.cs\tP\t2\t3\t5\ntwo/T.cs\tT\t2\ttwo/T.cs\tU\t5\t3\t2\n"
        self.assertEqual(self.score("", head)[2:], [
            "       1 call=0 target=1 both=0",
            "       1 call=2 target=1 both=1",
            "call=0 target=1 both=0 3 opt/D.cs:5 D.Never -> P @ opt/P.cs:2",
            "call=2 target=1 both=1 3 two/T.cs:2 T -> U @ two/T.cs:5",
        ])
        nested = "opt/Q.cs\tQ\t3\topt/Q.cs\tR\t5\t3\t3\nopt/Q.cs\tS\t9\topt/Q.cs\tT\t12\t3\t9\n"
        self.assertEqual(self.score("", nested)[2], "       2 call=0 target=2 both=0")
        mixed = "mix/M.cs\tM\t2\tmix/M.cs\tN\t5\t3\t2\n"
        self.assertEqual(self.score("", mixed)[2], "       1 call=1 target=1 both=1")
        self.assertEqual(self.score("", mixed, "--property", "TargetFramework=net8.0")[2],
                         "       1 call=2 target=2 both=2")
        apart = "mix/K.cs\tK\t2\tmix/M.cs\tM\t2\t3\t2\n"
        self.assertEqual(self.score("", apart)[2], "       1 call=1 target=1 both=0")

    def test_targets_platforms_and_what_the_evaluation_cannot_read(self):
        sdk = '<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>'
        self.write((
            ("win/Win.csproj", sdk + "net8.0-windows10.0.19041.0</TargetFramework></PropertyGroup>"
                               '<ItemGroup><Compile Remove="Old.cs" /></ItemGroup></Project>\n'),
            ("win/Directory.Build.targets", "<Project><PropertyGroup><DefineConstants>$(DefineConstants);LATE"
                                            "</DefineConstants></PropertyGroup></Project>\n"),
            ("win/W.cs", "#if WINDOWS && LATE\nclass A {}\n#endif\n#if NET8_0_WINDOWS\nclass B {}\n#endif\n"),
            ("odd/Odd.csproj", sdk + "net8.0</TargetFramework>"
                               "<DisableImplicitFrameworkDefines Condition=\"Exists('x')\">true"
                               "</DisableImplicitFrameworkDefines></PropertyGroup></Project>\n"),
            ("odd/O.cs", "#if NET\nclass O {}\n#endif\n"),
            ("bad/Bad.csproj", "<Project>\n"),
            ("bad/E.cs", "class E {}\n"),
            ("lost/Lost.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\">"
                                 "<PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup>"
                                 "<Import Project=\"$([MSBuild]::GetPathOfFileAbove('x.props'))\" />"
                                 "<Import Project=\"$([MSBuild]::GetPathOfFileAbove('x.props'))\" />"
                                 "</Project>\n"),
            ("lost/L.cs", "#if FEATURE\nclass L {}\n#endif\n#if NET8_0_OR_GREATER\nclass M {}\n#endif\n"
                          "#if NETFRAMEWORK\nclass K {}\n#endif\n#if NET8_0_WINDOWS\nclass N {}\n#endif\n"),
            ("pair/One.csproj", "<Project><PropertyGroup><DefineConstants>ONE</DefineConstants></PropertyGroup>"
                                "</Project>\n"),
            ("pair/Two.csproj", "<Project><PropertyGroup><DefineConstants>TWO</DefineConstants></PropertyGroup>"
                                "</Project>\n"),
            ("pair/P.cs", "#if ONE\nclass P {}\n#endif\n"),
        ))
        head = ("win/W.cs\tA\t2\twin/W.cs\tB\t5\t3\t2\nodd/O.cs\tO\t2\tbad/E.cs\tE\t1\t3\t2\n"
                "lost/L.cs\tL\t2\tlost/L.cs\tM\t5\t3\t2\npair/P.cs\tP\t2\tpair/P.cs\tP\t2\t3\t2\n")
        self.assertEqual(self.score("", head)[1:5], [
            "projects=6 builds=10 files_without_project=0 imports_not_followed=2 projects_unread=1 builds_unknown=4 "
            "conditions_unknown=1 compile_items=1 directives_unread=0 read_empty=-",
            "       2 call=1 target=1 both=1",
            "       1 call=1 target=2 both=-",
            "       1 call=2 target=1 both=1",
        ])
        stale = "lost/L.cs\tK\t8\tlost/L.cs\tK\t8\t3\t8\n"
        self.assertEqual(self.score("", stale, "--property", "DefineConstants=X")[2], "       1 call=1 target=1 both=1")
        hyphen = "lost/L.cs\tN\t11\tlost/L.cs\tN\t11\t3\t11\n"
        self.assertEqual(self.score("", hyphen, "--property", "DefineConstants=X")[2],
                         "       1 call=1 target=1 both=1")

    def test_the_router_runs_it_and_refuses_a_negative_top(self):
        command = (str(BUILDS.parent.parent / "harness"), "edges", "builds")
        lines = self.score("", BUILDS_HEAD, "--top", "0", command=command)
        self.assertEqual(lines[-1], "(11 more rows scored below 2)")
        self.assertEqual([line for line in lines if line.startswith("call=")], [])
        done = subprocess.run([sys.executable, str(BUILDS), "a", "b", "c", "--top", "-1"], capture_output=True,
                              text=True, encoding="utf-8")
        self.assertEqual(done.returncode, 2)
        self.assertIn("--top takes 0 or more", done.stderr)
        for spelled, error in (("Missing", "takes NAME=VALUE"), ("=x", "takes NAME=VALUE"),
                               ("Configuration=Release", "cannot set Configuration")):
            done = subprocess.run([sys.executable, str(BUILDS), "a", "b", "c", "--property", spelled],
                                  capture_output=True, text=True, encoding="utf-8")
            self.assertEqual(done.returncode, 2)
            self.assertIn("--property " + error, done.stderr)


REACH = Path(__file__).resolve().parent / "reach.py"
REACH_TREE = {
    "src/main.c": '#include "util.h"\n#include "../lib/missing.h"\n#include <stdio.h>\n#include "wrap.h"\n'
                  "int main(void) { return 0; }\n",
    "src/wrap.h": '#include "mid.h"\n',
    "src/mid.h": '#include "core.h"\n',
    "src/util.h": '#include "core.h"\n#include "lib/deep.h"\nvoid helper(void);\n',
    "src/core.h": "int core_fn(void);\n",
    "src/api.h": "static inline int api_call(void) { return core_fn(); }\n",
    "src/impl.c": '#include "util.h"\n#include "api.h"\nint impl_fn(void) { return api_call(); }\n',
    "lib/missing.h": '#include "deep.h"\nint gone_fn(void);\n',
    "lib/deep.h": "int deep_fn(void);\n",
    "src/glue.h": '#include "api.h"\n',
    "src/top.c": '#include "glue.h"\n#include "util.h"\n',
    "other/far.c": '#include <stdio.h>\n#include_next <limits.h>\n#import "nowhere.h"\n#include "gen.h"\n'
                   "int far(void) { return core_fn(); }\n",
}
REACH_INCLUDES = "".join(f"{includer}\tincludes\t0\t{included}\tfile\t0\t0\t0\n" for includer, included in (
    ("src/main.c", "src/util.h"),
    ("src/main.c", "src/wrap.h"),
    ("src/wrap.h", "src/mid.h"),
    ("src/mid.h", "src/core.h"),
    ("src/util.h", "src/core.h"),
    ("src/impl.c", "src/util.h"),
    ("src/impl.c", "src/api.h"),
    ("src/glue.h", "src/api.h"),
    ("src/top.c", "src/glue.h"),
    ("src/top.c", "src/util.h"),
    ("other/far.c", "other/gen.h"),
    ("lib/missing.h", "lib/deep.h"),
))
REACH_BASE = "src/main.c\tmain\t4\tsrc/util.h\thelper\t2\t3\t4\n"
REACH_HEAD = REACH_BASE + (
    "src/main.c\tmain\t4\tsrc/main.c\tlocal\t9\t3\t4\n"
    "src/main.c\tmain\t4\tsrc/core.h\tcore_fn\t1\t2\t4\n"
    "src/api.h\tapi_call\t1\tsrc/core.h\tcore_fn\t1\t2\t1\n"
    "src/main.c\tmain\t4\tlib/missing.h\tgone_fn\t2\t1\t4\n"
    "src/main.c\tmain\t4\tlib/deep.h\tdeep_fn\t1\t1\t4\n"
    "other/far.c\tfar\t2\tsrc/core.h\tcore_fn\t1\t1\t2\n"
)


class Reach(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="edges-selftest.")
        self.addCleanup(held.cleanup)
        self.root = Path(held.name)
        for name, text in REACH_TREE.items():
            (self.root / name).parent.mkdir(parents=True, exist_ok=True)
            (self.root / name).write_text(text, encoding="utf-8")

    def reach(self, *args, base=REACH_BASE, head=REACH_HEAD, command=None):
        paths = []
        for name, text in (("base.tsv", base), ("head.tsv", head), ("includes.tsv", REACH_INCLUDES)):
            path = self.root / name
            path.write_text(text, encoding="utf-8")
            paths.append(str(path))
        done = subprocess.run([sys.executable, *(command or (str(REACH),)), *paths, *args], capture_output=True,
                              text=True, encoding="utf-8")
        self.assertEqual(done.returncode, 0, done.stderr)
        return done.stdout.splitlines()

    def test_each_pair_lands_in_one_class(self):
        self.assertEqual(self.reach(), [
            "added pairs=6 same_file=1 reached=1 via_includer=1 unreached=3"
            " (no --root: the unresolved includes were not read)",
        ])

    def test_root_tallies_the_unresolved_includes_that_would_reach_the_callee(self):
        self.assertEqual(self.reach("--root", str(self.root)), [
            "added pairs=6 same_file=1 reached=1 via_includer=1 unreached=3 would=2 unread_files=1",
            "unresolved includes that would reach a callee's file: 2, by the unreached pairs each serves",
            '       2 src/main.c:2 #include "../lib/missing.h"',
            '       1 src/util.h:2 #include "lib/deep.h"',
        ])

    def test_top_names_the_directives_it_leaves_out(self):
        self.assertEqual(self.reach("--root", str(self.root), "--top", "0")[1:], [
            "unresolved includes that would reach a callee's file: 2, by the unreached pairs each serves",
            "(2 more)",
        ])

    def test_a_sample_shows_each_class_with_its_chain_includer_or_directives(self):
        self.assertEqual(self.reach("--root", str(self.root), "--sample", "5")[4:], [
            "",
            "same_file: pool=1 sampled=1",
            "  3 src/main.c:4 main -> local @ src/main.c:9",
            "",
            "reached: pool=1 sampled=1",
            "  2 src/main.c:4 main -> core_fn @ src/core.h:1",
            "    chain: src/main.c -> src/util.h -> src/core.h",
            "",
            "via_includer: pool=1 sampled=1",
            "  2 src/api.h:1 api_call -> core_fn @ src/core.h:1",
            "    through src/impl.c (hops=1 above the caller's file): src/impl.c -> src/util.h -> src/core.h",
            "",
            "unreached: pool=3 sampled=3",
            "  1 other/far.c:2 far -> core_fn @ src/core.h:1",
            "    closure=2 unresolved=3",
            "  1 src/main.c:4 main -> deep_fn @ lib/deep.h:1",
            "    closure=5 unresolved=3",
            '    would: src/main.c:2 #include "../lib/missing.h"',
            '    would: src/util.h:2 #include "lib/deep.h"',
            "  1 src/main.c:4 main -> gone_fn @ lib/missing.h:2",
            "    closure=5 unresolved=3",
            '    would: src/main.c:2 #include "../lib/missing.h"',
        ])

    def test_a_sample_below_the_pool_draws_by_its_seed(self):
        for seed, drawn in (("1", "  1 other/far.c:2 far -> core_fn @ src/core.h:1"),
                            ("7", "  1 src/main.c:4 main -> deep_fn @ lib/deep.h:1")):
            lines = self.reach("--sample", "1", "--seed", seed)
            self.assertEqual(lines[lines.index("unreached: pool=3 sampled=1") + 1:], [drawn])

    def test_removed_reads_the_pairs_base_alone_holds(self):
        self.assertEqual(self.reach("--show", "removed", base=REACH_HEAD, head=REACH_BASE), [
            "removed pairs=6 same_file=1 reached=1 via_includer=1 unreached=3"
            " (no --root: the unresolved includes were not read)",
        ])

    def test_the_router_runs_it_and_refuses_a_negative_sample_or_top(self):
        command = (str(REACH.parent.parent / "harness"), "edges", "reach")
        self.assertEqual(self.reach("--root", str(self.root), command=command)[0],
                         "added pairs=6 same_file=1 reached=1 via_includer=1 unreached=3 would=2 unread_files=1")
        for flag in ("--sample", "--top"):
            done = subprocess.run([sys.executable, str(REACH), "a", "b", "c", flag, "-1"], capture_output=True,
                                  text=True, encoding="utf-8")
            self.assertEqual(done.returncode, 2)
            self.assertIn("--sample and --top take 0 or more", done.stderr)


CS_BOX = """\
namespace Shop
{
    public interface IBox<T> { void Put(T item); }
    public class Item { }
    public class Crate { }
    public class ItemBox : Crate, IBox<Item> { public void Put(Item item) { } }
    public static class BoxExtensions
    {
        public static int Count<T>(this IBox<T> box) => 0;
    }
}
"""
CS_SHELF = """\
namespace Shop
{
    public class Shelf
    {
        private IBox<Item> field;
        public IBox<Item> Property { get; set; }
        public void ByField() => field.Put(new Item());
        public int ByProperty() => Property.Count();
        public void ByParameter(IBox<Item> parameter) => parameter.Put(new Item());
        public int ByLocal()
        {
            IBox<Item> local = field;
            return local.Count();
        }
        public void ByCast(object any) => ((IBox<Item>)any).Put(new Item());
    }
}
"""
# constraint: the rows extract --rows wrote at b7b3a87e for CS_BOX, CS_SHELF, RS_LIB, GO_FILES, CPP_OUTER and CS_BIN,
# less the fields context does not read
CS_ROWS = {
    "src/Box.cs": [
        'symbol\tShop.IBox`1\t-\t3\t-\tsignature=Some("public interface IBox<T>")',
        'symbol\tShop.IBox`1.Put\t-\t3\t-\towner=Some("IBox`1")\tsignature=Some("void Put(T item)")',
        'symbol\tShop.Item\t-\t4\t-\tsignature=Some("public class Item")',
        'symbol\tShop.Crate\t-\t5\t-\tsignature=Some("public class Crate")',
        'symbol\tShop.ItemBox\t-\t6\t-\tparents=["Crate", "IBox`1"]\t'
        'signature=Some("public class ItemBox : Crate, IBox<Item>")',
        'symbol\tShop.ItemBox.Put\t-\t6\t-\towner=Some("ItemBox")\tsignature=Some("public void Put(Item item)")',
        'symbol\tShop.BoxExtensions\t-\t7\t-\tsignature=Some("public static class BoxExtensions")',
        'symbol\tShop.BoxExtensions.Count\t-\t9\t-\towner=Some("BoxExtensions")\tparents=["IBox`1"]\t'
        'signature=Some("public static int Count<T>(this IBox<T> box)")',
    ],
    "src/Shelf.cs": [
        'symbol\tShop.Shelf\t-\t3\t-\tsignature=Some("public class Shelf")',
        'symbol\tShop.Shelf.field\t-\t5\t-\towner=Some("Shelf")\tsignature=Some("private IBox<Item> field")',
        'call\tPut\tpath:IBox`1<Item>\t7\tShop.Shelf.ByField\tcalls_a_method=true\targuments=2',
        'call\tItem\t-\t7\tShop.Shelf.ByField\targuments=0',
        'call\tCount\tpath:IBox`1<Item>\t8\tShop.Shelf.ByProperty\tcalls_a_method=true\targuments=1',
        'call\tPut\tpath:IBox`1<Item>\t9\tShop.Shelf.ByParameter\tcalls_a_method=true\targuments=2',
        'call\tItem\t-\t9\tShop.Shelf.ByParameter\targuments=0',
        'call\tCount\tpath:IBox`1<Item>\t13\tShop.Shelf.ByLocal\tcalls_a_method=true\targuments=1',
        'call\tPut\tpath:IBox`1<Item>\t15\tShop.Shelf.ByCast\tcalls_a_method=true\targuments=2',
        'call\tItem\t-\t15\tShop.Shelf.ByCast\targuments=0',
        'use\tfield\t-\t7\tShop.Shelf.ByField\taccess=Read',
    ],
    "rs/lib.rs": [
        'symbol\touter\t-\t1\t-\tsignature=Some("pub fn outer() -> u8")',
        'symbol\tinner\t-\t2\t-\tsignature=Some("fn inner() -> u8")',
        "local\tinner\t-\t5\touter",
    ],
    "go/put.go": ['symbol\tshop.Box.Put\t-\t3\t-\towner=Some("Box")\tsignature=Some("func (b *Box) Put()")'],
    "go/box.go": [
        "symbol\tshop.Box\t-\t3\t-",
        'symbol\tshop.Fill\t-\t5\t-\tsignature=Some("func Fill(b *Box)")',
        "call\tPut\tpath:Box\t5\tshop.Fill\targuments=0",
    ],
    "cpp/outer.cpp": [
        "symbol\tns::Outer\t-\t2\t-",
        'symbol\tOuter::make\t-\t3\t-\towner=Some("Outer")\tsignature=Some("static int make()")',
        'symbol\tbuild\t-\t6\t-\tsignature=Some("int build()")',
        "call\tns::Outer<int>::make\t-\t6\tbuild\targuments=0",
    ],
    "cs/Bin.cs": [
        'symbol\tYard.Bin\t-\t3\t-\tsignature=Some("public record Bin(int Size)")',
        'symbol\tYard.Bin.Size\t-\t3\t-\towner=Some("Bin")\tsignature=Some("int Size")',
        'symbol\tYard.Bin.Bin\t-\t3\t-\towner=Some("Bin")\tsignature=Some("public Bin() : this(0)")',
        'symbol\tYard.Use\t-\t4\t-\tsignature=Some("public class Use")',
        'symbol\tYard.Use.Fill\t-\t6\t-\towner=Some("Use")\tsignature=Some("public object Fill()")',
        "call\tBin\tpath:this\t3\tYard.Bin.Bin\targuments=2",
        "call\tBin\t-\t6\tYard.Use.Fill\targuments=0",
    ],
}
# constraint: the rows and pairs the extract and edges bins wrote at b7b3a87e for RS_LIB and GO_FILES, each tree alone
RS_LIB = "pub fn outer() -> u8 {\n    fn inner() -> u8 {\n        1\n    }\n    inner()\n}\n"
GO_FILES = {"go/put.go": "package shop\n\nfunc (b *Box) Put() {}\n",
            "go/box.go": "package shop\n\ntype Box struct{}\n\nfunc Fill(b *Box) { b.Put() }\n"}
LOCAL_AND_GO = (
    "rs/lib.rs\touter\t1\trs/lib.rs\tinner\t2\t80\t5\tfunc\n"
    "go/box.go\tshop.Fill\t5\tgo/put.go\tshop.Box.Put\t3\t85\t5\tmethod\n"
)
# constraint: the pairs the edges bin dumped at b7b3a87e for CPP_OUTER and CS_BIN, each tree alone
CPP_OUTER = ("namespace ns {\ntemplate <typename T> struct Outer {\n    static int make() { return 1; }\n};\n}\n"
             "int build() { return ns::Outer<int>::make(); }\n")
CS_BIN = ("namespace Yard\n{\n    public record Bin(int Size) { public Bin() : this(0) { } }\n"
          "    public class Use\n    {\n        public object Fill() => new Bin();\n    }\n}\n")
TEMPLATE_AND_RECORD = (
    "cpp/outer.cpp\tbuild\t6\tcpp/outer.cpp\tOuter::make\t3\t88\t6\tmethod\n"
    "cs/Bin.cs\tYard.Use.Fill\t6\tcs/Bin.cs\tYard.Bin\t3\t80\t6\tclass\n"
    "cs/Bin.cs\tYard.Use.Fill\t6\tcs/Bin.cs\tYard.Bin.Bin\t3\t80\t6\tmethod\n"
)
CS_STAND_IN = """import sys
ROWS = {rows!r}
with open(__file__ + ".runs", "a", encoding="utf-8") as runs:
    runs.write(" ".join(sys.argv[1:]) + "\\n")
for path in sys.argv[2:]:
    for row in ROWS.get(path, []):
        print(path + "\\t" + row)
"""
# constraint: the pairs the edges bin dumped for CS_BOX and CS_SHELF at b7b3a87e
CS_EDGES = (
    "src/Shelf.cs\tShop.Shelf.ByField\t7\tsrc/Box.cs\tShop.IBox`1.Put\t3\t85\t7\tmethod\n"
    "src/Shelf.cs\tShop.Shelf.ByField\t7\tsrc/Box.cs\tShop.Item\t4\t95\t7\tclass\n"
    "src/Shelf.cs\tShop.Shelf.ByField\t7\tsrc/Box.cs\tShop.ItemBox.Put\t6\t85\t7\tmethod\n"
    "src/Shelf.cs\tShop.Shelf.ByProperty\t8\tsrc/Box.cs\tShop.BoxExtensions.Count\t9\t60\t8\tmethod\n"
    "src/Shelf.cs\tShop.Shelf.ByParameter\t9\tsrc/Box.cs\tShop.IBox`1.Put\t3\t85\t9\tmethod\n"
    "src/Shelf.cs\tShop.Shelf.ByParameter\t9\tsrc/Box.cs\tShop.Item\t4\t95\t9\tclass\n"
    "src/Shelf.cs\tShop.Shelf.ByParameter\t9\tsrc/Box.cs\tShop.ItemBox.Put\t6\t85\t9\tmethod\n"
    "src/Shelf.cs\tShop.Shelf.ByLocal\t10\tsrc/Box.cs\tShop.BoxExtensions.Count\t9\t60\t13\tmethod\n"
    "src/Shelf.cs\tShop.Shelf.ByCast\t15\tsrc/Box.cs\tShop.IBox`1.Put\t3\t85\t15\tmethod\n"
    "src/Shelf.cs\tShop.Shelf.ByCast\t15\tsrc/Box.cs\tShop.Item\t4\t95\t15\tclass\n"
    "src/Shelf.cs\tShop.Shelf.ByCast\t15\tsrc/Box.cs\tShop.ItemBox.Put\t6\t85\t15\tmethod\n"
)
CS_CLASSES = "".join(row + "\n" for row in CS_EDGES.splitlines() if row.endswith("\tclass"))
CS_GONE = (
    "src/Gone.cs\tShop.Gone.Run\t3\tsrc/Box.cs\tShop.Item\t4\t95\t4\tclass\n"
    "src/Shelf.cs\tShop.Shelf.ByField\t7\tsrc/Box.cs\tShop.Crate\t5\t70\t7\tclass\n"
    "src/Shelf.cs\tShop.Shelf.ByLocal\t10\tsrc/Gone.cs\tShop.Gone\t1\t50\t12\tclass\n"
    "src/Shelf.cs\tShop.Shelf.ByCast\t15\tsrc/Box.cs\tShop.Moved\t5\t50\t15\tclass\n"
    "src/Shelf.cs\tShop.Shelf.ByField\t7\tsrc/Shelf.cs\tShop.Shelf.field\t5\t95\t7\tread\tfield\n"
)
PUT_ON_ITEM_BOX = [
    "> call Put receiver path:IBox`1<Item>",
    '> target Shop.ItemBox.Put signature=Some("public void Put(Item item)") parents=[]',
    '> owner Shop.ItemBox signature=Some("public class ItemBox : Crate, IBox<Item>") parents=["Crate", "IBox`1"]',
]
COUNT_ON_THE_BOX = [
    "> call Count receiver path:IBox`1<Item>",
    '> target Shop.BoxExtensions.Count signature=Some("public static int Count<T>(this IBox<T> box)") '
    'parents=["IBox`1"]',
    '> owner Shop.BoxExtensions signature=Some("public static class BoxExtensions") parents=[]',
]


def sampled_blocks(lines):
    """Each sampled pair's line with the lines printed under it, stripped."""
    blocks, pair = {}, None
    for line in lines:
        if line.startswith("      ") and pair:
            blocks[pair].append(line.strip())
        elif " -> " in line:
            pair = line
            blocks[pair] = []
    return blocks


@unittest.skipIf(os.name == "nt", "the stand-in runs by its shebang line")
class Context(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="edges-selftest.")
        self.addCleanup(held.cleanup)
        self.root = Path(held.name)
        self.tree = self.root / "tree"
        for rel, text in (("src/Box.cs", CS_BOX), ("src/Shelf.cs", CS_SHELF)):
            (self.tree / rel).parent.mkdir(parents=True, exist_ok=True)
            (self.tree / rel).write_text(text, encoding="utf-8")
        self.bin = self.root / "extract"
        self.bin.write_text(f"#!{sys.executable}\n" + CS_STAND_IN.format(rows=CS_ROWS), encoding="utf-8")
        self.bin.chmod(0o755)

    def dumps(self, base, head):
        (self.root / "base.tsv").write_text(base, encoding="utf-8")
        (self.root / "head.tsv").write_text(head, encoding="utf-8")
        return str(self.root / "base.tsv"), str(self.root / "head.tsv")

    def run_script(self, script, *args, cwd=None):
        done = subprocess.run([sys.executable, str(script), *args], capture_output=True, encoding="utf-8", cwd=cwd)
        self.assertEqual(done.returncode, 0, done.stderr)
        return done.stdout.splitlines()

    def runs(self):
        return Path(f"{self.bin}.runs").read_text(encoding="utf-8").splitlines()

    def test_delta_shows_the_receiver_target_and_owner_of_each_receiver_form(self):
        lines = self.run_script(DELTA, *self.dumps(CS_CLASSES, CS_EDGES), "--sample", "99", "--brief", "--root",
                                str(self.tree), "--context", self.bin.name, cwd=self.root)
        blocks = sampled_blocks(lines)
        self.assertEqual(len(blocks), 8)
        for pair, written, shown in (
            (" 85 src/Shelf.cs:7 Shop.Shelf.ByField -> Shop.ItemBox.Put @ src/Box.cs:6",
             "public void ByField() => field.Put(new Item());", PUT_ON_ITEM_BOX),
            (" 85 src/Shelf.cs:9 Shop.Shelf.ByParameter -> Shop.ItemBox.Put @ src/Box.cs:6",
             "public void ByParameter(IBox<Item> parameter) => parameter.Put(new Item());", PUT_ON_ITEM_BOX),
            (" 85 src/Shelf.cs:15 Shop.Shelf.ByCast -> Shop.ItemBox.Put @ src/Box.cs:6",
             "public void ByCast(object any) => ((IBox<Item>)any).Put(new Item());", PUT_ON_ITEM_BOX),
            (" 60 src/Shelf.cs:8 Shop.Shelf.ByProperty -> Shop.BoxExtensions.Count @ src/Box.cs:9",
             "public int ByProperty() => Property.Count();", COUNT_ON_THE_BOX),
            (" 60 src/Shelf.cs:13 Shop.Shelf.ByLocal -> Shop.BoxExtensions.Count @ src/Box.cs:9",
             "return local.Count();", COUNT_ON_THE_BOX),
        ):
            self.assertEqual(blocks[pair], [f"| {written}", *shown])
        self.assertEqual(blocks[" 85 src/Shelf.cs:9 Shop.Shelf.ByParameter -> Shop.IBox`1.Put @ src/Box.cs:3"][1:], [
            "> call Put receiver path:IBox`1<Item>",
            '> target Shop.IBox`1.Put signature=Some("void Put(T item)") parents=[]',
            '> owner Shop.IBox`1 signature=Some("public interface IBox<T>") parents=[]',
        ])
        self.assertEqual(self.runs(), ["--rows src/Box.cs src/Shelf.cs"])

    def test_delta_runs_the_bin_on_200_files_at_a_time(self):
        callers = [f"many/{number:03}.cs" for number in range(201)]
        for caller in callers:
            (self.tree / caller).parent.mkdir(exist_ok=True)
            (self.tree / caller).write_text("class C { }\n", encoding="utf-8")
        head = "".join(f"{caller}\tC.Run\t1\tsrc/Box.cs\tShop.Item\t4\t95\t1\tclass\n" for caller in callers)
        lines = self.run_script(DELTA, *self.dumps("", head), "--sample", "999", "--brief", "--root", str(self.tree),
                                "--context", str(self.bin))
        blocks = sampled_blocks(lines)
        self.assertEqual(len(blocks), 201)
        for pair, shown in blocks.items():
            self.assertEqual(shown, ["| class C { }", f"> call: none at {pair.split(' ')[2]}",
                                     '> target Shop.Item signature=Some("public class Item") parents=[]'])
        self.assertEqual([run.split(" ")[1:] for run in self.runs()],
                         [callers[:200], [callers[200], "src/Box.cs"]])

    def test_delta_shows_a_local_call_and_an_owner_its_target_file_does_not_declare(self):
        (self.tree / "rs").mkdir()
        (self.tree / "rs/lib.rs").write_text(RS_LIB, encoding="utf-8")
        for rel, text in GO_FILES.items():
            (self.tree / rel).parent.mkdir(exist_ok=True)
            (self.tree / rel).write_text(text, encoding="utf-8")
        lines = self.run_script(DELTA, *self.dumps("", LOCAL_AND_GO), "--sample", "9", "--brief", "--root",
                                str(self.tree), "--context", str(self.bin))
        self.assertEqual(sampled_blocks(lines), {
            " 80 rs/lib.rs:5 outer -> inner @ rs/lib.rs:2": [
                "| inner()",
                "> local inner receiver -",
                '> target inner signature=Some("fn inner() -> u8") parents=[]',
            ],
            " 85 go/box.go:5 shop.Fill -> shop.Box.Put @ go/put.go:3": [
                "| func Fill(b *Box) { b.Put() }",
                "> call Put receiver path:Box",
                '> target shop.Box.Put signature=Some("func (b *Box) Put()") parents=[]',
                "> owner shop.Box: not declared in go/put.go",
            ],
        })

    def test_delta_names_a_scoped_template_call_and_a_constructor_on_its_type_line(self):
        for rel, text in (("cpp/outer.cpp", CPP_OUTER), ("cs/Bin.cs", CS_BIN)):
            (self.tree / rel).parent.mkdir(exist_ok=True)
            (self.tree / rel).write_text(text, encoding="utf-8")
        lines = self.run_script(DELTA, *self.dumps("", TEMPLATE_AND_RECORD), "--sample", "9", "--brief", "--root",
                                str(self.tree), "--context", str(self.bin))
        self.assertEqual(sampled_blocks(lines), {
            " 88 cpp/outer.cpp:6 build -> Outer::make @ cpp/outer.cpp:3": [
                "| int build() { return ns::Outer<int>::make(); }",
                "> call ns::Outer<int>::make receiver -",
                '> target Outer::make signature=Some("static int make()") parents=[]',
                "> owner Outer signature=None parents=[]",
            ],
            " 80 cs/Bin.cs:6 Yard.Use.Fill -> Yard.Bin @ cs/Bin.cs:3": [
                "| public object Fill() => new Bin();",
                "> call Bin receiver -",
                '> target Yard.Bin signature=Some("public record Bin(int Size)") parents=[]',
            ],
            " 80 cs/Bin.cs:6 Yard.Use.Fill -> Yard.Bin.Bin @ cs/Bin.cs:3": [
                "| public object Fill() => new Bin();",
                "> call Bin receiver -",
                '> target Yard.Bin.Bin signature=Some("public Bin() : this(0)") parents=[]',
                '> owner Yard.Bin signature=Some("public record Bin(int Size)") parents=[]',
            ],
        })

    def test_delta_says_what_the_extraction_does_not_hold(self):
        (self.tree / "src/Inc.h").write_text("int x;\n", encoding="utf-8")
        includes = "src/Box.cs\tincludes\t0\tsrc/Inc.h\tfile\t0\t0\t0\n"
        lines = self.run_script(DELTA, *self.dumps(CS_EDGES + CS_GONE + includes, CS_EDGES), "--show", "removed",
                                "--sample", "99", "--brief", "--root", str(self.tree), "--context", str(self.bin))
        self.assertEqual(sampled_blocks(lines), {
            "  0 src/Box.cs:0 includes -> file @ src/Inc.h:0": ["| ?"],
            " 95 src/Gone.cs:4 Shop.Gone.Run -> Shop.Item @ src/Box.cs:4": [
                "| ?",
                "> src/Gone.cs: no such file under the root",
                '> target Shop.Item signature=Some("public class Item") parents=[]',
            ],
            " 70 src/Shelf.cs:7 Shop.Shelf.ByField -> Shop.Crate @ src/Box.cs:5": [
                "| public void ByField() => field.Put(new Item());",
                "> call Put receiver path:IBox`1<Item> (not Crate)",
                "> call Item receiver - (not Crate)",
                '> target Shop.Crate signature=Some("public class Crate") parents=[]',
            ],
            " 50 src/Shelf.cs:12 Shop.Shelf.ByLocal -> Shop.Gone @ src/Gone.cs:1": [
                "| IBox<Item> local = field;",
                "> call: none at src/Shelf.cs:12",
                "> src/Gone.cs: no such file under the root",
            ],
            " 50 src/Shelf.cs:15 Shop.Shelf.ByCast -> Shop.Moved @ src/Box.cs:5": [
                "| public void ByCast(object any) => ((IBox<Item>)any).Put(new Item());",
                "> call Put receiver path:IBox`1<Item> (not Moved)",
                "> call Item receiver - (not Moved)",
                "> target: no definition of Moved at src/Box.cs:5",
            ],
            " 95 src/Shelf.cs:7 Shop.Shelf.ByField -> read Shop.Shelf.field @ src/Shelf.cs:5": [
                "| public void ByField() => field.Put(new Item());",
                "> use field receiver -",
                '> target Shop.Shelf.field signature=Some("private IBox<Item> field") parents=[]',
                '> owner Shop.Shelf signature=Some("public class Shelf") parents=[]',
            ],
        })
        self.assertEqual(self.runs(), ["--rows src/Box.cs src/Shelf.cs"])

    def test_pooled_runs_the_bin_on_each_tree_and_prints_what_delta_prints(self):
        shutil.copytree(self.tree, self.root / "other")
        logged = "import os\nopen(__file__ + '.cwd', 'a').write(os.getcwd() + '\\n')\n"
        self.bin.write_text(f"#!{sys.executable}\n{logged}" + CS_STAND_IN.format(rows=CS_ROWS), encoding="utf-8")
        base, head = self.dumps(CS_CLASSES, CS_EDGES)
        lines = self.run_script(POOLED, f"{base}={head}@{self.tree}", f"{base}={head}@{self.root / 'other'}",
                                "--sample", "99", "--target-decl", "[(]this ", "--context", str(self.bin))
        blocks = sampled_blocks(lines)
        self.assertEqual(len(blocks), 4)
        for tree in ("tree", "other"):
            for caller, written in (("8 Shop.Shelf.ByProperty", "public int ByProperty() => Property.Count();"),
                                    ("13 Shop.Shelf.ByLocal", "return local.Count();")):
                pair = f"[{tree}]  60 src/Shelf.cs:{caller} -> Shop.BoxExtensions.Count @ src/Box.cs:9"
                self.assertEqual(blocks[f"{pair}  was: nothing at that line"], [f"| {written}", *COUNT_ON_THE_BOX])
        self.assertEqual(self.runs(), ["--rows src/Box.cs src/Shelf.cs"] * 2)
        ran_in = Path(f"{self.bin}.cwd").read_text(encoding="utf-8").splitlines()
        self.assertEqual(sorted(Path(cwd).resolve() for cwd in ran_in),
                         sorted([self.tree.resolve(), (self.root / "other").resolve()]))

    def test_pooled_runs_the_bin_on_no_file_of_an_includes_pair(self):
        (self.tree / "src/Inc.h").write_text("int x;\n", encoding="utf-8")
        base, head = self.dumps("", "src/Box.cs\tincludes\t0\tsrc/Inc.h\tfile\t0\t0\t0\n" + CS_CLASSES)
        self.run_script(POOLED, f"{base}={head}@{self.tree}", "--sample", "99", "--context", str(self.bin))
        self.assertEqual(self.runs(), ["--rows src/Box.cs src/Shelf.cs"])


class ContextNeedsARoot(Tree):
    def test_delta_and_pooled_refuse_context_without_a_root(self):
        base, head = self.write("base.tsv", POOLED_BASE), self.write("head.tsv", POOLED_HEAD)
        for command, refusal in (([DELTA, base, head, "--sample", "1"], "--context reads the sampled pairs' files"),
                                 ([POOLED, f"{base}={head}"], f"--context needs a root: {base}={head}")):
            done = subprocess.run([sys.executable, *map(str, command), "--context", "extract"], capture_output=True,
                                  encoding="utf-8")
            self.assertEqual(done.returncode, 2)
            self.assertIn(refusal, done.stderr)


class Usage(unittest.TestCase):
    def test_declsite_and_passed_print_their_usage_short_of_their_arguments(self):
        router = str(DELTA.parent.parent / "harness")
        for action in ("declsite", "passed"):
            for args in ((), ("pooled.txt",)):
                done = subprocess.run([sys.executable, router, "edges", action, *args], capture_output=True,
                                      encoding="utf-8")
                self.assertEqual((done.returncode, done.stderr),
                                 (64, f"usage: harness edges {action} <pooled-stdout> <tree>=<root>...\n"))


if __name__ == "__main__":
    unittest.main()