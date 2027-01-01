#!/usr/bin/env python3
"""usage: harness parity selftest

Checks that the servers parity and eval start get KARTTA_UPDATE_CHECK=off, that `parity compare --timing` sums each
tool's ms and lists the slow calls of two answers files, that `parity diffcall --from` asks again only the calls two
answers files differ in, that `parity pair` reports each tree it compares, that `parity answers` asks find_callers of a
body-local function and, under `--tools compact`, each compact tool, that files of two tool sets are refused, that
`parity call --cost` reads a server's counters before and after the asks of its own session, through libproc on macOS,
and what `parity perf` does before and around its builds, over throwaway trees under a
temporary directory: it refuses a whole volume and a home directory, prints the tree's entry count before the first
build, a line as each build starts, the first build's time, each build's load averages and its milliseconds from launch
to the initialize answer, first among the medians, and stops at a build past --limit, naming its side and round; it
runs each tree in each of --modes in turn, and refuses every tree when one must not be measured.
The build is a stand-in, so it needs no kartta server, no configuration and no /usr/bin/time; one_build's
limit runs against a stand-in server process. Through the router, `parity <command> --help` prints that command's own
usage, and an action that has a file of its own prints that file's docstring, both without a configuration.
`parity replay` runs against a stand-in server too, on a clock each call
moves: its line per call under --each, its count of the calls past --bound, its --stride, the server's PID, a stand-in
sample run on that PID under --sample, the server's stderr it prints at close, the calls --match keeps, and the
servers --other asks in turn.
"""
import argparse
import collections
import contextlib
import inspect
import io
import json
import os
import re
import signal
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

ROUTER = Path(__file__).resolve().parent.parent / "harness"


def stand_in(fail_side=None):
    """A one_build that records each call, what perf had printed before the first and the last line printed before
    each, and raises BuildTimeout for `fail_side`."""
    calls = []

    def one_build(binary, root, cache_dir, settle, grep_index=None, threads=None, *, limit):
        if not calls:
            calls.append(sys.stdout.getvalue())
        one_build.last_lines.append(sys.stdout.getvalue().splitlines()[-1])
        calls.append((binary, limit))
        if binary == fail_side:
            raise parity.BuildTimeout()
        return {"instr_g": 1.0, "secs": 3.0, "init_ms": 5.0, "peak_mib": 10.0, "rss_mib": 9.0, "maxrss_mib": 11.0,
                "index": "indexed", "load": "1.00/0.50/0.25"}

    one_build.last_lines = []
    return one_build, calls


class Perf(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        held = tempfile.TemporaryDirectory(prefix="perf-selftest.")
        cls.addClassCleanup(held.cleanup)
        cls.root = Path(held.name).resolve()
        (cls.root / "config.toml").write_text(
            f'[kartta]\ncheckout = "{cls.root.as_posix()}"\n[paths]\ncache = "{(cls.root / "cache").as_posix()}"\n')
        os.environ["HARNESS_CONFIG"] = str(cls.root / "config.toml")
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        global parity
        import parity
        parity.uptime = lambda: "load averages: 0"
        parity.load_averages = lambda: "1.00/0.50/0.25"
        cls.tree = cls.root / "tree"
        (cls.tree / "src").mkdir(parents=True)
        for rel in ("README", "src/a.rs", "src/b.rs"):
            (cls.tree / rel).write_text("fn a() {}\n")

    def run_perf(self, tree, one_build, rounds=1, warm=False, limit=5.0, settle=0):
        args = argparse.Namespace(binary_a="a-bin", binary_b="b-bin", tree=[str(tree)], rounds=rounds, warm=warm,
                                  modes=None, settle=settle, grep_index=None, threads=1, limit=limit)
        real, parity.one_build = parity.one_build, one_build
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            try:
                code = parity.perf(args)
            finally:
                parity.one_build = real
        return code, out.getvalue().splitlines(), err.getvalue()

    def test_refuses_a_whole_volume_and_a_home_directory(self):
        home = Path.home().resolve()
        for tree in (Path(self.root.anchor), home, home.parent):
            one_build, calls = stand_in()
            code, out, err = self.run_perf(tree, one_build)
            self.assertEqual(code, 2, tree)
            self.assertIn("refusing", err)
            self.assertEqual(calls, [], tree)

    def test_counts_the_tree_and_marks_each_build_before_it_runs(self):
        one_build, calls = stand_in()
        code, out, err = self.run_perf(self.tree, one_build, rounds=2)
        self.assertIn(code, (None, 0), err)
        self.assertEqual(out[1], f"tree {self.tree}: 4 entries")
        self.assertTrue(out[2].startswith("a round 1 started "), out[2])
        self.assertEqual(out[3], "first build 3.00 s: 4 builds take about 0.2 min")
        self.assertTrue(out[4].startswith("a round 1 secs=3.00"), out[4])
        starts = [line.split(" started")[0] for line in one_build.last_lines]
        self.assertEqual(starts, ["a round 1", "b round 1", "b round 2", "a round 2"])
        self.assertEqual(calls[0], "\n".join(out[:3]) + "\n")
        self.assertEqual(calls[1:], [("a-bin", 5.0), ("b-bin", 5.0), ("b-bin", 5.0), ("a-bin", 5.0)])

    def test_projects_a_warm_run_with_its_fills_and_settle(self):
        one_build, calls = stand_in()
        code, out, err = self.run_perf(self.tree, one_build, rounds=2, warm=True, settle=3)
        self.assertEqual(code, None, err)
        self.assertTrue(out[2].startswith("a fill started "), out[2])
        self.assertEqual(calls[1:3], [("a-bin", 5.0), ("b-bin", 5.0)])
        self.assertEqual(out[3], "first build 3.00 s: 6 builds take about 0.6 min")

    def test_parity_servers_start_with_the_update_check_off(self):
        os.environ["KARTTA_UPDATE_CHECK"] = "on"
        try:
            for env in (parity.server_env(), parity.server_env(cache_dir="c", threads=2, grep_index="memory")):
                self.assertEqual(env["KARTTA_UPDATE_CHECK"], "off")
        finally:
            del os.environ["KARTTA_UPDATE_CHECK"]

    def test_eval_servers_start_with_the_update_check_off_unless_the_arm_sets_it(self):
        import agenteval
        arm = {"mcp": {"kartta": {"command": "kartta-mcp", "args": ["{root}"]},
                       "own": {"command": "own", "env": {"KARTTA_UPDATE_CHECK": "on", "X": "{root}"}},
                       "remote": {"type": "http", "url": "https://example.invalid/mcp"}}}
        servers = agenteval.arm_servers(arm, "/r")
        self.assertEqual(servers["kartta"],
                         {"command": "kartta-mcp", "args": ["/r"], "env": {"KARTTA_UPDATE_CHECK": "off"}})
        self.assertEqual(servers["own"]["env"], {"KARTTA_UPDATE_CHECK": "on", "X": "/r"})
        self.assertNotIn("env", servers["remote"])
        self.assertNotIn("env", arm["mcp"]["kartta"])

    def test_prints_the_load_with_each_build(self):
        one_build, calls = stand_in()
        code, out, err = self.run_perf(self.tree, one_build, rounds=2, warm=True)
        builds = [line for line in out if " secs=" in line]
        self.assertEqual(len(builds), 6, out)
        for line in builds:
            self.assertTrue(line.endswith(" load=1.00/0.50/0.25"), line)

    def test_prints_launch_to_initialize_with_each_build_and_first_among_the_medians(self):
        one_build, calls = stand_in()
        code, out, err = self.run_perf(self.tree, one_build, rounds=2, warm=True)
        builds = [line for line in out if " secs=" in line]
        self.assertEqual(len(builds), 6, out)
        for line in builds:
            self.assertIn(" secs=3.00 init_ms=5.0 ", line)
        self.assertEqual([line.split()[4] for line in out[-6:]],
                         ["init_ms", "instr_g", "secs", "peak_mib", "rss_mib", "maxrss_mib"])

    def test_stops_at_the_build_past_the_limit_naming_its_side_and_round(self):
        one_build, calls = stand_in(fail_side="b-bin")
        code, out, err = self.run_perf(self.tree, one_build, rounds=2)
        self.assertEqual(code, 1)
        self.assertIn("stopped at b round 1: the build ran past --limit 5 s", err)
        self.assertEqual(out[-1].split(" started")[0], "b round 1")
        self.assertEqual(calls[1:], [("a-bin", 5.0), ("b-bin", 5.0)])

    def test_stops_at_a_warm_fill_past_the_limit(self):
        one_build, calls = stand_in(fail_side="a-bin")
        code, out, err = self.run_perf(self.tree, one_build, warm=True)
        self.assertEqual(code, 1)
        self.assertIn("stopped at a fill", err)
        self.assertEqual(calls[1:], [("a-bin", 5.0)])

    def test_refuses_a_mount_point(self):
        one_build, calls = stand_in()
        mounted = parity.os.path.ismount
        parity.os.path.ismount = lambda path: Path(path) == self.tree
        try:
            code, out, err = self.run_perf(self.tree, one_build)
        finally:
            parity.os.path.ismount = mounted
        self.assertEqual(code, 2)
        self.assertIn("whole volume", err)
        self.assertEqual(calls, [])

    def test_count_stops_at_its_budget(self):
        self.assertEqual(parity.count_entries(str(self.tree), 10), (4, 0, True))
        self.assertEqual(parity.count_entries(str(self.tree), -1), (0, 0, False))
        ticks = iter(range(100))
        clock, parity.time = parity.time, argparse.Namespace(monotonic=lambda: next(ticks))
        try:
            self.assertEqual(parity.count_entries(str(self.tree), 3), (2, 0, False))
        finally:
            parity.time = clock

    def test_marks_a_count_its_budget_stopped_as_partial(self):
        count, parity.count_entries = parity.count_entries, lambda root, budget: (5, 0, False)
        try:
            code, out, err = self.run_perf(self.tree, stand_in()[0])
        finally:
            parity.count_entries = count
        self.assertEqual(out[1], f"tree {self.tree}: at least 5 entries (count stopped after 10 s)")

    def test_count_stops_at_its_budget_across_empty_directories(self):
        empties = self.root / "empties"
        for name in ("e1", "e2", "e3"):
            (empties / name).mkdir(parents=True, exist_ok=True)
        scans, scandir, clock = [0], parity.os.scandir, parity.time

        def scanning(path):
            scans[0] += 1
            return scandir(path)

        parity.os.scandir = scanning
        parity.time = argparse.Namespace(monotonic=lambda: scans[0])
        try:
            self.assertEqual(parity.count_entries(str(empties), 2), (3, 0, False))
        finally:
            parity.os.scandir, parity.time = scandir, clock

    def test_count_names_the_directories_it_could_not_read(self):
        scandir = parity.os.scandir

        def refusing(path):
            if Path(path).name == "src":
                raise PermissionError(path)
            return scandir(path)

        parity.os.scandir = refusing
        try:
            self.assertEqual(parity.count_entries(str(self.tree), 10), (2, 1, True))
            code, out, err = self.run_perf(self.tree, stand_in()[0])
        finally:
            parity.os.scandir = scandir
        self.assertEqual(out[1], f"tree {self.tree}: at least 2 entries, 1 directories unreadable")

    def one_build_on(self, answer, delay, limit=0.5, timer=None, partial=False, settle=0, launch_delay=0):
        """one_build on a stand-in server that answers every tool call `answer` after `delay` seconds, run as the child
        of a wrapper process as a server runs under /usr/bin/time, and with `partial` writes the start of its answer
        before the delay, and with `launch_delay` its Popen waits that long before it starts the wrapper: the wrapper,
        which ends only once the server has, the BuildTimeout one_build raised or None,
        and its figures or None. It fails when one_build is still waiting 10 s after it started, and with no limit when
        one_build arms a watchdog."""
        script = self.root / "stand_in_server.py"
        script.write_text(
            "import json, os, sys, time\n"
            "for line in sys.stdin:\n"
            "    message = json.loads(line)\n"
            "    if 'id' not in message:\n"
            "        continue\n"
            "    if message['method'] == 'tools/list':\n"
            "        time.sleep(float(os.environ.get('STAND_IN_LIST_DELAY', '0')))\n"
            "        result = {'tools': [{'name': 'index_repo'}, {'name': 'index_stats'}]}\n"
            "    elif message['method'] == 'tools/call':\n"
            "        if len(sys.argv) > 3:\n"
            "            sys.stdout.write(json.dumps({'jsonrpc': '2.0'})[:-1])\n"
            "            sys.stdout.flush()\n"
            "        time.sleep(float(sys.argv[2]))\n"
            "        result = {'content': [{'type': 'text', 'text': sys.argv[1]}]}\n"
            "    else:\n"
            "        time.sleep(float(os.environ.get('STAND_IN_INIT_DELAY', '0')))\n"
            "        result = {}\n"
            "    print(json.dumps({'jsonrpc': '2.0', 'id': message['id'], 'result': result}), flush=True)\n")
        wrapper = self.root / "wrapper.py"
        wrapper.write_text(
            "import subprocess, sys\n"
            "child = subprocess.Popen([sys.executable] + sys.argv[2:])\n"
            "with open(sys.argv[1], 'w') as handle:\n"
            "    handle.write(str(child.pid))\n"
            "sys.exit(child.wait())\n")
        child_pid = self.root / "child.pid"
        child_pid.unlink(missing_ok=True)
        started, raised, figures = [], [], []
        real = parity.Server, parity.child_of, parity.signal, parity.subprocess, parity.threading

        def spawn(command, env):
            started.append(real[0]([sys.executable, str(wrapper), str(child_pid), str(script), answer, str(delay)]
                                   + (["partial"] if partial else []),
                                   env))
            return started[-1]

        def child_of(pid):
            for _ in range(100):
                if child_pid.exists() and child_pid.read_text():
                    return int(child_pid.read_text())
                threading.Event().wait(0.05)
            raise AssertionError("the wrapper wrote no child pid")

        parity.Server = spawn
        parity.child_of = child_of
        self.intervals = []

        def recording(interval, function):
            self.intervals.append(interval)
            return threading.Timer(interval, function)

        parity.threading = argparse.Namespace(Event=threading.Event,
                                              Timer=timer or (recording if limit else self.no_watchdog))
        def popen(*args, **kwargs):
            threading.Event().wait(launch_delay)
            return real[3].Popen(*args, **kwargs)

        parity.subprocess = argparse.Namespace(Popen=popen, PIPE=real[3].PIPE,
                                               run=lambda *_, **__: argparse.Namespace(stdout="1024"))
        if not hasattr(signal, "SIGKILL"):
            parity.signal = argparse.Namespace(SIGKILL=signal.SIGTERM)

        def build():
            try:
                figures.append(parity.one_build("server", str(self.tree), None, settle, limit=limit))
            except parity.BuildTimeout as timeout:
                raised.append(timeout)

        try:
            builder = threading.Thread(target=build, daemon=True)
            builder.start()
            builder.join(10)
            self.assertFalse(builder.is_alive(), "one_build still waits on its server")
        finally:
            parity.Server, parity.child_of, parity.signal, parity.subprocess, parity.threading = real
            for server in started:
                with contextlib.suppress(OSError):
                    server.proc.stdin.close()
                server.proc.stdout.close()
                server.stderr.close()
        return started[0], (raised or [None])[0], (figures or [None])[0]

    def no_watchdog(self, *_):
        raise AssertionError("one_build armed a watchdog with no limit")

    def test_one_build_kills_a_server_still_building_past_its_limit(self):
        server, timeout, figures = self.one_build_on('<index status="building"/>', 0)
        self.assertIsInstance(timeout, parity.BuildTimeout)
        self.assertEqual(self.intervals, [0.5])
        self.assertIsNotNone(server.proc.poll())

    def test_one_build_kills_a_server_whose_index_call_outlives_its_limit(self):
        server, timeout, figures = self.one_build_on('<index status="ready"/>', 20)
        self.assertIsInstance(timeout, parity.BuildTimeout)
        self.assertEqual(self.intervals, [0.5])
        self.assertIsNotNone(server.proc.poll())

    def test_one_build_kills_a_server_past_its_limit_in_the_middle_of_an_answer(self):
        server, timeout, figures = self.one_build_on('<index status="ready"/>', 20, partial=True)
        self.assertIsInstance(timeout, parity.BuildTimeout)
        self.assertIsNotNone(server.proc.poll())

    def test_one_build_with_limit_0_waits_for_a_slow_build(self):
        server, timeout, figures = self.one_build_on('<index status="ready"/>', 1, limit=0)
        self.assertIsNone(timeout)
        self.assertGreaterEqual(figures["secs"], 1)

    def test_one_build_reads_the_load_as_the_build_ends_before_it_settles(self):
        events, real = [], (parity.load_averages, parity.time)
        parity.load_averages = lambda: events.append("load") or "2.00/1.00/0.50"
        parity.time = argparse.Namespace(monotonic=real[1].monotonic, sleep=lambda secs: events.append("settle"))
        try:
            server, timeout, figures = self.one_build_on('<index status="ready"/>', 0, limit=0, settle=3)
        finally:
            parity.load_averages, parity.time = real
        self.assertEqual(events, ["load", "settle"])
        self.assertEqual(figures["load"], "2.00/1.00/0.50")

    def test_one_build_times_the_launch_to_the_initialize_answer_and_not_the_tools_list_after_it(self):
        os.environ.update(STAND_IN_INIT_DELAY="0.3", STAND_IN_LIST_DELAY="1")
        try:
            server, timeout, figures = self.one_build_on('<index status="ready"/>', 0, limit=0, launch_delay=0.2)
        finally:
            del os.environ["STAND_IN_INIT_DELAY"], os.environ["STAND_IN_LIST_DELAY"]
        self.assertGreaterEqual(figures["init_ms"], 500)
        self.assertLess(figures["init_ms"], 1500)

    def test_one_build_waits_out_a_watchdog_that_fires_as_it_is_cancelled(self):
        class Late:
            """A watchdog whose function already passed its cancel check: it runs when joined."""

            def __init__(self, limit, function):
                self.function = function

            def start(self):
                pass

            def cancel(self):
                pass

            def join(self):
                self.function()

        server, timeout, figures = self.one_build_on('<index status="ready"/>', 0, timer=Late)
        self.assertIsInstance(timeout, parity.BuildTimeout)
        self.assertIsNone(figures)

    def compare_runs(self, calls, *flags, report=None):
        """`parity compare` over two answers files of `calls`, each a tool, a key, its ms in run a and in run b, None
        where the run did not ask it, its text in run a and in run b, the same on both where not given, and its
        arguments, none where not given: its exit code and its lines. With a `report` list, compare writes its whole
        report to a file under --out, and the list receives the file's lines."""
        with tempfile.TemporaryDirectory(prefix="compare-selftest.") as held:
            files = []
            for side in (0, 1):
                lines = [json.dumps({"meta": {"plan": 8, "tree": "/t"}})]
                for seq, (tool, key, *ms) in enumerate(calls):
                    texts, arguments = ms[2:4] or ("same", "same"), (ms[4:] or [{}])[0]
                    if ms[side] is not None:
                        lines.append(json.dumps({"seq": seq, "key": key, "tool": tool, "args": arguments, "parents": [],
                                                 "error": False, "ms": ms[side], "text": texts[side]}))
                files.append(Path(held) / f"{'ab'[side]}.jsonl")
                files[-1].write_text("\n".join(lines) + "\n")
            whole = Path(held) / "report.txt"
            flags += ("--out", str(whole)) if report is not None else ()
            argv, sys.argv = sys.argv, ["parity.py", "compare", *map(str, files), *flags]
            printed = io.StringIO()
            try:
                with contextlib.redirect_stdout(printed), self.assertRaises(SystemExit) as exited:
                    parity.main()
            finally:
                sys.argv = argv
            if report is not None:
                report += whole.read_text().splitlines()
        return exited.exception.code, printed.getvalue().splitlines()

    TIMED = [("grep", "grep 1", 100, 300), ("grep", "grep 2", 1200, 200), ("find_callers", "find_callers 1", 50, 950),
             ("find_callers", "find_callers 2", 50, 1000), ("list_dir", "list_dir 1", 900, None)]

    def test_compare_timing_sums_each_tool_and_lists_the_slow_calls(self):
        code, lines = self.compare_runs(self.TIMED, "--timing")
        start = lines.index("ms of the calls both runs asked, per tool:")
        self.assertEqual(lines[start + 2:start + 7], [
            f"{'find_callers':22} {2:6} {100:10.1f} {1950:10.1f} {'+1850.0%':>7}",
            f"{'grep':22} {2:6} {1300:10.1f} {500:10.1f} {'-61.5%':>7}",
            "calls of 1000 ms or more on either side: 2",
            f"  a {1200:9.1f}  b {200:9.1f}  grep 2",
            f"  a {50:9.1f}  b {1000:9.1f}  find_callers 2",
        ])
        self.assertEqual(code, 1, lines)

    def test_compare_prints_no_timing_unless_asked(self):
        code, lines = self.compare_runs(self.TIMED)
        self.assertNotIn("ms of the calls both runs asked, per tool:", lines)
        self.assertEqual(code, 1, lines)

    def test_compare_timing_leaves_the_verdict_to_the_answers(self):
        code, lines = self.compare_runs(self.TIMED[:4], "--timing")
        self.assertIn("calls of 1000 ms or more on either side: 2", lines)
        self.assertEqual(code, 0, lines)

    DROPPED = [("find_callers", "find_callers 1", 1, 1, '<callers>\n<match total="0">\n</match>\n</callers>',
                '<callers>\n<match total="0">\n<ambiguous name="run"/>\n<ambiguous name="use"/>\n</match>\n</callers>'),
               ("find_callers", "find_callers 2", 1, 1, '<callers>\n<ambiguous name="x"/>\n<ref name="a"/>\n</callers>',
                '<callers>\n<ref name="b"/>\n</callers>'),
               ("grep", "grep 1", 1, 1, '<grep>\n<ambiguous name="x"/>\n</grep>',
                '<grep>\n<ambiguous name="x"/>\n</grep>')]

    def test_compare_counts_the_lines_drop_lines_deletes_and_the_answers_they_alone_explain(self):
        code, lines = self.compare_runs(self.DROPPED, "--drop-lines", "^<ambiguous ")
        start = lines.index(f"{'tool':22} {'calls':>6} {'differ':>6} {'only-a':>6} {'only-b':>6} {'masked':>6} "
                            f"{'drop-a':>6} {'drop-b':>6} {'drop-only':>9}")
        self.assertEqual(lines[start + 1:start + 3], [
            f"{'find_callers':22} {2:6} {2:6} {0:6} {0:6} {1:6} {1:6} {2:6} {1:9}",
            f"{'grep':22} {1:6} {0:6} {0:6} {0:6} {0:6} {0:6} {0:6} {0:9}",
        ])
        self.assertEqual(code, 1, lines)

    def test_compare_counts_the_lines_dropped_from_an_answer_its_confidence_floor_leaves_out(self):
        floored = [("find_callers", "find_callers 1", 1, 1, "<callers>\n</callers>",
                    '<callers>\n<ambiguous name="x"/>\n</callers>', {"min_confidence": "high"})]
        code, lines = self.compare_runs(floored, "--mask-floor", "--drop-lines", "^<ambiguous ")
        self.assertIn(f"{'find_callers':22} {1:6} {1:6} {0:6} {0:6} {0:6} {0:6} {1:6} {0:9}", lines)
        self.assertEqual(code, 0, lines)

    def test_compare_refuses_a_pattern_that_is_not_a_regular_expression_as_a_usage_error(self):
        for option, pattern in (("--mask-text", "("), ("--drop-lines", "[")):
            with self.subTest(option=option):
                with self.assertRaises(re.error) as invalid:
                    re.compile(pattern)
                refused, printed = io.StringIO(), io.StringIO()
                with tempfile.TemporaryDirectory(prefix="compare-selftest.") as held:
                    absent = [str(Path(held) / name) for name in ("a.jsonl", "b.jsonl")]
                    argv, sys.argv = sys.argv, ["parity.py", "compare", *absent, option, pattern]
                    try:
                        with contextlib.redirect_stdout(printed), contextlib.redirect_stderr(refused), \
                                self.assertRaises(SystemExit) as exited:
                            parity.main()
                    finally:
                        sys.argv = argv
                self.assertEqual((exited.exception.code, printed.getvalue()), (2, ""))
                self.assertEqual(refused.getvalue().splitlines()[-1],
                                 f"parity.py compare: error: argument {option}: not a regular expression: "
                                 f"{pattern!r} ({invalid.exception})")

    def test_compare_counts_no_dropped_lines_unless_asked(self):
        code, lines = self.compare_runs(self.DROPPED)
        self.assertIn(f"{'tool':22} {'calls':>6} {'differ':>6} {'only-a':>6} {'only-b':>6}", lines)
        self.assertEqual(code, 1, lines)

    RECORDS = [("find_callers", "find_callers 1", 1, 1,
                '<callers>\n<ref name="a" kind="call" at="1"/>\n<ref name="keep" kind="call" at="3"/>\n</callers>',
                '<callers>\n<ref name="keep" kind="call" at="4"/>\n<ambiguous name="y"/>\n<ambiguous name="x"/>\n'
                '</callers>'),
               ("grep", "grep 1", 1, 1, "<grep>\nnote a\n</grep>", "<grep>\nnote b\n</grep>")]

    def test_compare_records_lists_what_only_one_side_holds_once_masked(self):
        code, lines = self.compare_runs(self.RECORDS, "--records", "--mask", "at")
        start = lines.index("=== find_callers #1: {}")
        self.assertEqual(lines[start:start + 12], [
            "=== find_callers #1: {}",
            "only a: 1 records",
            "  ref kind=call: 1",
            '    <ref name="a" kind="call"/>',
            "only b: 2 records",
            "  ambiguous kind=-: 2",
            '    <ambiguous name="x"/>',
            '    <ambiguous name="y"/>',
            "",
            "=== grep #1: {}",
            "only a: 0 records",
            "only b: 0 records",
        ])
        self.assertEqual(code, 1, lines)

    def test_compare_records_prints_lines_records_per_tag_and_kind_and_counts_them_all(self):
        code, lines = self.compare_runs(self.RECORDS, "--records", "--mask", "at", "--lines", "1")
        start = lines.index("only b: 2 records")
        self.assertEqual(lines[start + 1:start + 4], ["  ambiguous kind=-: 2", '    <ambiguous name="x"/>', ""])
        self.assertEqual(code, 1, lines)

    def test_compare_out_keeps_the_records_in_its_file(self):
        report = []
        code, lines = self.compare_runs(self.RECORDS, "--records", "--mask", "at", report=report)
        self.assertIn('    <ambiguous name="y"/>', report)
        self.assertNotIn('    <ambiguous name="y"/>', lines)
        self.assertEqual(lines[-1], "DIFFERENT once masked")
        self.assertEqual(code, 1, lines)

    def test_compare_records_lists_a_record_whose_every_attribute_is_masked(self):
        calls = [("find_callers", "find_callers 1", 1, 1, '<callers>\n<ref name="a"/>\n</callers>',
                  "<callers>\n</callers>")]
        code, lines = self.compare_runs(calls, "--records", "--mask", "name")
        start = lines.index("=== find_callers #1: {}")
        self.assertEqual(lines[start + 1:start + 5],
                         ["only a: 1 records", "  ref kind=-: 1", "    <ref/>", "only b: 0 records"])
        self.assertEqual(code, 1, lines)

    def test_compare_out_writes_the_whole_report_and_prints_its_counts_and_verdict(self):
        report = []
        code, lines = self.compare_runs(self.RECORDS, report=report)
        self.assertTrue(lines[0].startswith("whole report: "), lines)
        self.assertEqual(lines[1:5], report[:4])
        self.assertEqual(lines[1], "calls: a=2 b=2 differ=2 one-sided=0")
        self.assertEqual(lines[5:], ["", "DIFFERENT"])
        self.assertIn("=== find_callers #1: {}", report)
        self.assertIn("=== grep #1: {}", report)
        self.assertIn("-note a", report)
        self.assertIn("+note b", report)
        self.assertEqual(report[-2:], ["", "DIFFERENT"])
        self.assertEqual(code, 1, lines)

    def test_compare_out_naming_an_answers_file_reads_it_before_writing_the_report(self):
        with tempfile.TemporaryDirectory(prefix="compare-selftest.") as held:
            a, b = Path(held) / "a.jsonl", Path(held) / "b.jsonl"
            for path, text in ((a, "x"), (b, "y")):
                call = {"seq": 1, "key": "grep 1", "tool": "grep", "args": {}, "parents": [], "error": False, "ms": 1,
                        "text": text}
                path.write_text(json.dumps({"meta": {}}) + "\n" + json.dumps(call) + "\n")
            argv, sys.argv = sys.argv, ["parity.py", "compare", str(a), str(b), "--out", str(b)]
            try:
                with contextlib.redirect_stdout(io.StringIO()), self.assertRaises(SystemExit) as exited:
                    parity.main()
            finally:
                sys.argv = argv
            self.assertIn("+y", b.read_text().splitlines())
        self.assertEqual(exited.exception.code, 1)

    def call_with_cost(self, counters, *flags):
        """`parity call --cost` over stand-in servers whose counters read `counters` in turn: its exit code, each
        server's start, index, asks and counter reads in order, and the lines it printed."""
        events = []

        class Server:
            def __init__(self, command, env):
                events.append(("start", *command))
                self.dialect = parity.Dialect({"index_repo": {}, "find_callers": {"properties": {"name": {}}}})
                self.proc = argparse.Namespace(pid=4242)

            def call(self, tool, arguments):
                events.append(("index",) if tool == "index_repo" else ("ask",))
                return '<index status="ready"/>' if tool == "index_repo" else "answer", False

            def close(self):
                return ""

        def rusage(pid):
            events.append(("read",))
            return next(readings)

        real, readings = (parity.Server, parity.rusage, sys.platform), iter(counters)
        parity.Server, parity.rusage, sys.platform = Server, rusage, "darwin"
        argv, sys.argv = sys.argv, ["parity.py", "call", "kartta-mcp", str(self.tree), "find_callers", '{"name": "a"}',
                                    "--quiet", "--cost", *flags]
        out = io.StringIO()
        try:
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO()), \
                    self.assertRaises(SystemExit) as end:
                parity.main()
        finally:
            parity.Server, parity.rusage, sys.platform = real
            sys.argv = argv
        return end.exception.code, events, out.getvalue().splitlines()

    def test_call_cost_reads_one_pass_inside_each_session(self):
        code, events, lines = self.call_with_cost([(1e9, 1.0), (1.5e9, 1.2), (3e9, 2.0), (3.4e9, 2.1)],
                                                  "--repeat", "2", "--restarts", "2")
        session = [("start", "kartta-mcp"), ("index",), ("read",), ("ask",), ("ask",), ("read",)]
        self.assertEqual((code, events), (0, session * 2))
        self.assertEqual(lines[-2:], [
            "cost per pass of the calls, server 1: 0.2500 G instructions, 100.00 ms user (read in the session, R=2)",
            "cost per pass of the calls, server 2: 0.2000 G instructions, 50.00 ms user (read in the session, R=2)",
        ])

    def test_call_cost_takes_one_pass(self):
        code, events, lines = self.call_with_cost([(1e9, 1.0), (1.1e9, 1.01)])
        self.assertEqual(len(events), 5)
        self.assertEqual(lines[-1], "cost per pass of the calls, server 1: 0.1000 G instructions, 10.00 ms user "
                                    "(read in the session, R=1)")

    def test_call_cost_refuses_no_pass(self):
        code, events, lines = self.call_with_cost([], "--repeat", "0")
        self.assertEqual((code, events), ("--cost takes --repeat 1 or more: it reads the cost of one pass", []))

    @unittest.skipUnless(sys.platform == "darwin", "libproc is macOS's")
    def test_rusage_reads_a_live_process_in_user_seconds(self):
        import resource
        child = subprocess.Popen([sys.executable, "-I", "-c", "import sys\nsys.stdin.readline()\n"
                                  "sum(range(20_000_000))\nprint(flush=True)\nsys.stdin.readline()\n"],
                                 stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        try:
            spent = resource.getrusage(resource.RUSAGE_CHILDREN).ru_utime
            before = parity.rusage(child.pid)
            child.stdin.write(b"\n")
            child.stdin.flush()
            child.stdout.readline()
            after = parity.rusage(child.pid)
        finally:
            child.stdin.close()
            child.stdout.close()
            child.wait()
        spent = resource.getrusage(resource.RUSAGE_CHILDREN).ru_utime - spent
        self.assertGreater(after[0] - before[0], 100_000_000)
        self.assertGreater(after[1], before[1])
        self.assertAlmostEqual(after[1], spent, delta=0.05 + spent / 10)

    def perf_argv(self, *argv):
        """`parity perf` with these arguments after the two binaries, over a stand-in build that records each tree and
        whether it was given a content cache: its exit code, the builds and the lines it printed."""
        builds = []

        def one_build(binary, root, cache_dir, settle, grep_index=None, threads=None, *, limit):
            builds.append((binary, Path(root).name, cache_dir is not None))
            return {"instr_g": 1.0, "secs": 3.0, "init_ms": 5.0, "peak_mib": 10.0, "rss_mib": 9.0, "maxrss_mib": 11.0,
                    "index": "indexed", "load": "1.00/0.50/0.25"}

        real, parity.one_build = parity.one_build, one_build
        argv, sys.argv = sys.argv, ["parity.py", "perf", "a-bin", "b-bin", *argv]
        out, err = io.StringIO(), io.StringIO()
        try:
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err), self.assertRaises(SystemExit) as end:
                parity.main()
        finally:
            parity.one_build, sys.argv = real, argv
        return end.exception.code, builds, out.getvalue().splitlines(), err.getvalue()

    def test_perf_runs_each_tree_in_each_mode_in_turn(self):
        other = self.root / "other"
        other.mkdir(exist_ok=True)
        code, builds, out, err = self.perf_argv(str(self.tree), str(other), "1", "--modes", "cold,warm")
        self.assertEqual(code, 0, err)
        self.assertEqual(builds, [
            ("a-bin", "tree", False), ("b-bin", "tree", False),
            ("a-bin", "tree", True), ("b-bin", "tree", True), ("a-bin", "tree", True), ("b-bin", "tree", True),
            ("a-bin", "other", False), ("b-bin", "other", False),
            ("a-bin", "other", True), ("b-bin", "other", True), ("a-bin", "other", True), ("b-bin", "other", True),
        ])
        runs = [line for line in out if " content cache, 1 rounds" in line]
        self.assertEqual([line.split(",")[:2] for line in runs], [
            [f"tree {self.tree}", " cold content cache"], [f"tree {self.tree}", " warm content cache"],
            [f"tree {other}", " cold content cache"], [f"tree {other}", " warm content cache"],
        ])

    def test_perf_refuses_every_tree_when_one_must_not_be_measured(self):
        code, builds, out, err = self.perf_argv(str(self.tree), str(Path.home().resolve()), "1")
        self.assertEqual((code, builds), (2, []))
        self.assertIn("refusing", err)

    def test_perf_warm_is_modes_warm(self):
        code, builds, out, err = self.perf_argv(str(self.tree), "1", "--warm")
        self.assertEqual([warm for _, _, warm in builds], [True] * 4)
        code, builds, out, err = self.perf_argv(str(self.tree), "1", "--warm", "--modes", "cold")
        self.assertEqual((code, builds), ("--warm is --modes warm: give one of them", []))
        code, builds, out, err = self.perf_argv(str(self.tree), "1", "--modes", "hot")
        self.assertEqual((code, builds), (2, []))
        self.assertIn("modes are cold and warm", err)

    def diffcall(self, answers, *argv, files=None, tools="explicit"):
        """`parity diffcall` over stand-in servers, the binary named a answering `answers[key][0]` and the one named b
        `answers[key][1]`, with `files`, each a list of (key, text) per answers file, written as two answers files of
        the tree that record the set `tools` and passed after --from: its exit code, the calls each server was asked and
        the lines it printed."""
        asked, self.indexed = collections.defaultdict(list), collections.defaultdict(list)
        indexed, served = self.indexed, []
        self.served = served

        class Server:
            def __init__(self, command, env):
                served.append(env["KARTTA_TOOLS"])
                self.binary = command[0]
                self.dialect = parity.Dialect({"index_repo": {"properties": {"root": {}}},
                                               "index_stats": {"properties": {"coverage": {}}},
                                               "refresh": {"properties": {"paths": {}}},
                                               "grep": {"properties": {"patterns": {}, "max_results": {}}}})

            def call(self, tool, arguments):
                if tool == "index_repo":
                    indexed[self.binary].append((arguments["root"], len(asked[self.binary])))
                    return '<index status="ready"/>', False
                key = parity.key_of(tool, arguments)
                asked[self.binary].append(key)
                text = answers[key]["ab".index(self.binary)]
                return text, text.startswith("refused")

            def close(self):
                return ""

        with tempfile.TemporaryDirectory(prefix="diffcall-selftest.") as held:
            paths = []
            for side, calls in enumerate(files or []):
                lines = [json.dumps({"meta": {"plan": 8, "tree": str(self.tree), "tools": tools}})]
                for seq, (key, text, *unkeyed) in enumerate(calls):
                    tool, _, raw = key.partition(" ")
                    lines.append(json.dumps({"seq": seq, "key": key, "tool": tool, "args": json.loads(raw),
                                             "parents": [], "error": False, "ms": 1, "text": text,
                                             **({"unkeyed": unkeyed[0]} if unkeyed else {})}))
                paths.append(Path(held) / f"{'ab'[side]}.jsonl")
                paths[-1].write_text("\n".join(lines) + "\n")
            real, parity.Server = parity.Server, Server
            argv, sys.argv = sys.argv, ["parity.py", "diffcall", "a", "b", str(self.tree), *argv,
                                        *(["--from", *map(str, paths)] if files else [])]
            out = io.StringIO()
            try:
                with contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO()), \
                        self.assertRaises(SystemExit) as end:
                    parity.main()
            finally:
                parity.Server, sys.argv = real, argv
        return end.exception.code, dict(asked), out.getvalue().splitlines()

    @staticmethod
    def grep_key(pattern):
        return parity.key_of("grep", {"patterns": [pattern]})

    def test_diffcall_from_asks_only_the_calls_two_answers_files_differ_in(self):
        same, moved, kept, only = (self.grep_key(pattern) for pattern in ("same", "moved", "kept", "only"))
        files = [[(same, "<grep/>"), (moved, '<grep>\n<hit at="1"/>\n</grep>'), (kept, "<grep/>"), (only, "x")],
                 [(same, "<grep/>"), (moved, '<grep>\n<hit at="2"/>\n</grep>'), (kept, "<grep>\n</grep>")]]
        answers = {moved: ('<grep>\n<hit at="1"/>\n</grep>', '<grep>\n<hit at="2"/>\n</grep>'),
                   kept: ("<grep/>", "<grep/>")}
        code, asked, lines = self.diffcall(answers, files=files)
        self.assertEqual(asked, {"a": [moved, kept], "b": [moved, kept]})
        self.assertEqual(lines[0], f"=== 1/2 {moved}")
        self.assertIn('    <hit at="2"/>', lines)
        self.assertIn(f"=== 2/2 {kept}", lines)
        self.assertEqual(lines[-1], "asked again 2 calls that differ between the answers files: 1 differ, 1 agree, "
                                    "0 answered an error; 1 calls only one file holds, not asked")
        self.assertEqual(code, 1)

    def test_diffcall_from_compact_files_asks_that_set_and_prints_the_lines_that_differ(self):
        moved = self.grep_key("moved")
        code, asked, lines = self.diffcall({moved: ("same\nold", "same\nnew")}, files=[[(moved, "x")], [(moved, "y")]],
                                           tools="compact")
        self.assertEqual((code, self.served), (1, ["compact"] * 2))
        self.assertEqual(lines[3:-1], ["--- a", "+++ b", "@@ -2 +2 @@", "-old", "+new"])

    def test_diffcall_from_sends_each_binary_the_arguments_its_file_kept_out_of_the_key(self):
        capped, sent = self.grep_key("capped"), parity.key_of("grep", {"patterns": ["capped"], "max_results": 0})
        files = [[(capped, "x")], [(capped, "y", {"max_results": 0})]]
        code, asked, lines = self.diffcall({capped: ("<grep/>", None), sent: (None, "<grep/>")}, files=files)
        self.assertEqual((code, asked), (0, {"a": [capped], "b": [sent]}))
        self.assertEqual(lines[0], f"=== 1/1 {capped}")

    def test_answers_records_the_arguments_kept_out_of_the_key(self):
        out = io.StringIO()
        plan = parity.Plan(argparse.Namespace(call=lambda tool, arguments: (json.dumps(arguments), False)), out)
        plan.ask("grep", {"patterns": ["x"]}, unkeyed={"max_results": 0})
        plan.ask("grep", {"patterns": ["y"]})
        first, second = (json.loads(line) for line in out.getvalue().splitlines())
        self.assertEqual(first["unkeyed"], {"max_results": 0})
        self.assertEqual(first["text"], '{"patterns": ["x"], "max_results": 0}')
        self.assertNotIn("unkeyed", second)

    def test_diffcall_from_indexes_the_root_below_the_tree_before_its_calls(self):
        top = str(self.tree.resolve())
        below = str(Path(top, "below"))
        stats = parity.key_of("index_stats", {"root": below})
        code, asked, lines = self.diffcall({stats: ("<stats/>", "<stats/>")}, files=[[(stats, "x")], [(stats, "y")]])
        self.assertEqual((code, asked), (0, {"a": [stats], "b": [stats]}))
        self.assertEqual(self.indexed, {"a": [(top, 0), (below, 0)], "b": [(top, 0), (below, 0)]})

    def test_diffcall_from_counts_a_refresh_that_differs_only_in_its_time_as_agreeing(self):
        refresh = parity.key_of("refresh", {"paths": ["x"]})
        answers = {refresh: ('<refresh elapsed_ms="1" changed="0"/>', '<refresh elapsed_ms="2" changed="0"/>')}
        code, asked, lines = self.diffcall(answers, files=[[(refresh, "x")], [(refresh, "y")]])
        self.assertIn("0 differ, 1 agree", lines[-1])
        self.assertEqual(code, 0)

    def test_diffcall_from_exits_2_when_a_call_answers_an_error(self):
        moved = self.grep_key("moved")
        code, asked, lines = self.diffcall({moved: ("<grep/>", "refused")}, files=[[(moved, "x")], [(moved, "y")]])
        self.assertIn("0 differ, 0 agree, 1 answered an error", lines[-1])
        self.assertEqual(code, 2)

    def test_diffcall_from_asks_nothing_when_no_call_differs(self):
        same = self.grep_key("same")
        code, asked, lines = self.diffcall({}, files=[[(same, "x")], [(same, "x")]])
        self.assertEqual((code, asked), (0, {}))
        self.assertEqual(lines, ["no call differs between the answers files; 0 calls only one of them holds, "
                                 "not asked"])

    def test_diffcall_asks_one_call_named_on_the_command_line(self):
        moved = self.grep_key("moved")
        code, asked, lines = self.diffcall({moved: ("<grep/>", "<grep/>")}, "grep", '{"patterns": ["moved"]}')
        self.assertEqual((code, asked), (0, {"a": [moved], "b": [moved]}))
        self.assertEqual(lines[:2], ["a: <grep/>", "b: <grep/>"])

    def test_diffcall_takes_one_call_or_two_answers_files(self):
        for argv, files in ((("grep", '{"patterns": ["x"]}'), [[], []]), ((), None), (("grep",), None)):
            code, asked, lines = self.diffcall({}, *argv, files=files)
            self.assertEqual(code, "diffcall takes a tool and its JSON arguments, or --from <a.jsonl> <b.jsonl>")

    BODY_LOCAL = "\n".join([
        '<outline of="src/a.rs" total="9">',
        '<symbol name="outer" qn="m::outer" kind="function" lines="1-10"/>',
        *(f'<symbol name="inner{n}" in="m::outer" kind="function" lines="{n + 1}-{n + 1}"/>' for n in range(1, 6)),
        '<symbol name="LIMIT" in="m::outer" kind="constant" lines="8-8"/>',
        '<symbol name="tests" kind="namespace" lines="12-20"/>',
        '<symbol name="case" qn="tests::case" in="tests" kind="function" lines="13-15"/>',
        "</outline>"])

    def answers_run(self, sample, tools="explicit", refused=None):
        """`parity answers` over stand-in servers whose one Rust file outlines BODY_LOCAL, sampling `sample`
        callables: its meta line and its calls. A server of the compact set answers every call "compact", and one of
        the explicit set an error to the tool `refused`. `self.left` holds the files the run left, over an earlier
        run's answers."""
        import languages
        outline = self.BODY_LOCAL

        class Server:
            def __init__(self, command, env):
                self.compact = env["KARTTA_TOOLS"] == "compact"
                self.dialect = parity.Dialect({} if self.compact else {"index_repo": {}})

            def call(self, tool, arguments):
                if self.compact:
                    return "compact", False
                if tool == refused:
                    return "refused", True
                if tool == "index_repo":
                    return '<index status="ready"/>', False
                if tool == "index_stats" and arguments.get("coverage"):
                    return '<coverage>\n<language name="rust" files="1"/>\n</coverage>', False
                if tool == "glob_files" and arguments.get("globs") == languages.globs("rust"):
                    return "src/a.rs", False
                if tool == "find_callers":
                    return '<ref name="far" hops="2"/>', False
                return outline if tool == "file_outline" else "", False

            def close(self):
                return ""

        with tempfile.TemporaryDirectory(prefix="answers-selftest.") as held:
            out = Path(held) / "answers.jsonl"
            out.write_text("earlier")
            args = argparse.Namespace(binary="kartta-mcp", tree=str(self.tree), out=str(out), stride=1, sample=sample,
                                      threads=1, grep_index=None, cache_dir=None, below=None, tools=tools)
            real, parity.Server = parity.Server, Server
            try:
                with contextlib.redirect_stderr(io.StringIO()):
                    parity.answers(args)
            finally:
                parity.Server = real
                self.left = [path.name for path in Path(held).iterdir()]
            records = [json.loads(line) for line in out.read_text().splitlines()]
        return records[0]["meta"], [record for record in records if "tool" in record]

    def answers_callers(self, sample):
        """The arguments of every find_callers of an explicit run, and its meta line."""
        meta, calls = self.answers_run(sample)
        return [call["args"] for call in calls if call["tool"] == "find_callers"], meta

    def test_answers_asks_each_compact_tool_about_what_the_explicit_tools_pick(self):
        meta, calls = self.answers_run(7, tools="compact")
        self.assertEqual(meta["tools"], "compact")
        self.assertEqual({call["tool"] for call in calls},
                         {"index_stats", "glob", "grep", "read_definitions", "find_usages", "find_call_path"})
        self.assertEqual({call["text"] for call in calls}, {"compact"})
        asked = [(call["tool"], call["args"]) for call in calls]
        for shape in (("read_definitions", {"names": "src/a.rs"}), ("find_usages", {"of": "src/a.rs"}),
                      ("find_usages", {"of": "src/a.rs:1-10"}),
                      ("find_usages", {"of": "m::outer", "language": "rust"}),
                      ("find_call_path", {"from": "far", "to": "m::outer@src/a.rs:1", "language": "rust"}),
                      ("find_usages", {"of": parity.MISSING_NAME})):
            self.assertIn(shape, asked)
        usages = [args for tool, args in asked if tool == "find_usages"]
        self.assertTrue(any(isinstance(args["of"], list) for args in usages))
        self.assertTrue(any(args.get("exact") for args in usages))
        self.assertTrue(any(args.get("depth", 1) > 1 for args in usages))
        keys = {call["key"] for call in calls}
        self.assertEqual([call for call in calls if not keys.issuperset(call["parents"])], [])
        self.assertEqual(self.answers_run(7)[0]["tools"], "explicit")

    def test_answers_leaves_no_answers_file_where_the_index_or_a_pick_fails(self):
        for refused in ("index_repo", "file_outline"):
            with self.assertRaisesRegex(SystemExit, "refused"):
                self.answers_run(7, tools="compact", refused=refused)
            self.assertEqual(self.left, ["answers.jsonl.partial"])
        self.answers_run(7, tools="compact")
        self.assertEqual(self.left, ["answers.jsonl"])

    def test_a_compact_build_that_fails_or_still_runs_is_read_from_its_plain_line(self):
        answers = iter([("/r: building, 901 s so far", False), ("/r: failed: no room - a call builds it again", False)])
        asked = []

        def ask(tool, arguments):
            asked.append(tool)
            return next(answers)

        answer, failed = parity.wait_built(ask, "[repository /r]\n/r: building, 900 s so far", False, pause=0)
        self.assertEqual((asked, failed), (["index_stats"] * 2, True))
        self.assertIn("no room", answer)
        built = "[repository /r]\n== .\nsrc/"
        self.assertEqual(parity.wait_built(ask, built, False), (built, False))

    def test_call_and_diffcall_start_servers_of_the_tool_set_they_are_given(self):
        for argv in (["call", "a", str(self.tree)], ["diffcall", "a", "b", str(self.tree)]):
            for flags, served in (([], "explicit"), (["--tools", "compact"], "compact")):
                with mock.patch.object(sys, "argv", ["parity.py", *argv, "grep", "{}", *flags]), \
                        mock.patch.object(parity, "Server", side_effect=SystemExit) as server, \
                        self.assertRaises(SystemExit):
                    parity.main()
                self.assertEqual(server.call_args.args[1]["KARTTA_TOOLS"], served, argv)

    def test_compare_and_diffcall_refuse_answers_files_of_two_tool_sets(self):
        with tempfile.TemporaryDirectory(prefix="sets-selftest.") as held:
            a, b = str(Path(held) / "a.jsonl"), str(Path(held) / "b.jsonl")
            Path(a).write_text(json.dumps({"meta": {}}) + "\n")
            Path(b).write_text(json.dumps({"meta": {"tools": "compact"}}) + "\n")
            for argv in (["compare", a, b], ["diffcall", "a", "b", str(self.tree), "--from", a, b]):
                err = io.StringIO()
                with mock.patch.object(sys, "argv", ["parity.py", *argv]), contextlib.redirect_stderr(err), \
                        self.assertRaises(SystemExit) as exited:
                    parity.main()
                self.assertEqual(exited.exception.code, 2)
                self.assertIn(f"{a} holds answers of the explicit tool set, {b} of the compact set", err.getvalue())

    def test_answers_asks_find_callers_of_a_function_nested_in_a_function(self):
        callers, meta = self.answers_callers(0)
        self.assertIn({"name": "inner1", "languages": ["rust"]}, callers)
        self.assertEqual([call["name"] for call in callers if call["name"] in ("tests::case", "m::outer")], [])
        self.assertEqual(meta["plan"], 9)

    def test_answers_asks_about_a_body_local_function_the_callable_sample_left_out(self):
        symbols = parity.outline_symbols("rust", "src/a.rs", "k", self.BODY_LOCAL)
        self.assertEqual([symbol["query"] for symbol in parity.sample(symbols, parity.CALLABLE, 1)], ["inner1"])
        callers, meta = self.answers_callers(1)
        self.assertIn({"name": "inner1", "languages": ["rust"]}, callers)
        self.assertIn({"name": "inner3", "languages": ["rust"]}, callers)

    def pair(self, answer, *trees, out_dir=None):
        """`parity pair` of the revisions base and tip over `trees`, with no build and a stand-in server whose index of
        a tree reads `answer(binary, tree's name)`: its exit code, its lines and its out-dir."""
        self.threads = threads = []

        class Server:
            def __init__(self, command, env):
                threads.append(env["KARTTA_THREADS"])
                self.binary = command[0]
                self.dialect = parity.Dialect({"index_repo": {}})

            def call(self, tool, arguments):
                return answer(self.binary, Path(arguments["root"]).name) if tool == "index_repo" else "", False

            def close(self):
                return ""

        out_dir = out_dir or Path(self.enterContext(tempfile.TemporaryDirectory(prefix="pair-selftest.")))
        real, argv = (parity.Server, parity.built), sys.argv
        parity.Server, parity.built = Server, lambda args: f"{args.rev}-bin"
        sys.argv = ["parity.py", "pair", "base", "tip", str(out_dir), *trees]
        out = io.StringIO()
        try:
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO()), \
                    self.assertRaises(SystemExit) as end:
                parity.main()
        finally:
            (parity.Server, parity.built), sys.argv = real, argv
        return end.exception.code, out.getvalue().splitlines(), out_dir

    def test_pair_ends_with_the_verdict_of_each_tree_and_keeps_their_reports(self):
        code, lines, out_dir = self.pair(lambda binary, tree: f'<index of="{binary if tree == "b" else tree}"/>',
                                         "t/a", "t/b", "t/c")
        summary = lines[lines.index("== summary") + 1:]
        self.assertEqual(code, 1)
        self.assertEqual([line.split(":")[0] for line in summary], ["a", "b", "c"])
        self.assertEqual([line.split()[-1] for line in summary], ["IDENTICAL", "DIFFERENT", "IDENTICAL"])
        self.assertIn(" differ=1 ", summary[1])
        self.assertEqual((out_dir / "summary.txt").read_text().splitlines(), summary)
        self.assertIn('+<index of="tip-bin"/>', (out_dir / "b-compare.txt").read_text().splitlines())
        self.assertNotIn('+<index of="tip-bin"/>', lines)

    def test_pair_exits_2_at_an_answers_run_that_fails_and_names_its_tree_and_side(self):
        code, lines, _ = self.pair(
            lambda binary, tree: f'<index status="{"failed" if (tree, binary) == ("b", "tip-bin") else "ready"}"/>',
            "t/a", "t/b", "t/c")
        self.assertEqual(code, 2)
        self.assertEqual(lines[-1], "b: the tip answers run failed")
        self.assertTrue(lines[-2].startswith("a: calls: ") and lines[-2].endswith(" IDENTICAL"), lines)

    def test_pair_exits_2_at_a_compare_that_fails_and_starts_no_other_tree(self):
        with mock.patch.object(parity, "compare_report", side_effect=ValueError):
            code, lines, out_dir = self.pair(lambda binary, tree: '<index status="ready"/>', "t/a", "t/b")
        self.assertEqual((code, lines[-1]), (2, "a: the compare failed"))
        self.assertEqual(list(out_dir.glob("b-*")), [])

    def test_pair_exits_2_where_a_file_stands_at_its_out_dir(self):
        taken = self.root / "taken"
        taken.write_text("")
        code, lines, _ = self.pair(lambda binary, tree: "", "t/a", out_dir=taken)
        self.assertEqual((code, lines), (2, []))

    def test_pair_gives_its_servers_two_threads_unless_told_another_count(self):
        for given, sent in (((), "2"), (("--threads", "0"), "0")):
            self.pair(lambda binary, tree: '<index status="ready"/>', "t/a", *given)
            self.assertEqual(self.threads, [sent, sent])

    def test_pair_refuses_two_trees_whose_files_would_share_names(self):
        code, lines, _ = self.pair(lambda binary, tree: "", "t/a", "u/a")
        self.assertEqual((code, lines), (2, []))

    def test_limit_defaults_to_1800_seconds(self):
        one_build, calls = stand_in()
        real, parity.one_build = parity.one_build, one_build
        argv, sys.argv = sys.argv, ["parity.py", "perf", "a-bin", "b-bin", str(self.tree), "1"]
        try:
            with contextlib.redirect_stdout(io.StringIO()), self.assertRaises(SystemExit):
                parity.main()
        finally:
            parity.one_build, sys.argv = real, argv
        self.assertEqual(calls[1:], [("a-bin", 1800), ("b-bin", 1800)])


class Help(unittest.TestCase):
    def help(self, *action):
        with tempfile.TemporaryDirectory(prefix="perf-selftest-help.") as held:
            missing = Path(held).resolve() / "config.toml"
            return subprocess.run([sys.executable, "-I", str(ROUTER), "parity", *action, "--help"], capture_output=True,
                                  text=True, stdin=subprocess.DEVNULL,
                                  env=dict(os.environ, HARNESS_CONFIG=str(missing)))

    def test_a_parity_command_prints_its_own_usage(self):
        for action, argument in (("call", "calls"), ("diffcall", "arguments"), ("compare", "--mask-text"),
                                 ("rev", "--repo")):
            done = self.help(action)
            self.assertEqual(done.returncode, 0, done.stderr)
            self.assertTrue(done.stdout.startswith(f"usage: parity.py {action} "), done.stdout)
            self.assertIn(argument, done.stdout)
            self.assertNotIn("Parity harness for kartta", done.stdout)

    def test_an_action_of_a_file_of_its_own_prints_its_docstring(self):
        done = self.help("selftest")
        self.assertEqual((done.returncode, done.stdout), (0, inspect.cleandoc(__doc__) + "\n"), done.stderr)


STAND_IN_SERVER = """import json, sys
for line in sys.stdin:
    message = json.loads(line)
    if "id" not in message:
        continue
    result = {}
    if message["method"] == "tools/list":
        result = {"tools": [{"name": name} for name in ("index_repo", "index_stats", "find_callers")]}
    elif message["method"] == "tools/call":
        arguments = message["params"]["arguments"]
        index = '<index status="failed"/>' if sys.argv[1:] == ["fail"] else '<index status="ready"/>'
        text = index if message["params"]["name"] == "index_repo" else json.dumps(arguments)
        result = {"content": [{"type": "text", "text": text}], "isError": arguments.get("fail", False)}
    print(json.dumps({"jsonrpc": "2.0", "id": message["id"], "result": result}), flush=True)
sys.stderr.write("counted 7 visits\\n")
"""


FAKE_SAMPLE = """import sys, time
from pathlib import Path
if sys.argv[2] == "9":
    sys.exit("cannot examine the process")
time.sleep(1)
Path(sys.argv[sys.argv.index("-file") + 1]).write_text(" ".join(sys.argv[1:3]))
"""


class Replay(unittest.TestCase):
    """`parity replay` against a stand-in server, on a clock that each call moves by the ms its arguments name."""

    CALLS = [{"name": "a", "ms": 10}, {"name": "b", "ms": 1100}, {"name": "c", "ms": 5, "fail": True},
             {"name": "d", "ms": 900}]

    @classmethod
    def setUpClass(cls):
        held = tempfile.TemporaryDirectory(prefix="replay-selftest.")
        cls.addClassCleanup(held.cleanup)
        cls.root = Path(held.name).resolve()
        (cls.root / "config.toml").write_text(
            f'[kartta]\ncheckout = "{cls.root.as_posix()}"\n[paths]\ncache = "{(cls.root / "cache").as_posix()}"\n')
        os.environ["HARNESS_CONFIG"] = str(cls.root / "config.toml")
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        global replay
        import replay
        cls.server = cls.root / "stand_in_server.py"
        cls.server.write_text(STAND_IN_SERVER)
        cls.sample = cls.root / "fake_sample.py"
        cls.sample.write_text(FAKE_SAMPLE)
        cls.answers = cls.root / "answers.jsonl"
        records = [{"meta": {}}, {"tool": "grep", "args": {"pattern": "x", "ms": 1}}]
        records += [{"tool": "find_callers", "args": arguments, "text": f"answer {arguments['name'].upper()}"}
                    for arguments in cls.CALLS]
        cls.answers.write_text("".join(json.dumps(record) + "\n" for record in records))

    def replay(self, *flags, passes=1, sample=None):
        """`parity replay` of the answers file's find_callers calls, with `sample` as its sample command when given:
        its exit value, its lines, its stderr and the servers it started."""
        clock, started, real = [0.0], [], (replay.parity.Server, replay.time, replay.SAMPLE)
        self.shown, self.asked, self.served = [], [], []

        def spawn(command, env):
            self.served.append(env["KARTTA_TOOLS"])
            server = real[0]([sys.executable, str(self.server), *(["fail"] if command[0] == "kartta-bad" else [])], env)
            ask = server.call

            def call(tool, arguments):
                answer = ask(tool, arguments)
                if tool == "find_callers":
                    self.shown.append(len(out.getvalue().splitlines()))
                    self.asked.append((command[0], arguments["name"]))
                clock[0] += arguments.get("ms", 0) * (2 if command[0] == "kartta-b" else 1) / 1000
                return answer

            server.call = call
            started.append(server)
            return server

        replay.parity.Server = spawn
        replay.time = argparse.Namespace(monotonic=lambda: clock[0])
        replay.SAMPLE = sample or replay.SAMPLE
        out, err = io.StringIO(), io.StringIO()
        try:
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = replay.main(["kartta-mcp", str(self.root), str(self.answers), "find_callers", "1", str(passes),
                                    *flags])
        finally:
            replay.parity.Server, replay.time, replay.SAMPLE = real
            for server in started:
                server.proc.stdout.close()
                server.stderr.close()
        return code, out.getvalue().splitlines(), err.getvalue(), started

    def test_prints_each_call_as_it_lands_and_counts_the_calls_past_the_bound(self):
        code, out, err, _ = self.replay("--each")
        self.assertIsNone(code, err)
        self.assertEqual(out, [
            'indexed: <index status="ready"/>',
            'pass 1 call 1/4: 10.0 ms {"name": "a", "ms": 10}',
            'pass 1 call 2/4: 1100.0 ms {"name": "b", "ms": 1100}',
            'pass 1 call 3/4: failed 5.0 ms {"name": "c", "ms": 5, "fail": true}',
            'pass 1 call 4/4: 900.0 ms {"name": "d", "ms": 900}',
            "pass 1: calls=4 failed=1 sum_s=2.01 p50=900.0 p90=1100.0 max=1100.0 over_1000ms=1",
        ])
        self.assertEqual(self.shown, [1, 2, 3, 4])

    def test_starts_servers_of_the_tool_set_the_answers_file_records(self):
        self.replay()
        self.assertEqual(self.served, ["explicit"])
        calls = self.answers.read_text().partition("\n")[2]
        self.answers = self.root / "compact.jsonl"
        self.answers.write_text(json.dumps({"meta": {"tools": "compact"}}) + "\n" + calls)
        self.replay("--other", "kartta-b")
        self.assertEqual(self.served, ["compact"] * 2)

    def test_strides_over_the_calls_and_counts_past_the_bound_given(self):
        code, out, err, _ = self.replay("--stride", "3", "--bound", "20", passes=2)
        self.assertIsNone(code, err)
        self.assertEqual(out[1:], [f"pass {number}: calls=2 failed=0 sum_s=0.91 p50=10.0 p90=900.0 max=900.0"
                                   " over_20ms=1" for number in (1, 2)])

    def test_prints_the_server_stderr_once_it_closes(self):
        code, out, err, _ = self.replay()
        self.assertTrue(err.endswith("server stderr:\ncounted 7 visits\n"), err)

    def test_names_the_server_pid_and_samples_that_server_from_the_first_pass_on(self):
        start_sample, sampled_at = replay.start_sample, []

        def starting(pid, seconds):
            sampled_at.append(replay.time.monotonic())
            return start_sample(pid, seconds)

        replay.start_sample = starting
        try:
            code, out, err, started = self.replay("--sample", "3", sample=[sys.executable, str(self.sample)])
        finally:
            replay.start_sample = start_sample
        self.assertIsNone(code, err)
        self.assertEqual(sampled_at, [0.0])
        pid = started[0].proc.pid
        path = Path(tempfile.gettempdir()) / f"replay-{pid}.sample.txt"
        self.addCleanup(path.unlink, missing_ok=True)
        lines = err.splitlines()
        self.assertEqual(lines[0], f"server pid {pid}")
        self.assertEqual(lines[1], f"sampling server pid {pid} for 3 s into {path}")
        self.assertIn("the passes ended before the sample did: the rest of it samples an idle server", lines)
        self.assertIn(f"sample: {path}", lines)
        self.assertEqual(path.read_text(), f"{pid} 3")

    def test_names_a_sample_that_failed_with_its_exit_and_output(self):
        code, out, err, _ = self.replay("--sample", "9", sample=[sys.executable, str(self.sample)])
        self.assertIsNone(code, err)
        self.assertIn("sample failed (exit 1): cannot examine the process", err.splitlines())

    def test_starts_no_server_to_sample_without_the_sample_tool(self):
        code, out, err, started = self.replay("--sample", "3", sample=[str(self.root / "missing")])
        self.assertEqual(code, f"harness parity replay: --sample needs {self.root / 'missing'}, which macOS ships")
        self.assertEqual(started, [])

    def test_keeps_the_calls_whose_arguments_or_answer_text_match(self):
        code, out, err, _ = self.replay("--match", '"name": "b"|answer D', "--each")
        self.assertIsNone(code, err)
        self.assertEqual(out[1:], [
            'pass 1 call 1/2: 1100.0 ms {"name": "b", "ms": 1100}',
            'pass 1 call 2/2: 900.0 ms {"name": "d", "ms": 900}',
            "pass 1: calls=2 failed=0 sum_s=2.00 p50=900.0 p90=1100.0 max=1100.0 over_1000ms=1",
        ])
        code, out, err, started = self.replay("--match", "answer E")
        self.assertEqual(code, f"harness parity replay: {self.answers} holds no find_callers call matching answer E")
        self.assertEqual(started, [])

    def test_asks_each_call_of_a_second_binary_in_turn_and_times_each_server_apart(self):
        code, out, err, started = self.replay("--other", "kartta-b", "--each")
        self.assertIsNone(code, err)
        self.assertEqual(self.asked, [("kartta-mcp", "a"), ("kartta-b", "a"), ("kartta-b", "b"), ("kartta-mcp", "b"),
                                      ("kartta-mcp", "c"), ("kartta-b", "c"), ("kartta-b", "d"), ("kartta-mcp", "d")])
        self.assertEqual(out, [
            'a indexed: <index status="ready"/>',
            'b indexed: <index status="ready"/>',
            'pass 1 call 1/4: a 10.0 ms, b 20.0 ms {"name": "a", "ms": 10}',
            'pass 1 call 2/4: a 1100.0 ms, b 2200.0 ms {"name": "b", "ms": 1100}',
            'pass 1 call 3/4: a failed 5.0 ms, b failed 10.0 ms {"name": "c", "ms": 5, "fail": true}',
            'pass 1 call 4/4: a 900.0 ms, b 1800.0 ms {"name": "d", "ms": 900}',
            "pass 1 a: calls=4 failed=1 sum_s=2.01 p50=900.0 p90=1100.0 max=1100.0 over_1000ms=1",
            "pass 1 b: calls=4 failed=1 sum_s=4.02 p50=1800.0 p90=2200.0 max=2200.0 over_1000ms=2",
        ])
        lines = err.splitlines()
        self.assertEqual(lines[:2], [f"a server pid {started[0].proc.pid}", f"b server pid {started[1].proc.pid}"])
        self.assertEqual(lines[2:], ["a server stderr:", "counted 7 visits", "b server stderr:", "counted 7 visits"])

    def test_turns_which_server_goes_first_from_pass_to_pass(self):
        code, out, err, _ = self.replay("--other", "kartta-b", "--stride", "3", passes=2)
        self.assertIsNone(code, err)
        self.assertEqual(self.asked, [("kartta-mcp", "a"), ("kartta-b", "a"), ("kartta-b", "d"), ("kartta-mcp", "d"),
                                      ("kartta-b", "a"), ("kartta-mcp", "a"), ("kartta-mcp", "d"), ("kartta-b", "d")])

    def test_stops_before_the_first_call_when_the_second_index_fails(self):
        code, out, err, started = self.replay("--other", "kartta-bad")
        self.assertEqual(code, 'harness parity replay: the b index failed: <index status="failed"/>')
        self.assertEqual(self.asked, [])
        self.assertEqual(len(started), 2)
        self.assertEqual(err.splitlines()[-4:], ["a server stderr:", "counted 7 visits", "b server stderr:",
                                                 "counted 7 visits"])

    def test_starts_no_server_for_an_answers_file_without_the_tool(self):
        code = replay.main(["kartta-mcp", str(self.root), str(self.answers), "find_symbols", "1", "1"])
        self.assertEqual(code, f"harness parity replay: {self.answers} holds no find_symbols call")


if __name__ == "__main__":
    unittest.main(argv=[sys.argv[0], "-v"])
