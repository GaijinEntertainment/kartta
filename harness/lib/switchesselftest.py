#!/usr/bin/env python3
"""usage: harness time switches-selftest

Checks what `time switches` runs and prints over a stand-in run: the environment each side runs with, the order of the
sides in each round, the instructions each switch turns off and the switches it refuses. The runs and the build are
stand-ins, so it needs no uptime, no cargo and no configuration.
"""
import contextlib
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import measure  # noqa: E402
import switches  # noqa: E402
import timeab  # noqa: E402

# Instructions retired per run by the switches a run sets; a run with none retires 10 G.
SAVES = {"SKIP_A": 4e9, "SKIP_B": 1e9}
# A side's runs, over three rounds, as shares of its figures: neither the first run, the min nor the max is the median.
SPREAD = (1.02, 1.0, 0.99)


class Switches(unittest.TestCase):
    def switches(self, *argv, environ=None, built="built-bin", on_run=lambda: None, gives_instructions=True):
        """`time switches` with `argv` over a stand-in run that calls `on_run` and a stand-in build: each run's bin,
        arguments, switch variables of SAVES and thread cap, the targets it asked to build, its exit code, its lines and
        its stderr."""
        runs, builds, counts = [], [], {}

        def run(binary, args, env):
            on_run()
            switched = {key: env[key] for key in env if key in SAVES}
            key = tuple(sorted(switched))
            scale = SPREAD[counts.get(key, 0) % len(SPREAD)]
            counts[key] = counts.get(key, 0) + 1
            runs.append((binary, args, switched, env.get("RAYON_NUM_THREADS")))
            retired = (10e9 - sum(SAVES.get(name, 0) for name in switched)) * scale
            return {"secs": 1.0, "cpu_secs": 2.0, **({"instructions": retired} if gives_instructions else {}),
                    measure.PEAK: 50.0}

        def build(target, threads):
            builds.append((target, threads))
            return built

        real = timeab.run, timeab.uptime, switches.extract_time_bin, sys.argv, dict(os.environ)
        timeab.run, timeab.uptime, switches.extract_time_bin = run, lambda: "load averages: 0", build
        sys.argv = ["switches.py", *argv]
        os.environ.update(environ or {})
        out, err, code = io.StringIO(), io.StringIO(), None
        try:
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                switches.main()
        except SystemExit as exited:
            code = exited.code
        finally:
            timeab.run, timeab.uptime, switches.extract_time_bin, sys.argv = real[:4]
            os.environ.clear()
            os.environ.update(real[4])
        return runs, builds, code, out.getvalue().splitlines(), err.getvalue()

    def test_each_side_runs_its_own_switch_and_none_inherits_none(self):
        runs, builds, code, out, err = self.switches(
            "abc123", "tree", "a=SKIP_A=1", "both=SKIP_A=1,SKIP_B=0", "--language", "csharp", "--threads", "3",
            environ={"SKIP_B": "1"})
        self.assertIsNone(code, err)
        self.assertEqual(builds, [("abc123", 3)])
        self.assertEqual(runs, [("built-bin", ["tree", "1", "csharp"], {}, "3"),
                                ("built-bin", ["tree", "1", "csharp"], {"SKIP_A": "1"}, "3"),
                                ("built-bin", ["tree", "1", "csharp"], {"SKIP_A": "1", "SKIP_B": "0"}, "3")])
        self.assertIn("none: no switch", out)
        self.assertIn("both: SKIP_A=1,SKIP_B=0", out)

    def test_rounds_rotate_the_sides(self):
        runs, builds, code, out, err = self.switches("abc123", "tree", "a=SKIP_A=1", "b=SKIP_B=1", "--rounds", "3")
        self.assertIsNone(code, err)
        self.assertEqual([line.split(" secs=")[0] for line in out if " secs=" in line],
                         ["none round 1", "a round 1", "b round 1", "a round 2", "b round 2", "none round 2",
                          "b round 3", "none round 3", "a round 3"])
        self.assertEqual([run[1] for run in runs], [["tree", "1"]] * 9)

    def test_last_lines_give_what_each_switch_turns_off(self):
        runs, builds, code, out, err = self.switches("abc123", "tree", "a=SKIP_A=1", "b=SKIP_B=1", "--rounds", "3")
        self.assertEqual(out[-2:], [
            "a turns off 4.000 G instructions of none's 10.000 G (40.00%), none ranging 9.900-10.200 G",
            "b turns off 1.000 G instructions of none's 10.000 G (10.00%), none ranging 9.900-10.200 G",
        ])

    def test_out_keeps_each_sides_switch_and_runs(self):
        with tempfile.TemporaryDirectory(prefix="switches-selftest.") as held:
            out_file = Path(held) / "switches.json"
            kept = []

            def count_kept():
                if out_file.exists():
                    kept.append(sum(len(side["runs"]) for side in json.loads(out_file.read_text())["sides"]))

            runs, builds, code, out, err = self.switches("abc123", "tree", "a=SKIP_A=1", "--rounds", "2", "--out",
                                                         str(out_file), on_run=count_kept)
            record = json.loads(out_file.read_text())
        self.assertIsNone(code, err)
        self.assertEqual(kept, [1, 2, 3])
        self.assertEqual((record["bin"], record["uptime_before"], record["uptime_after"]),
                         ("built-bin", "load averages: 0", "load averages: 0"))
        self.assertEqual([(side["name"], side["switch"], len(side["runs"])) for side in record["sides"]],
                         [("none", {}, 2), ("a", {"SKIP_A": "1"}, 2)])
        self.assertEqual(record["sides"][1]["runs"], [
            {"secs": 1.0, "cpu_secs": 2.0, "instructions": 6e9 * scale, measure.PEAK: 50.0, "round": number,
             "place": place} for scale, number, place in ((SPREAD[0], 1, 2), (SPREAD[1], 2, 1))])
        self.assertIn(f"a round 1 {measure.shown(record['sides'][1]['runs'][0])}", out)

    def test_refuses_a_switch_it_cannot_read(self):
        for arg, says in (("none=SKIP_A=1", "a name other than 'none'"), ("=SKIP_A=1", "a name other than"),
                          ("a=SKIP_A", "<name>=<VAR>=<V>"), ("a=1X=1", "<name>=<VAR>=<V>"),
                          ("a=SKIP_A=1,SKIP_A=2", "each VAR once"), ("a=RAYON_NUM_THREADS=1", "never a switch")):
            with self.subTest(arg=arg):
                runs, builds, code, out, err = self.switches("abc123", "tree", arg)
                self.assertIn(says, code)
                self.assertEqual((runs, builds), ([], []))

    def test_stops_after_one_run_where_the_system_gives_no_instructions(self):
        runs, builds, code, out, err = self.switches("abc123", "tree", "a=SKIP_A=1", gives_instructions=False)
        self.assertEqual(code, "time switches compares the instructions retired, which macOS alone gives")
        self.assertEqual(len(runs), 1)

    def test_refuses_two_switches_of_one_name(self):
        runs, builds, code, out, err = self.switches("abc123", "tree", "a=SKIP_A=1", "a=SKIP_B=1")
        self.assertEqual(code, "each switch needs a name of its own: 'a=SKIP_B=1'")
        self.assertEqual((runs, builds), ([], []))

    def test_builds_the_bin_of_a_revision_through_dump_one(self):
        asked = []

        def run(command, **kwargs):
            asked.append(command[1:])
            return subprocess.CompletedProcess(command, 0, stdout="building\n/cache/abc123/bin/extract-time-1\n")

        real, switches.subprocess.run = switches.subprocess.run, run
        try:
            built = switches.extract_time_bin("abc123", 3)
        finally:
            switches.subprocess.run = real
        self.assertEqual(built, "/cache/abc123/bin/extract-time-1")
        self.assertEqual(asked, [[str(Path(switches.__file__).with_name("dumpcache.py")), "abc123", "--bin",
                                  "extract-time", "--print-bin", "--threads", "3"]])

    def test_takes_an_existing_file_as_the_bin_without_a_build(self):
        with tempfile.TemporaryDirectory(prefix="switches-selftest.") as held:
            path = Path(held) / "extract-time"
            path.touch()
            self.assertEqual(switches.extract_time_bin(str(path), 2), str(path))


if __name__ == "__main__":
    unittest.main(argv=[sys.argv[0], "-v"])
