#!/usr/bin/env python3
"""usage: harness answers selftest

Runs `answers classify` over answers files and `edges` and `sites` dumps written under a temporary directory, and
checks how it sorts the calls that differ with and without --delta. It builds and runs no server, reads no configured
tree and needs no configuration.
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
    ("find_symbols", {"name": "Lib"}, '<symbols total="3"/>', '<symbols total="4"/>'),
]


def answers(side):
    rows = [{"meta": {"plan": 5}}]
    for seq, (tool, args, *texts) in enumerate(CALLS, 1):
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

    def classify(self, *args):
        done = subprocess.run([sys.executable, str(READER), self.write("base.jsonl", answers(0)),
                               self.write("tip.jsonl", answers(1)), *args],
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


if __name__ == "__main__":
    unittest.main()