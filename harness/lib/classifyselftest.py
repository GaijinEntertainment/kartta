#!/usr/bin/env python3
"""usage: harness answers selftest

Runs `answers classify` over answers files and `edges` and `sites` dumps written under a temporary directory, and
checks how it sorts the calls that differ with and without --delta, and the symbols --symbols names over two pairs.
Runs `answers sample` over the answers files of two trees and the sources of one, and checks the matches it pools,
draws and prints; runs `answers get` over fixture answers files, and checks the answers it finds by a location and
the locations it names on a miss. It builds and runs no server, reads no configured tree and needs no configuration.
"""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

READER = Path(__file__).resolve().parent / "classify.py"
SITES_BASE = (
    "a.cs\tApp.Run\t3\tb.cs\tLib.Mode\t11\t100\t4\tread\tfield\n"
    "a.cs\tApp.Run\t3\tb.cs\tLib.Size\t12\t100\t4\tread\tfield\n"
)
EDGES_BASE = "a.cs\tApp.Run\t3\tb.cs\tLib.Save\t2\t100\t5\tmethod\n"
EDGES_TIP = (
    "a.cs\tApp.Run\t3\tb.cs\tLib.Save\t2\t100\t15\tfunc\n"
    "a.cs\tApp.Run\t3\tb.cs\tLib.Load\t7\t100\t6\tmethod\n"
)
SITES_TIP = (
    "a.cs\tApp.Run\t3\tb.cs\tLib.Mode\t11\t100\t9\tread\tfield\n"
    "a.cs\tApp.Else\t20\tb.cs\tLib.Load\t7\t100\t6\tread\tmethod\n"
    "a.cs\tApp.Run\t3\tb.cs\tLib.Size\t12\t100\t4\tread\tconst\n"
)
SAVE = '<ref name="Save" qn="Lib.Save" loc="b.cs:2-4" role="consumer" hops="1" at="5"/>'
# tool, args, base text, tip text
CALLS = [
    ("find_callees", {"name": "App.Run"},
     f'<callees of="App.Run" total="1">\n{SAVE}\n'
     '<unresolved name="Load" receiver="lib" at="6" miss="no_definition"/>\n</callees>',
     f'<callees of="App.Run" total="2">\n{SAVE}\n'
     '<ref name="Load" qn="Lib.Load" loc="b.cs:7-9" role="consumer" hops="1" at="6"/>\n</callees>'),
    ("find_callers", {"name": "Lib.Load"},
     '<callers of="Lib.Load" total="0"/>',
     '<callers of="Lib.Load" total="1">\n'
     '<ref name="Run" qn="App.Run" loc="a.cs:3-8" role="consumer" hops="1" at="6"/>\n</callers>'),
    ("find_references", {"name": "Lib.Mode"},
     '<references of="Lib.Mode" file="a.cs" total="0"/>',
     '<references of="Lib.Mode" file="a.cs" total="1">\n'
     '<ref name="Run" lines="3-8" role="consumer" site="read" at="2,9"/>\n</references>'),
    ("find_callees", {"name": "App.Other"},
     '<callees of="App.Other" total="0">\n'
     '<unresolved name="Load" receiver="lib" at="6" caller_loc="c.cs:1-3" miss="no_definition"/>\n</callees>',
     '<callees of="App.Other" total="1">\n'
     '<ref name="Load" qn="Lib.Load" loc="b.cs:7-9" role="consumer" confidence="likely" hops="1" at="12"/>\n'
     '</callees>'),
    ("find_callees", {"name": "App.Else"},
     '<callees of="App.Else" total="1">\n<unresolved name="Load" receiver="lib" at="6" miss="no_definition"/>\n'
     '</callees>',
     '<callees of="App.Else" total="0"/>'),
    ("find_callees", {"name": "App.Deep"},
     '<callees of="App.Deep" total="0">\n'
     '<unresolved name="Load" receiver="lib" at="6" caller_loc="a.cs:3-8" miss="no_definition"/>\n'
     '<unresolved name="lib::Load<int>" at="6" caller_loc="a.cs:3-8" miss="no_definition"/>\n</callees>',
     '<callees of="App.Deep" total="0"/>'),
    ("find_symbols", {"query": "Lib"}, '<symbols total="3"/>', '<symbols total="4"/>'),
]


SYMBOL_CALLS = CALLS + [
    ("find_call_path", {"from": "App.Main", "to": "Lib.Load"},
     '<call_path found="false"/>',
     '<call_path found="true">\n<hop name="Run" qn="App.Run" loc="a.cs:3-8" at="6"/>\n</call_path>'),
    ("read_definitions", {"names": ["Lib.Load", "Lib.Save", "Lib.Load"], "from": "a.cs"},
     '<definitions/>',
     '<definitions>\n<definition name="Load" qn="Lib.Load" loc="b.cs:7-9"/>\n</definitions>'),
    ("find_symbols", {"query": "Lib.Mode"},
     '<symbols total="0"/>',
     '<symbols total="1">\n<hit name="Mode" qn="Lib.Mode" kind="field" loc="b.cs:11"/>\n</symbols>'),
]


def answers(side, calls=CALLS):
    rows = [{"meta": {"plan": 5}}]
    for seq, (tool, args, *texts) in enumerate(calls, 1):
        key = f"{tool} {json.dumps(args, sort_keys=True)}"
        rows.append({"seq": seq, "key": key, "tool": tool, "args": args, "parents": [], "error": False, "ms": 1,
                     "text": texts[side]})
    return "".join(json.dumps(row) + "\n" for row in rows)


class Classify(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="classify-selftest.")
        self.addCleanup(held.cleanup)
        self.root = Path(held.name)

    def write(self, name, text):
        path = self.root / name
        path.write_text(text, encoding="utf-8")
        return str(path)

    def classify(self, *args, calls=CALLS, pairs=((0, 1),)):
        files = [self.write(f"{n}-{side}.jsonl", answers(side, calls)) for n, pair in enumerate(pairs) for side in pair]
        done = subprocess.run([sys.executable, str(READER), *files, *args],
                              capture_output=True, text=True, encoding="utf-8")
        self.assertEqual(done.returncode, 0, done.stderr)
        return done.stdout.splitlines()

    def deltas(self):
        return ["--delta", self.write("edges-base.tsv", EDGES_BASE), self.write("edges-tip.tsv", EDGES_TIP),
                "--delta", self.write("sites-base.tsv", SITES_BASE), self.write("sites-tip.tsv", SITES_TIP)]

    def test_a_sites_dump_without_its_kind_is_refused(self):
        legacy = self.write("legacy.tsv", "a.cs\tApp.Run\t3\tb.cs\tLib.Mode\t11\t100\t4\tread\n")
        files = [self.write(f"0-{side}.jsonl", answers(side)) for side in (0, 1)]
        done = subprocess.run([sys.executable, str(READER), *files, "--delta", legacy, legacy],
                              capture_output=True, text=True, encoding="utf-8")
        self.assertEqual(done.returncode, 1)
        self.assertIn("dump it again", done.stderr)

    def test_without_a_delta_each_call_sorts_by_what_moved(self):
        self.assertEqual(self.classify(), [
            "find_callees         added      2",
            "find_callees         counts     2",
            "find_callers         added      1",
            "find_references      added      1",
            "find_symbols         counts     1",
        ])

    def test_a_delta_marks_the_records_its_added_pairs_name_and_lists_the_rest(self):
        self.assertEqual(self.classify(*self.deltas()), [
            "find_callees         added      1",
            "find_callees         counts     1",
            "find_callees         delta      2",
            "find_callers         delta      1",
            "find_references      delta      1",
            "find_symbols         counts     1",
            "delta: 3 added pairs; lines marked: gained=3 unresolved=3; calls left=2",
            '== find_callees left=2 find_callees {"name": "App.Other"}',
            '    + <ref name="Load" qn="Lib.Load" loc="b.cs:7-9" role="consumer" at="12"',
            '    - <unresolved name="Load" receiver="lib" at="6" caller_loc="c.cs:1-3" miss="no_definition"',
            '== find_callees left=1 find_callees {"name": "App.Else"}',
            '    - <unresolved name="Load" receiver="lib" at="6" miss="no_definition"',
        ])

    def test_several_pairs_add_up_per_tool(self):
        self.assertEqual(self.classify(pairs=((0, 1), (1, 0))), [
            "find_callees         added      4",
            "find_callees         counts     2",
            "find_callees         lost       2",
            "find_callers         added      1",
            "find_callers         lost       1",
            "find_references      added      1",
            "find_references      lost       1",
            "find_symbols         counts     2",
            '== find_callees gone=1 new=1 find_callees {"name": "App.Run"}',
            '    <ref name="Load" qn="Lib.Load" loc="b.cs:7-9" role="consumer" at="6"',
            '== find_callers gone=1 new=0 find_callers {"name": "Lib.Load"}',
            '    <ref name="Run" qn="App.Run" loc="a.cs:3-8" role="consumer" at="6"',
            '== find_references gone=1 new=0 find_references {"name": "Lib.Mode"}',
            '    <ref name="Run" lines="3-8" role="consumer" site="read" at="2,9"',
            '== find_callees gone=1 new=1 find_callees {"name": "App.Other"}',
            '    <ref name="Load" qn="Lib.Load" loc="b.cs:7-9" role="consumer" at="12"',
        ])

    def test_a_call_one_pair_lacks_is_one_sided_in_that_pair_alone(self):
        files = [self.write("0-0.jsonl", answers(0)), self.write("0-1.jsonl", answers(1)),
                 self.write("1-0.jsonl", answers(0)), self.write("1-1.jsonl", answers(1, CALLS[:-1]))]
        done = subprocess.run([sys.executable, str(READER), *files], capture_output=True, text=True, encoding="utf-8")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(done.stdout.splitlines()[-2:], [
            "find_symbols         counts     1",
            "find_symbols         one-sided  1",
        ])

    def test_symbols_names_each_symbol_whose_answers_gained_a_line_in_any_pair(self):
        self.assertEqual(self.classify("--symbols", calls=SYMBOL_CALLS, pairs=((0, 1), (1, 0))), [
            "App.Deep\t1\tfind_callees",
            "App.Else\t1\tfind_callees",
            "App.Main\t1\tfind_call_path",
            "App.Other\t2\tfind_callees",
            "App.Run\t2\tfind_callees",
            "Lib.Load\t3\tfind_call_path,find_callers,read_definitions",
            "Lib.Mode\t2\tfind_references,find_symbols",
            "Lib.Save\t1\tread_definitions",
        ])

    def test_symbols_under_a_delta_names_only_the_gains_it_leaves(self):
        self.assertEqual(self.classify("--symbols", *self.deltas(), calls=SYMBOL_CALLS, pairs=((0, 1), (0, 1))), [
            "App.Other\t2\tfind_callees",
            "Lib.Load\t2\tread_definitions",
            "Lib.Mode\t2\tfind_symbols",
            "Lib.Save\t2\tread_definitions",
        ])

    def test_an_answers_file_without_its_pair_is_refused(self):
        done = subprocess.run([sys.executable, str(READER), self.write("base.jsonl", answers(0))],
                              capture_output=True, text=True, encoding="utf-8")
        self.assertEqual(done.returncode, 2)
        self.assertIn("answers files come in pairs", done.stderr)


SAMPLE_TREE = {
    "a.cs": "class App {\n  void Main() {}\n  void Run() {\n    var x = 1;\n    lib.Save();\n    lib.Load();\n  }\n}\n",
    "b.cs": "class Lib {\n  void Save() {}\n}\n",
}
LOAD = '<match lang="csharp" of="Load" qn="Lib.Load" loc="b.cs:7-9" total="{}"'
RUN_CALLS_LOAD = '<ref name="Run" qn="App.Run" loc="a.cs:3-7" role="consumer" hops="1" at="6"/>'
RUN = '<match lang="csharp" of="Run" qn="App.Run" loc="a.cs:3-7" total="{}">'
SAVE_AT_5 = '<ref name="Save" qn="Lib.Save" loc="b.cs:2-2" role="consumer" hops="1" at="5"/>'
UNBOUND_LOAD = '<unresolved name="Load" receiver="lib" at="6" miss="no_definition"/>'
BOUND_LOAD = '<ref name="Load" qn="Lib.Load" loc="b.cs:7-9" role="consumer" hops="1" at="6"/>'
MODE = '<match lang="csharp" of="Mode" qn="Lib.Mode" loc="b.cs:11" total="{}">'
MAIN_READS = '<ref name="Main" lines="2" role="consumer" site="read" at="2"/>'
RUN_READS = '<ref name="Run" lines="3-7" role="consumer" site="read" at="4"/>'
IN_RUN = '<in name="Run" kind="method" lines="3-7"/>'
SAVE_UNSURE = '<ambiguous name="Save" qn="Lib.Save" loc="b.cs:2-2" at="2"/>'
CALL_PATH = ('<call_path from="App.Run" to="Lib.Load" total="1">\n'
             '<match lang="csharp" from="App.Run" from_loc="a.cs:3-7" to="Lib.Load" to_loc="b.cs:7-9" hops="1" '
             'max_hops="5">\n'
             '<ref name="Run" qn="App.Run" loc="a.cs:3-7" at="6"/>\n</match>\n</call_path>')
# tool, args, base text, tip text
SAMPLE_CALLS = [
    ("find_callers", {"name": "Lib.Load"},
     '<callers of="Lib.Load" total="2">\n<match lang="rust" of="Load" loc="b.cs:7-9" total="0"/>\n'
     + LOAD.format(0) + '/>\n</callers>',
     '<callers of="Lib.Load" total="2">\n<match lang="rust" of="Load" loc="b.cs:7-9" total="0"/>\n'
     + LOAD.format(1) + f'>\n{RUN_CALLS_LOAD}\n</match>\n</callers>'),
    ("find_callers", {"name": "Lib.Load", "path_prefix": "b.cs"},
     f'<callers of="Lib.Load" total="1">\n{LOAD.format(0)}/>\n</callers>',
     f'<callers of="Lib.Load" total="1">\n{LOAD.format(1)}>\n{RUN_CALLS_LOAD}\n</match>\n</callers>'),
    ("find_callees", {"name": "App.Run"},
     f'<callees of="App.Run" total="1">\n{RUN.format(2)}\n{SAVE_AT_5}\n{UNBOUND_LOAD}\n</match>\n</callees>',
     f'<callees of="App.Run" total="1">\n{RUN.format(2)}\n{SAVE_AT_5}\n{BOUND_LOAD}\n</match>\n</callees>'),
    ("find_references", {"name": "Lib.Mode"},
     f'<references of="Lib.Mode" total="1">\n{MODE.format(1)}\n<file path="a.cs" total="1">\n{MAIN_READS}\n'
     '</file>\n</match>\n</references>',
     f'<references of="Lib.Mode" total="1">\n{MODE.format(2)}\n<file path="a.cs" total="2">\n{MAIN_READS}\n'
     f'{RUN_READS}\n</file>\n{SAVE_UNSURE}\n</match>\n</references>'),
    ("grep", {"pattern": "Load"},
     '<grep pattern="Load" total="1">\n<file path="a.cs" total="1">\n6:    lib.Load();\n</file>\n</grep>',
     f'<grep pattern="Load" total="1">\n<file path="a.cs" total="1">\n{IN_RUN}\n6:    lib.Load();\n</file>\n</grep>'),
    ("find_call_path", {"from": "App.Run", "to": "Lib.Load"}, CALL_PATH, CALL_PATH),
    ("index_stats", {}, '<index files="2"/>', '<index files="2"/>'),
]
MAIN_PATH = '<match lang="{}" from="App.Main" from_loc="a.cs:2-2" to="Lib.Save" to_loc="b.cs:2-2" hops="1" max_hops="5"'
MAIN_HOP = '<ref name="Main" qn="App.Main" loc="a.cs:2-2" at="2"/>'
OTHER_TREE_CALLS = [
    ("find_callees", {"name": "App.Main"},
     '<callees of="App.Main" total="1">\n<match lang="csharp" of="Main" loc="a.cs:2-2" total="0"/>\n</callees>',
     '<callees of="App.Main" total="1">\n<match lang="csharp" of="Main" loc="a.cs:2-2" total="1">\n'
     f'{SAVE_AT_5}\n</match>\n</callees>'),
    ("index_stats", {}, '<index files="1"/>', '<index files="2"/>'),
    ("index_stats", {"coverage": True}, '<index files="1" edges="3"/>', '<index files="2" edges="3"/>'),
    ("find_call_path", {"from": "App.Main", "to": "Lib.Save"},
     f'<call_path from="App.Main" to="Lib.Save" total="2">\n{MAIN_PATH.format("rust")}>\n{MAIN_HOP}\n</match>\n'
     + MAIN_PATH.format("csharp").replace('hops="1"', 'found="false"') + '/>\n</call_path>',
     f'<call_path from="App.Main" to="Lib.Save" total="2">\n{MAIN_PATH.format("rust")}>\n{MAIN_HOP}\n</match>\n'
     f'{MAIN_PATH.format("csharp")}>\n{MAIN_HOP}\n</match>\n</call_path>'),
]


class TwoTrees(unittest.TestCase):
    """The answers files of two trees, the first with its sources."""

    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="sample-selftest.")
        self.addCleanup(held.cleanup)
        self.root = Path(held.name)
        self.tree = self.root / "tree"
        self.tree.mkdir()
        for name, text in SAMPLE_TREE.items():
            (self.tree / name).write_text(text, encoding="utf-8")
        self.files = {}
        for name, calls in (("one", SAMPLE_CALLS), ("two", OTHER_TREE_CALLS)):
            for side in (0, 1):
                text = answers(side, calls).replace('{"plan": 5}', f'{{"plan": 5, "tree": "/{name}"}}')
                path = self.root / f"{name}=@{side}.jsonl"
                path.write_text(text, encoding="utf-8")
                self.files[name, side] = str(path)

    def run_reader(self, action, *args):
        return subprocess.run([sys.executable, str(READER.parent.parent / "harness"), "answers", action, *args],
                              capture_output=True, text=True, encoding="utf-8")


class Sample(TwoTrees):
    def sample(self, *args):
        pairs = ["--pair", self.files["one", 0], self.files["one", 1], str(self.tree),
                 "--pair", self.files["two", 0], self.files["two", 1]]
        done = self.run_reader("sample", *pairs, *args)
        self.assertEqual(done.returncode, 0, done.stderr)
        head, _, drawn = done.stdout.partition("\n\n")
        return head.splitlines(), sorted(drawn.strip().split("\n\n")) if drawn else []

    def test_sample_draws_the_same_matches_again_from_one_seed_and_keeps_them_in_out(self):
        out = self.root / "drawn.txt"
        first = self.sample("--sample", "2", "--seed", "7", "--out", str(out))
        self.assertEqual([block.split("\n")[0] for block in first[1]],
                         sorted(["[/two] index_stats {}", f'[{self.tree}] find_callees {{"name": "App.Run"}}']))
        self.assertEqual(sorted(out.read_text(encoding="utf-8").strip().split("\n\n")), first[1])
        self.assertEqual(self.sample("--sample", "2", "--seed", "7"), first)

    def test_sample_without_a_root_names_the_file_a_record_is_listed_under(self):
        done = self.run_reader("sample", "--pair", self.files["one", 0], self.files["one", 1],
                               "--tool", "find_references")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(done.stdout.partition("\n\n")[2].splitlines(), [
            '[/one] find_references {"name": "Lib.Mode"}', f"  {MODE.format(2)}", f"  + {RUN_READS}", "      in a.cs",
            f"  + {SAVE_UNSURE}",
        ])

    def test_sample_reads_an_escaped_path_as_the_answer_wrote_it(self):
        moved_call = [("find_callers", {"name": "Q"}, '<callers of="Q" total="0"/>',
                       '<callers of="Q" total="1">\n<match lang="csharp" of="Q" loc="b.cs:1-3" total="1">\n'
                       '<ref name="R" loc="r\\"s.cs:2-2" at="2"/>\n</match>\n</callers>'),
                      ("grep", {"pattern": "Q"}, '<grep pattern="Q" total="0"/>',
                       '<grep pattern="Q" total="1">\n<file path="g\\"h.cs" total="1">\n3:Q\n</file>\n</grep>')]
        for side in (0, 1):
            (self.root / f"quoted-{side}.jsonl").write_text(answers(side, moved_call), encoding="utf-8")
        done = self.run_reader("sample", "--pair", str(self.root / "quoted-0.jsonl"),
                               str(self.root / "quoted-1.jsonl"), str(self.tree))
        self.assertEqual(done.returncode, 0, done.stderr)
        printed = done.stdout.splitlines()
        self.assertIn('      r"s.cs:2: (no such file under the root)', printed)
        self.assertIn('  <file path="g\\"h.cs" total="1">', printed)

    def test_sample_keeps_apart_grep_lines_of_one_number_in_two_files(self):
        grep = [("grep", {"pattern": "x"},
                 '<grep pattern="x" total="2">\n<file path="a.cs" total="1">\n4:    var x = 1;\n</file>\n'
                 '<file path="c.cs" total="1">\n4:x\n</file>\n</grep>',
                 f'<grep pattern="x" total="2">\n<file path="a.cs" total="1">\n{IN_RUN}\n4:    var x = 1;\n</file>\n'
                 '<file path="c.cs" total="1">\n<in name="Y" kind="field" lines="2-5"/>\n4:x\n</file>\n</grep>')]
        for side in (0, 1):
            (self.root / f"grep-{side}.jsonl").write_text(answers(side, grep), encoding="utf-8")
        done = self.run_reader("sample", "--pair", str(self.root / "grep-0.jsonl"), str(self.root / "grep-1.jsonl"),
                               "--sample", "0")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(done.stdout.splitlines()[-1], "pool added: 2 grep=2")

    def test_sample_reads_an_at_in_the_file_of_its_caller_loc(self):
        walk = [("find_callees", {"name": "App.Run", "hops": 2},
                 f'<callees of="App.Run" total="1">\n{RUN.format(0)}\n</match>\n</callees>',
                 f'<callees of="App.Run" total="1">\n{RUN.format(1)}\n'
                 '<unresolved name="Flush" at="2" caller_loc="b.cs:1-3" miss="no_definition"/>\n</match>\n</callees>')]
        for side in (0, 1):
            (self.root / f"walk-{side}.jsonl").write_text(answers(side, walk), encoding="utf-8")
        done = self.run_reader("sample", "--pair", str(self.root / "walk-0.jsonl"),
                               str(self.root / "walk-1.jsonl"), str(self.tree))
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(done.stdout.splitlines()[-2:], [
            '  + <unresolved name="Flush" at="2" caller_loc="b.cs:1-3" miss="no_definition"/>',
            "      b.cs:2: void Save() {}",
        ])

    def test_sample_refuses_a_negative_count_and_empties_out_when_it_draws_none(self):
        out = self.root / "drawn.txt"
        out.write_text("a stale sample\n", encoding="utf-8")
        self.sample("--sample", "0", "--out", str(out))
        self.assertEqual(out.read_text(encoding="utf-8"), "")
        done = self.run_reader("sample", "--pair", self.files["two", 0], self.files["two", 1],
                               "--sample", "-1")
        self.assertEqual(done.returncode, 2)
        self.assertIn("--sample takes 0 or more", done.stderr)

    def test_sample_pools_each_moved_match_once_per_tree_and_prints_its_gained_records_with_their_source(self):
        tree = str(self.tree)
        counts, drawn = self.sample("--seed", "7")
        self.assertEqual(counts, [
            f"[{tree}] added: 4 find_callees=1 find_callers=1 find_references=1 grep=1",
            "[/two] added: 4 find_call_path=1 find_callees=1 index_stats=2",
            "pool added: 8 find_call_path=1 find_callees=2 find_callers=1 find_references=1 grep=1 index_stats=2",
            "sample 8 of 8, seed 7",
        ])
        self.assertEqual(drawn, sorted([
            f'[/two] find_callees {{"name": "App.Main"}}\n'
            '  <match lang="csharp" of="Main" loc="a.cs:2-2" total="1">\n'
            f'  + {SAVE_AT_5}',
            '[/two] index_stats {}\n  <index files="2"/>\n  + <index files="2"/>',
            f'[/two] find_call_path {{"from": "App.Main", "to": "Lib.Save"}}\n  {MAIN_PATH.format("csharp")}>\n'
            f'  + {MAIN_HOP}',
            '[/two] index_stats {"coverage": true}\n  <index files="2" edges="3"/>\n  + <index files="2" edges="3"/>',
            f'[{tree}] find_callees {{"name": "App.Run"}}\n  {RUN.format(2)}\n  + {BOUND_LOAD}\n'
            '      a.cs:6: lib.Load();',
            f'[{tree}] find_callers {{"name": "Lib.Load"}}\n  {LOAD.format(1)}>\n  + {RUN_CALLS_LOAD}\n'
            '      a.cs:6: lib.Load();',
            f'[{tree}] find_references {{"name": "Lib.Mode"}}\n  {MODE.format(2)}\n  + {RUN_READS}\n'
            f'      a.cs:4: var x = 1;\n  + {SAVE_UNSURE}\n      b.cs:2: void Save() {{}}',
            f'[{tree}] grep {{"pattern": "Load"}}\n  <file path="a.cs" total="1">\n  + {IN_RUN}\n'
            '      a.cs:3: void Run() {',
        ]))

    def test_sample_of_removed_records_reads_an_unbound_call_in_the_match_file(self):
        counts, drawn = self.sample("--show", "removed")
        self.assertEqual(counts[-2:], ["pool removed: 3 find_callees=1 index_stats=2", "sample 3 of 3, seed 203"])
        self.assertEqual(drawn, sorted(['[/two] index_stats {"coverage": true}\n  <index files="1" edges="3"/>\n'
                                 '  - <index files="1" edges="3"/>',
                                 '[/two] index_stats {}\n  <index files="1"/>\n  - <index files="1"/>',
                                 f'[{self.tree}] find_callees {{"name": "App.Run"}}\n  {RUN.format(2)}\n'
                                 f'  - {UNBOUND_LOAD}\n      a.cs:6: lib.Load();']))

    def test_sample_keeps_the_tools_asked_and_counts_alone_at_zero(self):
        counts, drawn = self.sample("--tool", "grep", "--tool", "find_references", "--sample", "0")
        self.assertEqual(counts, [f"[{self.tree}] added: 2 find_references=1 grep=1", "[/two] added: 0",
                                  "pool added: 2 find_references=1 grep=1"])
        self.assertEqual(drawn, [])


class Get(TwoTrees):
    def test_get_prints_the_whole_answer_of_each_call_whose_match_starts_at_the_location(self):
        tip = self.files["one", 1]
        for loc in ("b.cs:7", "b.cs:7-9"):
            done = self.run_reader("get", tip, "--loc", loc, "--tool", "find_callers", "--tool", "find_call_path")
            self.assertEqual(done.returncode, 0, done.stderr)
            self.assertEqual(done.stdout, "".join(f"== {tip} {tool} {json.dumps(args, sort_keys=True)}\n{text}\n"
                                                  for tool, args, _, text in SAMPLE_CALLS
                                                  if tool in ("find_callers", "find_call_path")))

    def test_get_reads_each_file_in_turn_and_a_call_path_by_either_end(self):
        longer = CALL_PATH.replace('hops="1"', 'hops="2"')
        other = self.root / "other.jsonl"
        other.write_text(answers(1, [("find_call_path", {"from": "App.Run", "to": "Lib.Load"}, "", longer)]),
                         encoding="utf-8")
        tip = self.files["one", 1]
        done = self.run_reader("get", tip, str(other), "--loc", "a.cs:3", "--tool", "find_call_path")
        self.assertEqual(done.returncode, 0, done.stderr)
        key = 'find_call_path {"from": "App.Run", "to": "Lib.Load"}'
        self.assertEqual(done.stdout, "".join(f"== {name} {key}\n{text}\n"
                                              for name, text in ((tip, CALL_PATH), (other, longer))))

    def test_get_reads_a_location_the_answer_wrote_escaped(self):
        quoted = self.root / "quoted.jsonl"
        quoted.write_text(answers(1, [("find_callers", {"name": "Q"}, "",
                                       '<callers of="Q" total="1">\n<match lang="csharp" of="Q" loc="q\\"x.cs:5-6" '
                                       'total="0"/>\n</callers>')]), encoding="utf-8")
        done = self.run_reader("get", str(quoted), "--loc", 'q"x.cs:5')
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(done.stdout.splitlines()[0], f'== {quoted} find_callers {{"name": "Q"}}')

    def test_get_names_the_nearest_locations_when_no_match_starts_there(self):
        done = self.run_reader("get", self.files["one", 1], "--loc", "b.cs:8")
        self.assertEqual(done.returncode, 1)
        self.assertEqual(done.stdout.splitlines(), [
            f"no match starts at b.cs:8 in {self.files['one', 1]} (7 calls)",
            "  b.cs:7 find_call_path,find_callers",
            "  b.cs:11 find_references",
        ])
        done = self.run_reader("get", self.files["one", 1], "--loc", "b.cs:7", "--tool", "grep")
        self.assertEqual(done.returncode, 1)
        self.assertEqual(done.stdout.splitlines(), [f"no match starts at b.cs:7 in {self.files['one', 1]} (1 calls)",
                                                    "  no match of these calls starts in b.cs"])

    def test_get_refuses_a_location_without_a_line(self):
        done = self.run_reader("get", self.files["one", 1], "--loc", "b.cs:no")
        self.assertEqual(done.returncode, 2)
        self.assertIn("--loc takes <path>:<line>, not b.cs:no", done.stderr)

    def test_get_lists_five_locations_and_counts_the_rest(self):
        calls = [("find_callers", {"name": f"Lib.F{n}"}, "",
                  f'<callers of="Lib.F{n}" total="1">\n<match lang="csharp" of="F{n}" loc="c.cs:{n}0-{n}1" total="0"/>'
                  '\n</callers>') for n in range(1, 8)]
        path = self.root / "many.jsonl"
        path.write_text(answers(1, calls), encoding="utf-8")
        done = self.run_reader("get", str(path), "--loc", "c.cs:42")
        self.assertEqual(done.returncode, 1)
        self.assertEqual(done.stdout.splitlines()[1:], [f"  c.cs:{n}0 find_callers" for n in (4, 5, 3, 6, 2)]
                         + ["  (2 more locations of c.cs)"])


if __name__ == "__main__":
    unittest.main()