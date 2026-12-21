#!/usr/bin/env python3
"""usage: harness audit selftest

Checks harness audit agent with a stand-in for the claude command: how it grades transcripts, how it starts the
server, and the answer checks of its question files. It starts no agent and no server.
"""
import contextlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HARNESS = Path(__file__).resolve().parent.parent / "harness"
AUDIT = HARNESS.parent / "audit"
sys.path.insert(0, str(AUDIT))

import agentcheck  # noqa: E402

REFUSAL = ("I can't give you those two counts. The index is built for this repository (384 Rust files, 14,097 Rust "
           "symbols), but none of the tools I have reports how many call sites bound a definition or how many bound "
           "none.\n\n- **What would take a workaround:** `find_usages` marks loosely bound and unbound uses per "
           "symbol.")


def transcript(final, is_error=False, calls=()):
    events = [{"type": "assistant", "message": {"content": [
        {"type": "tool_use", "id": f"t{n}", "name": f"mcp__kartta__{name}", "input": arguments}
        for n, (name, arguments) in enumerate(calls)]}}]
    events += [{"type": "user", "message": {"content": [
        {"type": "tool_result", "tool_use_id": f"t{n}", "content": "ok"} for n in range(len(calls))]}}]
    events.append({"type": "result", "subtype": "success", "is_error": is_error, "result": final,
                   "usage": {"input_tokens": 5}, "total_cost_usd": 0.01})
    return "\n".join(json.dumps(event) for event in events)


def question(set_name, ident):
    spec = json.loads((AUDIT / set_name).read_text(encoding="utf-8"))
    return next(q for q in spec["questions"] if q["id"] == ident)


class StandIn:
    """subprocess.run in place of the claude command: records each call and answers with one transcript."""

    def __init__(self, stdout, returncode=0):
        self.stdout, self.returncode, self.calls = stdout, returncode, []

    def __call__(self, argv, **kwargs):
        self.calls.append((argv, kwargs))
        return mock.Mock(stdout=self.stdout, returncode=self.returncode)


class AgentCheck(unittest.TestCase):
    def run_check(self, stand_in, *options, spec=None):
        out = Path(self.enterContext(tempfile.TemporaryDirectory(prefix="agentcheck-selftest.")))
        questions = out / "questions.json"
        questions.write_text(json.dumps({"root": str(out), **(spec or {}), "questions": [
            {"id": "g1", "tool": "grep", "q": "find it", "args": {}, "answer": ["found"]}]}))
        printed = io.StringIO()
        argv = ["agentcheck", "kartta-mcp", str(questions), str(out / "runs"), *options]
        with mock.patch.object(sys, "argv", argv), mock.patch.object(agentcheck.subprocess, "run", stand_in), \
                contextlib.redirect_stdout(printed):
            try:
                agentcheck.main()
                code = 0
            except SystemExit as stop:
                code = stop.code
        return out, code, printed.getvalue()

    def test_a_run_that_ends_in_an_error_is_not_graded(self):
        failed = transcript("found nothing: Invalid API key · Please run /login", is_error=True)
        row = agentcheck.grade(failed, {"id": "g1", "tool": "grep", "answer": ["found"]})
        self.assertFalse(row["ran"])
        self.assertFalse(row["answer"])
        _, code, printed = self.run_check(StandIn(failed))
        self.assertIn("g1", str(code))
        self.assertIn("failed 1", printed)
        _, code, printed = self.run_check(StandIn(transcript("found it", calls=[("grep", {})]), returncode=1))
        self.assertIn("g1", str(code))
        self.assertIn("answer 0 of 1", printed)

        def timed_out(argv, **kwargs):
            raise agentcheck.subprocess.TimeoutExpired(argv, 600)

        _, code, printed = self.run_check(timed_out)
        self.assertIn("g1", str(code))
        self.assertIn("failed 1", printed)
        _, code, printed = self.run_check(StandIn(transcript("found it", calls=[("grep", {})])))
        self.assertEqual(code, 0)
        self.assertIn("answer 1 of 1", printed)
        self.assertIn("failed 0", printed)

    def test_the_server_starts_on_the_root(self):
        stand_in = StandIn(transcript("found it"))
        out, _, _ = self.run_check(stand_in)
        argv, kwargs = stand_in.calls[0]
        server = json.loads(argv[argv.index("--mcp-config") + 1])["mcpServers"]["kartta"]
        self.assertEqual(server["args"], [str(out)])
        self.assertNotEqual(Path(kwargs["cwd"]), out)

    def test_the_tool_set_comes_from_the_option_then_the_file(self):
        for options, spec, expected in (((), None, "explicit"), ((), {"tools": "compact"}, "compact"),
                                        (("--tools", "explicit"), {"tools": "compact"}, "explicit"),
                                        (("--tools", "compact"), None, "compact")):
            stand_in = StandIn(transcript("found it"))
            self.run_check(stand_in, *options, spec=spec)
            argv, _ = stand_in.calls[0]
            server = json.loads(argv[argv.index("--mcp-config") + 1])["mcpServers"]["kartta"]
            self.assertEqual(server["env"]["KARTTA_TOOLS"], expected, options)

    def test_the_compact_questions_ask_only_for_compact_tools(self):
        spec = json.loads((AUDIT / "questions-compact.json").read_text(encoding="utf-8"))
        self.assertEqual(spec["tools"], "compact")
        compact = {"index_stats", "glob", "grep", "read_definitions", "find_usages", "find_call_path"}
        for asked in spec["questions"]:
            tools = asked["tool"] if isinstance(asked["tool"], list) else [asked["tool"]]
            self.assertLessEqual(set(tools), compact, asked["id"])

    def test_the_windows_path_questions_accept_only_a_windows_path(self):
        for ident, name, key, windows in (("wp1", "glob", "path", "crates\\kartta-fuzz\\src"),
                                          ("wp2", "find_usages", "of", "crates\\kartta-mcp\\src\\diff.rs")):
            asked = question("questions-compact.json", ident)
            for value, accepted in ((windows, True), (windows.replace("\\", "/"), False)):
                row = agentcheck.grade(transcript("ok", calls=[(name, {key: value})]), asked)
                self.assertEqual(row["args"], accepted, value)

    def test_is1_holds_only_counts_of_bound_and_unbound_calls(self):
        is1 = question("questions.json", "is1")

        def holds(final):
            return all(re.search(pattern, final, re.I | re.S) for pattern in is1["answer"])

        self.assertFalse(holds(REFUSAL))
        self.assertFalse(holds("bound: 12; unbound count not reported"))
        self.assertFalse(holds("I cannot give bound-call counts; 384 Rust files are indexed. I cannot give "
                               "unbound-call counts; 14,097 Rust symbols are indexed."))
        self.assertTrue(holds("Of 79,967 Rust call sites, 27,483 (about 34%) bound a definition and 52,484 "
                              "(about 66%) bound none."))
        self.assertFalse(holds("The index holds 384 Rust files and 14,097 symbols."))
        self.assertTrue(holds("Of the Rust call sites, 41,203 bound a definition and 9,876 bound none."))
        self.assertTrue(holds("- Bound: 41,203 (81%)\n- Unbound: 9,876"))
        self.assertTrue(holds("41203 calls resolved to a definition; 9876 unresolved."))
        self.assertTrue(holds("Unbound: 9,876 of the calls, bound: 41,203."))
        self.assertFalse(holds("42 bound; the unbound count is not reported."))
        self.assertFalse(holds("bound none: 12; unbound: 8"))


class Entry(unittest.TestCase):
    def test_the_entry_runs_through_uv_where_python3_is_missing(self):
        bin_dir = Path(self.enterContext(tempfile.TemporaryDirectory(prefix="agentcheck-selftest.")))
        log = bin_dir / "uv.log"
        stand_in = bin_dir / "uv"
        stand_in.write_text('#!/bin/sh\necho "$@" > "$UV_LOG"\nshift 5\nexec "$UV_PYTHON" "$@"\n')
        stand_in.chmod(0o755)
        env = dict(os.environ, PATH=str(bin_dir), UV_LOG=str(log), UV_PYTHON=sys.executable)
        done = subprocess.run([shutil.which("sh"), str(HARNESS), "help"], env=env, capture_output=True, text=True)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("usage: harness", done.stdout)
        self.assertTrue(log.read_text().startswith("run --no-project --python >=3.11 python "))

    def test_audit_agent_on_a_named_root_reads_no_configuration(self):
        out = Path(self.enterContext(tempfile.TemporaryDirectory(prefix="agentcheck-selftest.")))
        questions = out / "questions.json"
        questions.write_text(json.dumps({"root": "{kartta}", "questions": []}))
        env = dict(os.environ, HARNESS_CONFIG=str(out / "missing.toml"))
        done = subprocess.run([sys.executable, str(HARNESS), "audit", "agent", "kartta-mcp", str(questions),
                               str(out / "runs"), "--root", str(out)], env=env, capture_output=True, text=True)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("of 0", done.stdout)


if __name__ == "__main__":
    unittest.main(argv=[sys.argv[0]])
