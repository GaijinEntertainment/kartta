#!/usr/bin/env python3
"""usage: harness search questions-selftest

Runs `search questions` over a file of invented questions with a stand-in MCP server that answers each call with a fixed
text: what it asks of the tool, how it reads the places of an element answer and of a plain one, and how each match
rule ranks the place a question expects. It needs no configuration, no tree, no kartta server and no network.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from questions import filled, named_files

ROUTER = Path(__file__).resolve().parent.parent / "harness"
NONE = re.compile("$^")

# An MCP server over stdio that answers find_places with the text answers.json beside it holds for the question's first
# word, an error for a word it does not hold, and index_stats as building on its first call. It logs each call with its
# launch arguments and its KARTTA_ environment to calls.jsonl beside it.
STAND_IN = r'''
import json, os, sys
here = os.path.dirname(os.path.abspath(__file__))
answers = json.load(open(os.path.join(here, "answers.json")))
waited = False
for line in sys.stdin:
    message = json.loads(line)
    if "id" not in message:
        continue
    result = {}
    if message["method"] == "tools/list":
        result = {"tools": [{"name": "find_places", "inputSchema": {"properties": {"ask": {}, "root": {}}}},
                            {"name": "index_stats", "inputSchema": {"properties": {}}}]}
    elif message["method"] == "tools/call":
        name, args = message["params"]["name"], message["params"]["arguments"]
        with open(os.path.join(here, "calls.jsonl"), "a") as out:
            env = {key: value for key, value in os.environ.items() if key.startswith("KARTTA_")}
            out.write(json.dumps({"tool": name, "args": args, "argv": sys.argv[1:], "env": env}) + "\n")
        if name == "index_stats":
            text, waited = "built" if waited else ": building", True
        else:
            text = answers.get(args["ask"][0].split()[0])
        result = {"content": [{"type": "text", "text": text or "no answer"}], "isError": text is None}
    print(json.dumps({"jsonrpc": "2.0", "id": message["id"], "result": result}), flush=True)
'''

QUESTIONS = {
    "packages": {"place": "package directory", "match": "equal", "questions": [
        {"question": "brew the tea", "expected": ["kitchen/kettle"], "phrasings": ["brew tea", "boil water"]},
        {"question": "slice the bread", "expected": ["kitchen/knife"], "phrasings": ["slice bread", "cut loaf"]},
        {"question": "fold the map", "expected": ["desk"], "phrasings": ["fold map", "crease paper"]},
    ]},
    "below": {"place": "package directory", "match": "equal or below", "questions": [
        {"question": "brew the tea", "expected": ["kitchen"], "phrasings": ["brew tea", "boil water"]},
    ]},
    "files": {"place": "file", "match": "regular expression on the path", "questions": [
        {"question": "slice the bread", "expected": r"knife/(cut|slice)\.h", "phrasings": ["slice bread", "cut loaf"]},
    ]},
    "empty": {"place": "file", "match": "equal", "questions": []},
}
ANSWERS = {
    "brew": "[repository /tree/v1.2:3]\n\n== kitchen/cup (package)\nkitchen/cup/cup.go:3 func Fill()\n"
            "kitchen/cup/tests/cup.go:9 func Try()\nkitchen/cup/more.go:7 func Rinse()\n\n== kitchen/kettle\n"
            "kitchen/kettle/boil.go:12 func Boil()  (kitchen/tap/tap.go:4)",
    "slice": '<hits>\n<hit path="kitchen/knife/a.h" loc="kitchen/knife/a.h:1-2"/>\n'
             '<hit loc="kitchen/knife/slice.h:4-9"/>\n</hits>',
}


class Questions(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="questions-selftest.", ignore_cleanup_errors=True)
        self.addCleanup(held.cleanup)
        self.root = Path(held.name).resolve()
        self.stand_in = self.root / "stand_in.py"
        self.stand_in.write_text(STAND_IN)
        (self.root / "answers.json").write_text(json.dumps(ANSWERS))
        self.file = self.root / "questions.json"
        self.file.write_text(json.dumps(QUESTIONS))

    def ask(self, *args, server=sys.executable, cwd=None):
        return subprocess.run([sys.executable, "-I", str(ROUTER), "search", "questions", str(self.file),
                               "--tool", "find_places", "--args", '{"ask": ["{phrasings}"]}', *args, "--",
                               server, str(self.stand_in), "{root}"],
                              capture_output=True, text=True, stdin=subprocess.DEVNULL, cwd=cwd,
                              env=dict(os.environ, KARTTA_SENTINEL="1"))

    def calls(self):
        return [json.loads(line) for line in (self.root / "calls.jsonl").read_text().splitlines()]

    def rows(self, *args, **run):
        """Each question's rank by its question, and the closing line of each set."""
        done = self.ask(*args, **run)
        self.assertEqual(done.returncode, 0, done.stderr)
        first, *lines = done.stdout.splitlines()
        self.assertEqual(first, 'asked find_places {"ask": ["{phrasings}"]}')
        ranks = {line.split(" ms  ")[1]: line.split()[0] for line in lines if " ms  " in line}
        return ranks, [line for line in lines if " ms  " not in line]

    def test_ranks_the_first_distinct_place_a_question_expects_and_counts_an_error_as_a_miss(self):
        ranks, closing = self.rows(f"packages={self.root}")
        self.assertEqual(ranks, {"brew the tea": "2", "slice the bread": "1", "fold the map": "-"})
        self.assertRegex(closing[0], r"^packages: 1 within 1, 2 within 5, 2 within 10 of 3; 1 errors; first call "
                                     r"[\d.]+ ms, later calls median [\d.]+ ms, slowest [\d.]+ ms$")

    def test_each_match_rule_reads_its_own_places(self):
        ranks, closing = self.rows(f"below={self.root}", f"files={self.root}")
        self.assertEqual(ranks, {"brew the tea": "1", "slice the bread": "2"})
        self.assertEqual([line.split(":")[0] for line in closing], ["below", "files"])
        self.assertRegex(closing[0], r"first call [\d.]+ ms$")

    def test_a_path_left_out_takes_no_place(self):
        ranks, _ = self.rows(f"packages={self.root}", "--leave-out", "^kitchen/cup/")
        self.assertEqual(ranks["brew the tea"], "1")

    def test_waits_out_the_build_then_asks_each_phrasing_on_the_root_with_no_caller_variable(self):
        self.rows(f"below={self.root}", "--tools", "compact", "--threads", "3")
        calls = self.calls()
        self.assertEqual([call["tool"] for call in calls], ["index_stats", "index_stats", "find_places"])
        self.assertEqual(calls[0]["args"], {})
        self.assertEqual(calls[-1]["args"], {"ask": ["brew tea", "boil water"], "root": str(self.root)})
        self.assertEqual(calls[-1]["argv"], [str(self.root)])
        self.assertEqual((calls[-1]["env"]["KARTTA_TOOLS"], calls[-1]["env"]["KARTTA_THREADS"]), ("compact", "3"))
        self.assertNotIn("KARTTA_SENTINEL", calls[-1]["env"])

    def test_a_relative_root_and_a_relative_server_command_are_read_from_the_callers_directory(self):
        self.rows(f"below={self.root.name}", cwd=self.root.parent)
        self.assertEqual((self.calls()[-1]["argv"], self.calls()[-1]["args"]["root"]),
                         ([str(self.root)], str(self.root)))
        python = Path(sys.executable)
        ranks, _ = self.rows(f"below={self.root}", server=f"./{python.name}", cwd=python.parent)
        self.assertEqual(ranks, {"brew the tea": "1"})

    def test_an_unknown_set_an_empty_one_and_a_tool_the_server_does_not_list_stop_the_command(self):
        done = self.ask(f"packets={self.root}")
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("names no set and its root: the file holds packages, below, files, empty", done.stderr)
        done = self.ask(f"packages={self.root}", f"empty={self.root}")
        self.assertNotEqual(done.returncode, 0)
        self.assertEqual(done.stdout, "")
        self.assertIn("the set empty holds no questions", done.stderr)
        done = self.ask(f"packages={self.root}", "--tool", "grep")
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("lists no tool grep: it lists find_places, index_stats", done.stderr)


class Reading(unittest.TestCase):
    def test_the_phrasings_fill_a_list_one_by_one_and_a_string_joined(self):
        asked = {"question": "q", "phrasings": ["a b", "c"]}
        self.assertEqual(filled({"all": ["{phrasings}"], "one": "{question}: {phrasings}", "limit": 3}, asked),
                         {"all": ["a b", "c"], "one": "q: a b c", "limit": 3})

    def test_a_plain_line_names_the_path_it_opens_with(self):
        text = ("[repository C:/t.d:1]\nsrc/a.rs:4-9 fn f\n  see src/b.rs:2\nsrc/a.rs:20 fn g\nmy src/d.rs:3 fn h\n"
                "Makefile:7 all")
        self.assertEqual(named_files(text, {"path"}, NONE), ["src/a.rs", "my src/d.rs", "Makefile"])

    def test_an_element_answer_is_read_by_its_attributes_alone(self):
        text = '<hit path="src/a.rs" sig="see src/z.rs:3"/>'
        self.assertEqual(named_files(text, {"path"}, NONE), ["src/a.rs"])


def main():
    if "--help" in sys.argv[1:] or "-h" in sys.argv[1:]:
        print(__doc__)
        sys.exit(0)
    passed = unittest.main(module=__name__, argv=[sys.argv[0], *sys.argv[1:]], exit=False).result.wasSuccessful()
    sys.exit(0 if passed else 1)


if __name__ == "__main__":
    main()
