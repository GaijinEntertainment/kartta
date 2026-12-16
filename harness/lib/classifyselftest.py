#!/usr/bin/env python3
"""usage: harness answers selftest

Runs `answers classify` over answers files and `edges` and `sites` dumps written under a temporary directory, and
checks how it sorts the calls that differ with and without --delta, and the symbols --symbols names over two pairs. It
builds and runs no server, reads no configured tree and needs no configuration.
"""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

READER = Path(__file__).resolve().parent / "classify.py"
SITES_BASE = "a.cs\tApp.Run\t3\tb.cs\tLib.Mode\t11\t100\t4\tread\n"
EDGES_BASE = "a.cs\tApp.Run\t3\tb.cs\tLib.Save\t2\t100\t5\n"
EDGES_TIP = "a.cs\tApp.Run\t3\tb.cs\tLib.Save\t2\t100\t15\na.cs\tApp.Run\t3\tb.cs\tLib.Load\t7\t100\t6\n"
SITES_TIP = "a.cs\tApp.Run\t3\tb.cs\tLib.Mode\t11\t100\t9\tread\na.cs\tApp.Else\t20\tb.cs\tLib.Load\t7\t100\t6\tread\n"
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


if __name__ == "__main__":
    unittest.main()