#!/usr/bin/env python3
"""usage: harness search selftest

Runs `search subjects` over throwaway repositories under a temporary directory, with a configuration naming each as a
tree: which commits it picks, newest first, with their questions and changed files, and why it leaves each other one
out; and, asked of a stand-in MCP server that answers each word of a question with the files holding it, what it asks
on which tree, how it counts the hits and how it reads the files an answer names. It needs no configured tree, no
kartta server and no network.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from subjects import answer_files

ROUTER = Path(__file__).resolve().parent.parent / "harness"

# Each commit, oldest first: its subject, then each file it writes (text) or deletes (None).
HISTORY = [
    ("[core] start", {"src/a.rs": "a", "src/b.rs": "b", "src/c.rs": "c", "README.md": "r"}),
    ("[core] Fix the parser", {"src/a.rs": "a2", "src/new.rs": "n", "tests/t.rs": "t", "src/tests.rs": "t",
                               "README.md": "r2"}),
    ("[adr] record the parser", {"src/a.rs": "a3"}),
    ("ci: run the parser", {"src/b.rs": "b2"}),
    ("fix(parser): handle a lone brace", {"src/b.rs": "b3", "src/c.rs": None}),
    ("Touch every file", {f"src/d{n}.rs": "d2" for n in range(7)}),
    ("Reword the readme", {"README.md": "r3"}),
    ("Make z faster: really", {"other/x.rs": "x"}),
    ("[core] Use the name", {"src/a.rs": "a4", "lib/x.go": "package x"}),
]
# A history asked of the stand-in: each file holds the words a question finds it by.
ASKED = [
    ("[core] start", {"src/parse.rs": "parser", "src/lex.rs": "lexer", "src/old.rs": "brace", "spec/parse.rs": "parser",
                      **{f"src/f{n:02d}.rs": "noise" for n in range(11)}}),
    ("[core] Fix the parser", {"src/parse.rs": "parser fixed", "src/new.rs": "parser"}),
    ("[core] Drop the brace", {"src/old.rs": None, "src/lex.rs": "lexer2"}),
    ("[core] Quiet the noise", {"src/f10.rs": "noise2"}),
    ("[core] fail on purpose", {"src/lex.rs": "lexer3"}),
]
# An MCP server over stdio that lists index_root, index_stats, find_symbols and echo, which takes no root. It answers
# the first index call as building, logs each call to calls.jsonl beside it, with the commit checked out where
# find_symbols reads, the calls its process served, its KARTTA_ environment and whether a stray file it leaves in the
# root was there before, and answers find_symbols with a hit in each file of the root, in sorted order, that holds a
# word of the query, up to its limit, its path in loc and in at; a query holding "fail" answers an error.
# STAND_IN_INDEX renames its index tool, STAND_IN_INDEX_FAILS=index makes the index call fail and =stats the wait on
# it, and STAND_IN_NO_STATS drops index_stats. With STAND_IN_UNINDEXED set it lists find_symbols alone and answers over
# its working directory.
STAND_IN = r'''
import json, os, sys
log = os.path.join(os.path.dirname(os.path.abspath(__file__)), "calls.jsonl")
index = os.environ.get("STAND_IN_INDEX", "index_root")
served = 0
tools = [{"name": index, "inputSchema": {"properties": {"root": {}}}},
         {"name": "index_stats", "inputSchema": {"properties": {"root": {}}}},
         {"name": "find_symbols", "inputSchema": {"properties": {"query": {}, "limit": {}, "root": {}}}},
         {"name": "echo", "inputSchema": {"properties": {"query": {}}}}]
if os.environ.get("STAND_IN_NO_STATS"):
    tools = [tool for tool in tools if tool["name"] != "index_stats"]
if os.environ.get("STAND_IN_UNINDEXED"):
    tools = tools[2:3]
    root = os.getcwd()
for line in sys.stdin:
    message = json.loads(line)
    if "id" not in message:
        continue
    result = {}
    if message["method"] == "tools/list":
        result = {"tools": tools}
    elif message["method"] == "tools/call":
        name, args = message["params"]["name"], message["params"]["arguments"]
        served += 1
        logged = {"tool": name, "args": args}
        text, error = 'status="ready"', False
        if name == index:
            root = args["root"]
            text = 'status="failed"' if os.environ.get("STAND_IN_INDEX_FAILS") == "index" else 'status="building"'
        elif name == "index_stats" and os.environ.get("STAND_IN_INDEX_FAILS") == "stats":
            text = 'status="failed"'
        elif name == "find_symbols":
            stray = os.path.join(root, "stray")
            logged.update(head=open(os.path.join(root, ".git", "HEAD")).read().strip(), served=served,
                          stray=os.path.exists(stray),
                          env={key: value for key, value in os.environ.items() if key.startswith("KARTTA_")})
            words = args["query"].lower().split()
            files = sorted(os.path.relpath(os.path.join(top, each), root).replace(os.sep, "/")
                           for top, dirs, names in os.walk(root) if ".git" not in top.split(os.sep) for each in names)
            held = [rel for rel in files if rel != ".git"
                    and any(word in open(os.path.join(root, rel)).read() for word in words)]
            text = "\n".join(['<symbols of="%s">' % args["query"]]
                             + ['<hit name="f" kind="function" lang="rust" loc="%s:1-1" at="%s:1"/>' % (rel, rel)
                                for rel in held[:args.get("limit", 200)]] + ["</symbols>"])
            if "fail" in args["query"]:
                text, error = "no such words", True
            open(stray, "w").close()
        with open(log, "a") as out:
            out.write(json.dumps(logged) + "\n")
        result = {"content": [{"type": "text", "text": text}], "isError": error}
    print(json.dumps({"jsonrpc": "2.0", "id": message["id"], "result": result}), flush=True)
'''

def commit_history(repo, history):
    repo.mkdir()
    git(repo, "init", "-q", "-b", "main")
    for when, (subject, files) in enumerate(history):
        for rel, text in files.items():
            path = repo / rel
            if text is None:
                path.unlink()
            else:
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(text + "\n")
        git(repo, "add", "-A")
        git(repo, "commit", "-q", "-m", subject, when=when)


def git(repo, *args, when=0):
    stamp = f"2026-01-01T00:{when:02d}:00Z"
    return subprocess.run(["git", "-C", str(repo), "-c", "user.name=selftest", "-c", "user.email=selftest@x", *args],
                          check=True, capture_output=True, text=True,
                          env=dict(os.environ, GIT_AUTHOR_DATE=stamp, GIT_COMMITTER_DATE=stamp)).stdout


def configure(root, *trees):
    config = root / "config.toml"
    config.write_text(f'[kartta]\ncheckout = "{root.as_posix()}"\n[paths]\ncache = "{root.as_posix()}/cache"\n'
                      + "".join(f'[[trees]]\nname = "{tree.name}"\npath = "{tree.as_posix()}"\n'
                                f'languages = ["rust"]\nprivate = false\n' for tree in trees))
    return config


def subjects(config, tree, *args, **env):
    return subprocess.run([sys.executable, "-I", str(ROUTER), "search", "subjects", tree, *args], capture_output=True,
                          text=True, stdin=subprocess.DEVNULL, env=dict(os.environ, HARNESS_CONFIG=str(config), **env))


class Subjects(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        held = tempfile.TemporaryDirectory(prefix="subjects-selftest.", ignore_cleanup_errors=True)
        cls.addClassCleanup(held.cleanup)
        root = Path(held.name).resolve()
        cls.repo = repo = root / "tree"
        commit_history(repo, HISTORY)
        git(repo, "checkout", "-q", "-b", "side", "HEAD~1")
        git(repo, "commit", "-q", "--allow-empty", "-m", "an empty side commit", when=len(HISTORY))
        (repo / "src" / "b.rs").write_text("side\n")
        git(repo, "commit", "-q", "-am", "Change b on the side", when=len(HISTORY) + 1)
        git(repo, "checkout", "-q", "main")
        git(repo, "merge", "-q", "--no-ff", "-m", "Merge the side", "side", when=len(HISTORY) + 2)
        cls.config = configure(root, repo)

    def subjects(self, *args):
        return subjects(self.config, "tree", *args)

    def picked(self, *args):
        """The questions picked, newest first, each with its files, and the closing line."""
        done = self.subjects(*args)
        self.assertEqual(done.returncode, 0, done.stderr)
        *rows, closing = done.stdout.splitlines()
        picked = []
        for row in rows:
            if row.startswith("  "):
                picked[-1][1].append(row.strip())
            else:
                commit, _, asked = row.partition(" ")
                self.assertEqual(len(commit), 12, row)
                subject = subprocess.run(["git", "-C", str(self.repo), "log", "-1", "--format=%s", commit],
                                         capture_output=True, text=True, check=True).stdout.strip()
                self.assertTrue(subject.endswith(asked), (row, subject))
                picked.append((asked, []))
        return [(asked, tuple(files)) for asked, files in picked], closing

    def test_picks_each_commit_its_scope_and_file_count_let_through(self):
        picked, closing = self.picked()
        self.assertEqual(picked, [
            ("Change b on the side", ("src/b.rs",)),
            ("Use the name", ("src/a.rs",)),
            ("Make z faster: really", ("other/x.rs",)),
            ("handle a lone brace", ("src/b.rs", "src/c.rs")),
            ("Fix the parser", ("src/a.rs", "src/new.rs")),
        ])
        self.assertEqual(closing, "5 commits picked of 11 scanned in HEAD: 2 by scope, 3 outside 1-6 source files and "
                                  "1 with no parent left out")

    def test_stops_at_the_count(self):
        picked, closing = self.picked("--count", "2")
        self.assertEqual([asked for asked, _ in picked], ["Change b on the side", "Use the name"])
        self.assertEqual(closing, "2 commits picked of 3 scanned in HEAD: 0 by scope, 1 outside 1-6 source files and "
                                  "0 with no parent left out")

    def test_the_path_the_language_and_the_range_narrow_the_walk(self):
        picked, _ = self.picked("--path", "src/", "--range", "main~1")
        self.assertEqual([asked for asked, _ in picked], ["Use the name", "handle a lone brace", "Fix the parser"])
        picked, _ = self.picked("--language", "go")
        self.assertEqual(picked, [("Use the name", ("lib/x.go",))])

    def test_the_skipped_scopes_and_the_file_bounds_are_options(self):
        picked, closing = self.picked("--skip-scopes", "", "--files", "1-7", "--range", "main~1")
        self.assertIn(("record the parser", ("src/a.rs",)), picked)
        self.assertIn(("run the parser", ("src/b.rs",)), picked)
        self.assertIn(("Touch every file", tuple(f"src/d{n}.rs" for n in range(7))), picked)
        self.assertIn(" 0 by scope, ", closing)

    def test_a_range_git_cannot_walk_stops_the_command(self):
        done = self.subjects("--range", "no-such-revision")
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("git log no-such-revision failed", done.stderr)

    def test_an_unknown_language_stops_the_command(self):
        done = self.subjects("--language", "klingon")
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("no language klingon", done.stderr)


class Asked(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        held = tempfile.TemporaryDirectory(prefix="subjects-selftest.", ignore_cleanup_errors=True)
        cls.addClassCleanup(held.cleanup)
        cls.root = Path(held.name).resolve()
        cls.repo = cls.root / "asked"
        commit_history(cls.repo, ASKED)
        cls.config = configure(cls.root, cls.repo)
        cls.stand_in = cls.root / "server" / "stand_in.py"
        cls.stand_in.parent.mkdir()
        cls.stand_in.write_text(STAND_IN)
        cls.head = git(cls.repo, "rev-parse", "HEAD")
        cls.parents = [git(cls.repo, "rev-parse", f"HEAD~{n}").strip() for n in range(1, 5)]

    def setUp(self):
        (self.stand_in.parent / "calls.jsonl").unlink(missing_ok=True)

    def ask(self, *args, **env):
        """The hits of each row by its question, and the four closing lines."""
        done = subjects(self.config, "asked", *args, "--", sys.executable, str(self.stand_in), **env)
        self.assertEqual(done.returncode, 0, done.stderr)
        lines = done.stdout.splitlines()
        for row in lines[:-4]:
            self.assertRegex(row, r"^[0-9a-f]{12} \d+/\d+ \d+ ms ")
        self.assertRegex(lines[-3], r" slowest \d+ ms$")
        return {row.split(" ms ", 1)[1]: row.split()[1] for row in lines[:-4]}, lines[-4:]

    def calls(self):
        return [json.loads(line) for line in (self.stand_in.parent / "calls.jsonl").read_text().splitlines()]

    def test_asks_each_subject_on_a_checkout_of_its_parent_and_counts_the_hits_in_the_first_ten_files(self):
        rows, closing = self.ask()
        self.assertEqual(list(rows.items()), [
            ("fail on purpose (error: no such words)", "0/1"),
            ("Quiet the noise", "0/1"),
            ("Drop the brace", "1/2"),
            ("Fix the parser", "1/2"),
        ])
        asked = [call for call in self.calls() if call["tool"] == "find_symbols"]
        self.assertEqual([call["head"] for call in asked], self.parents)
        self.assertEqual([call["args"]["query"] for call in asked],
                         ["fail on purpose", "Quiet the noise", "Drop the brace", "Fix the parser"])
        self.assertEqual({(call["served"], call["stray"]) for call in asked}, {(3, False)})
        self.assertTrue(closing[1].startswith('asked find_symbols {"query": "{subject}", "limit": 200} for the '
                                              'first 10 non-test files: 1 errors, slowest '), closing[1])
        self.assertEqual(closing[2:], ["changed files hit: 2 of 6", "commits with a hit: 2 of 4"])
        self.assertEqual(git(self.repo, "rev-parse", "HEAD"), self.head)
        self.assertEqual(git(self.repo, "status", "--porcelain"), "")

    def test_each_call_takes_the_question_and_the_root_of_the_checkout_and_none_of_the_callers_kartta_variables(self):
        self.ask("--count", "1", "--threads", "3", "--args",
                 '{"query": "{subject} words", "limit": 3, "root": "elsewhere", "also": {"asked": ["{subject}"]}}',
                 KARTTA_SENTINEL="1")
        calls = self.calls()
        self.assertEqual([call["tool"] for call in calls], ["index_root", "index_stats", "find_symbols"])
        indexed, waited, asked = (call["args"] for call in calls)
        self.assertEqual(waited, indexed)
        self.assertEqual(asked["root"], indexed["root"])
        self.assertNotEqual(Path(asked["root"]).resolve(), self.repo)
        self.assertEqual({key: asked[key] for key in ("query", "limit", "also")},
                         {"query": "fail on purpose words", "limit": 3, "also": {"asked": ["fail on purpose"]}})
        self.assertEqual(calls[2]["env"], {
            "KARTTA_TOOLS": "explicit", "KARTTA_WATCH": "off", "KARTTA_UPDATE_CHECK": "off", "KARTTA_CACHE_DIR": "",
            "KARTTA_GREP_INDEX": "", "KARTTA_THREADS": "3",
        })

    def test_the_depth_and_the_tests_pattern_bound_the_files_read(self):
        rows, _ = self.ask("--depth", "11")
        self.assertEqual(rows["Quiet the noise"], "1/1")
        rows, _ = self.ask("--depth", "11", "--file-attrs", "loc,at")
        self.assertEqual(rows["Quiet the noise"], "1/1")
        rows, _ = self.ask("--depth", "1")
        self.assertEqual(rows["Fix the parser"], "1/2")
        rows, _ = self.ask("--depth", "1", "--tests", "^$")
        self.assertEqual(rows["Fix the parser"], "0/2")

    def test_the_attributes_that_name_a_file_are_options(self):
        rows, _ = self.ask("--file-attrs", "at")
        self.assertEqual(rows["Drop the brace"], "1/2")
        rows, _ = self.ask("--file-attrs", "name")
        self.assertEqual(rows["Drop the brace"], "0/2")

    def test_a_depth_below_one_is_refused(self):
        done = subjects(self.config, "asked", "--depth", "0", "--", sys.executable, str(self.stand_in))
        self.assertEqual(done.returncode, 2)
        self.assertIn("0 is not a positive count", done.stderr)
        self.assertFalse((self.stand_in.parent / "calls.jsonl").exists())

    def test_another_tool_is_asked_and_one_that_takes_no_root_gets_none(self):
        _, closing = self.ask("--count", "1", "--tool", "echo", "--args", '{"query": "{subject}"}')
        self.assertEqual(self.calls()[-1], {"tool": "echo", "args": {"query": "fail on purpose"}})
        self.assertEqual(closing[1], 'asked echo {"query": "{subject}"} for the first 10 non-test files: 0 errors, '
                                     'slowest ' + closing[1].rsplit(" ", 2)[1] + " ms")

    def test_a_server_that_lists_index_repo_indexes_with_it(self):
        self.ask("--count", "1", STAND_IN_INDEX="index_repo")
        self.assertEqual([call["tool"] for call in self.calls()], ["index_repo", "index_stats", "find_symbols"])

    def test_a_failed_index_stops_the_command_before_the_call(self):
        for failing, called in (("index", ["index_root"]), ("stats", ["index_root", "index_stats"])):
            with self.subTest(failing):
                (self.stand_in.parent / "calls.jsonl").unlink(missing_ok=True)
                done = subjects(self.config, "asked", "--count", "1", "--", sys.executable, str(self.stand_in),
                                STAND_IN_INDEX_FAILS=failing)
                self.assertNotEqual(done.returncode, 0)
                self.assertIn('failed:\nstatus="failed"', done.stderr)
                self.assertEqual([call["tool"] for call in self.calls()], called)

    def test_a_build_with_no_index_stats_to_wait_on_goes_on_to_the_call(self):
        self.ask("--count", "1", STAND_IN_NO_STATS="1")
        self.assertEqual([call["tool"] for call in self.calls()], ["index_root", "find_symbols"])

    def test_a_server_that_lists_no_index_tool_is_asked_in_its_working_directory(self):
        rows, _ = self.ask("--count", "1", "--range", "HEAD~2", STAND_IN_UNINDEXED="1")
        self.assertEqual(rows, {"Drop the brace": "1/2"})
        self.assertEqual([(call["tool"], call["head"]) for call in self.calls()], [("find_symbols", self.parents[2])])

    def test_a_tool_the_server_does_not_list_stops_the_command(self):
        done = subjects(self.config, "asked", "--tool", "grep", "--", sys.executable, str(self.stand_in))
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("lists no tool grep: it lists echo, find_symbols, index_root, index_stats", done.stderr)


class Answers(unittest.TestCase):
    def test_a_value_is_read_with_its_escapes_decoded(self):
        text = (r'<hit loc="src/\ttab.rs:1-2" at="C:\\repo\\a.rs:3" q="say \"hi\".rs" u="src/\u{200b}x.rs"'
                r' r="a\rb.rs" n="a\nb.rs" z="a\0b.rs"/>')
        self.assertEqual(answer_files(text, {"loc", "at", "q", "u", "r", "n", "z"}, re.compile("^$"), 10),
                         ["src/\ttab.rs", "C:\\repo\\a.rs", 'say "hi".rs', "src/\u200bx.rs", "a\rb.rs", "a\nb.rs",
                          "a\0b.rs"])

    def test_a_body_line_names_no_file(self):
        text = '<definition path="src/a.rs">\n    report(path="src/fixture.rs")\n</definition>\n<hit path="src/b.rs"/>'
        self.assertEqual(answer_files(text, {"path"}, re.compile("^$"), 2), ["src/a.rs", "src/b.rs"])

    def test_each_named_attribute_is_read_and_a_repeated_path_takes_one_slot(self):
        text = '<hit loc="src/a.rs:1-2" at="src/b.rs:3"/>\n<hit loc="src/a.rs:4-5"/>\n<hit loc="src/c.rs:1-1"/>'
        self.assertEqual(answer_files(text, {"at"}, re.compile("^$"), 10), ["src/b.rs"])
        self.assertEqual(answer_files(text, {"loc"}, re.compile("^$"), 2), ["src/a.rs", "src/c.rs"])

    def test_an_attribute_name_holds_capitals_and_digits(self):
        self.assertEqual(answer_files('<hit filePath="src/a.rs" path2="src/b.rs"/>', {"filePath", "path2"},
                                      re.compile("^$"), 10), ["src/a.rs", "src/b.rs"])


def main():
    if "--help" in sys.argv[1:] or "-h" in sys.argv[1:]:
        print(__doc__)
        sys.exit(0)
    passed = unittest.main(module=__name__, argv=[sys.argv[0], *sys.argv[1:]], exit=False).result.wasSuccessful()
    sys.exit(0 if passed else 1)


if __name__ == "__main__":
    main()