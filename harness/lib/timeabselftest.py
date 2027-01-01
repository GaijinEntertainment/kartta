#!/usr/bin/env python3
"""usage: harness time selftest

Checks what `time ab` runs and prints over a stand-in run: the order of the sides in each round and the medians of
its last lines. The runs are stand-ins, so it needs no uptime and no configuration. Then, on real processes, that a
program's cost holds its own CPU seconds and peak memory on this system.
"""
import contextlib
import io
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import measure  # noqa: E402
import timeab  # noqa: E402

FIGURES = {
    "p-bin": {"secs": 10.0, "cpu_secs": 20.0, "instructions": 4e9, measure.PEAK: 100.0},
    "q-bin": {"secs": 12.0, "cpu_secs": 21.0, "instructions": 5e9, measure.PEAK: 100.0},
    "r-bin": {"secs": 9.0, "cpu_secs": 15.0, "instructions": 3e9, measure.PEAK: 150.0},
}


# A bin's runs, over three rounds, as shares of its FIGURES: neither the first run, the mean, the min nor the max is the
# median.
SPREAD = (1.5, 1.0, 0.9)


class TimeAb(unittest.TestCase):
    def ab(self, *argv, on_run=lambda: None):
        """`time ab` with `argv` over a stand-in run that calls `on_run` and answers each bin's FIGURES, p-bin's for a
        bin they do not name, times SPREAD's entry for the bin's how-manieth run: the bins it ran in order, its exit
        code, its lines and its stderr."""
        calls = []

        def run(binary, args, env):
            on_run()
            scale = SPREAD[calls.count(binary) % len(SPREAD)]
            calls.append(binary)
            return {field: value * scale for field, value in FIGURES.get(binary, FIGURES["p-bin"]).items()}

        real = timeab.run, timeab.uptime, sys.argv
        timeab.run, timeab.uptime, sys.argv = run, lambda: "load averages: 0", ["timeab.py", *argv]
        out, err, code = io.StringIO(), io.StringIO(), None
        try:
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                timeab.main()
        except SystemExit as exited:
            code = exited.code
        finally:
            timeab.run, timeab.uptime, sys.argv = real
        return calls, code, out.getvalue().splitlines(), err.getvalue()

    def test_two_sides_alternate_which_goes_first(self):
        calls, code, out, err = self.ab("4", "p-bin", "q-bin", "--", "tree")
        self.assertIsNone(code, err)
        self.assertEqual(calls, ["p-bin", "q-bin", "q-bin", "p-bin", "p-bin", "q-bin", "q-bin", "p-bin"])

    def test_three_sides_rotate_so_each_takes_each_place(self):
        calls, code, out, err = self.ab("3", "p-bin", "q-bin", "r-bin", "--", "tree")
        self.assertIsNone(code, err)
        self.assertEqual(calls, ["p-bin", "q-bin", "r-bin", "q-bin", "r-bin", "p-bin", "r-bin", "p-bin", "q-bin"])
        self.assertEqual([line.split(" secs=")[0] for line in out if " secs=" in line],
                         ["a round 1", "b round 1", "c round 1", "b round 2", "c round 2", "a round 2",
                          "c round 3", "a round 3", "b round 3"])

    def test_last_lines_give_each_sides_median_and_its_change_against_the_first(self):
        calls, code, out, err = self.ab("3", "p-bin", "q-bin", "r-bin", "--", "tree")
        self.assertEqual(out[-4:], [
            f"b,c vs a median {'secs':15} a {10:14.2f}  b {12:14.2f}  {20:+6.2f}%  c {9:14.2f}  {-10:+6.2f}%",
            f"b,c vs a median {'cpu_secs':15} a {20:14.2f}  b {21:14.2f}  {5:+6.2f}%  c {15:14.2f}  {-25:+6.2f}%",
            f"b,c vs a median {'instructions':15} a {4e9:14.2f}  b {5e9:14.2f}  {25:+6.2f}%"
            f"  c {3e9:14.2f}  {-25:+6.2f}%",
            f"b,c vs a median {measure.PEAK:15} a {100:14.2f}  b {100:14.2f}  {0:+6.2f}%  c {150:14.2f}  {50:+6.2f}%",
        ])

    def test_two_sides_keep_one_change_per_line(self):
        calls, code, out, err = self.ab("3", "p-bin", "q-bin", "--", "tree")
        self.assertEqual(out[-4], f"b vs a median {'secs':15} a {10:14.2f}  b {12:14.2f}  {20:+6.2f}%")

    def test_names_each_side_by_the_text_before_its_equals_sign(self):
        calls, code, out, err = self.ab("3", "base=p-bin", "tip=q-bin", "--", "tree")
        self.assertIsNone(code, err)
        self.assertEqual(calls, ["p-bin", "q-bin", "q-bin", "p-bin", "p-bin", "q-bin"])
        self.assertEqual([line.split(" secs=")[0] for line in out if " secs=" in line],
                         ["base round 1", "tip round 1", "tip round 2", "base round 2", "base round 3", "tip round 3"])
        self.assertIn("base: p-bin", out)
        self.assertEqual(out[-4], f"tip vs base median {'secs':15} base {10:14.2f}  tip {12:14.2f}  {20:+6.2f}%")

    def test_reads_an_existing_file_as_a_bin_whatever_it_holds(self):
        with tempfile.TemporaryDirectory(prefix="timeab-selftest.") as held:
            path = Path(held) / "x=y"
            path.touch()
            calls, code, out, err = self.ab("1", str(path), "q-bin", "--", "tree")
        self.assertIsNone(code, err)
        self.assertEqual(calls, [str(path), "q-bin"])
        self.assertIn(f"a: {path}", out)

    def test_refuses_two_sides_of_one_name(self):
        calls, code, out, err = self.ab("1", "b=p-bin", "q-bin", "--", "tree")
        self.assertEqual(code, "each side needs a name of its own: 'q-bin'")
        self.assertEqual(calls, [])

    def test_refuses_an_empty_name(self):
        calls, code, out, err = self.ab("1", "=p-bin", "q-bin", "--", "tree")
        self.assertEqual(code, "each side needs a name of its own: '=p-bin'")
        self.assertEqual(calls, [])

    def test_out_keeps_each_run_as_it_ends(self):
        with tempfile.TemporaryDirectory(prefix="timeab-selftest.") as held:
            out_file = Path(held) / "ab.json"
            kept = []

            def count_kept():
                if out_file.exists():
                    kept.append(sum(len(side["runs"]) for side in json.loads(out_file.read_text())["sides"]))

            calls, code, out, err = self.ab("2", "base=p-bin", "q-bin", "--env", "K=V", "--out", str(out_file), "--",
                                            "tree", "rust", on_run=count_kept)
            record = json.loads(out_file.read_text())
        self.assertIsNone(code, err)
        self.assertEqual(kept, [1, 2, 3])
        self.assertEqual({key: record[key]
                          for key in ("args", "env", "before", "rounds", "uptime_before", "uptime_after")},
                         {"args": ["tree", "rust"], "env": ["K=V"], "before": None, "rounds": 2,
                          "uptime_before": "load averages: 0", "uptime_after": "load averages: 0"})
        self.assertEqual([(side["name"], side["bin"]) for side in record["sides"]], [("base", "p-bin"), ("b", "q-bin")])
        runs = {bin_: [{field: value * scale for field, value in FIGURES[bin_].items()} for scale in SPREAD[:2]]
                for bin_ in ("p-bin", "q-bin")}
        self.assertEqual(record["sides"][0]["runs"], [dict(runs["p-bin"][0], round=1, place=1),
                                                      dict(runs["p-bin"][1], round=2, place=2)])
        self.assertEqual(record["sides"][1]["runs"], [dict(runs["q-bin"][0], round=1, place=2),
                                                      dict(runs["q-bin"][1], round=2, place=1)])

    def test_out_makes_its_missing_directory(self):
        with tempfile.TemporaryDirectory(prefix="timeab-selftest.") as held:
            out_file = Path(held) / "no" / "such" / "ab.json"
            made = []
            calls, code, out, err = self.ab("1", "p-bin", "q-bin", "--out", str(out_file), "--", "tree",
                                            on_run=lambda: made.append(out_file.parent.is_dir()))
            record = json.loads(out_file.read_text())
        self.assertIsNone(code, err)
        self.assertEqual(made, [True, True])
        self.assertEqual([len(side["runs"]) for side in record["sides"]], [1, 1])

    def test_before_runs_ahead_of_each_run_with_the_sides_name(self):
        with tempfile.TemporaryDirectory(prefix="timeab-selftest.") as held:
            log = Path(held) / "before.log"
            seen = []
            before, out_file = f'echo "$TIMEAB_SIDE $K" >> "{log}"', Path(held) / "ab.json"
            calls, code, out, err = self.ab(
                "2", "base=p-bin", "tip=q-bin", "--env", "K=V", "--before", before, "--out", str(out_file), "--",
                "tree", on_run=lambda: seen.append(log.read_text().splitlines()))
            kept = json.loads(out_file.read_text())["before"]
        self.assertIsNone(code, err)
        self.assertEqual(kept, before)
        self.assertEqual(calls, ["p-bin", "q-bin", "q-bin", "p-bin"])
        self.assertEqual(seen[-1], ["base V", "tip V", "tip V", "base V"])
        self.assertEqual([lines[-1].split()[0] for lines in seen], ["base", "tip", "tip", "base"])
        self.assertEqual([len(lines) for lines in seen], [1, 2, 3, 4])

    def test_a_failing_before_stops_ahead_of_the_run(self):
        calls, code, out, err = self.ab("2", "p-bin", "q-bin", "--before", "echo gone; exit 3", "--", "tree")
        self.assertEqual(code, "--before exited 3 before a round 1:\ngone\n")
        self.assertEqual(calls, [])

    def test_refuses_a_single_bin(self):
        calls, code, out, err = self.ab("2", "p-bin", "--", "tree")
        self.assertEqual(code, 2)
        self.assertIn("give 2 to 26 bins, not 1", err)
        self.assertEqual(calls, [])


class Measure(unittest.TestCase):
    """Programs that hold 64 MB and free it again, so their peak is not what they hold at the end."""
    HOLDS = "import os, sys, time\nheld = b'x' * 64_000_000\ndel held\n"

    def test_a_run_gives_its_output_and_what_it_cost(self):
        code, out, err, cost = measure.run([sys.executable, "-I", "-c", self.HOLDS + "print('out')\n"
                                            "sys.stderr.buffer.write(b'err\\xff')\n"
                                            "while time.process_time() < 0.5: pass\ntime.sleep(1)\nsys.exit(3)"])
        self.assertEqual((code, out, err), (3, "out\n", "err\ufffd"))
        self.assertEqual(list(cost), ["secs", "cpu_secs", *(["instructions"] if sys.platform == "darwin" else []),
                                      measure.PEAK])
        self.assertGreaterEqual(cost["cpu_secs"], 0.5)
        self.assertLess(cost["cpu_secs"], cost["secs"] - 0.5)
        self.assertGreater(cost[measure.PEAK], 64)
        self.assertLess(cost[measure.PEAK], 150)

    def test_a_live_program_gives_its_own_process_id_and_resident_set(self):
        with measure.Measured([sys.executable, "-I", "-c", self.HOLDS + "print(os.getpid(), flush=True)\n"
                               "sys.stdin.readline()"], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as process:
            self.assertEqual(process.program_pid(), int(process.stdout.readline()))
            held = process.rss_mb()
        self.assertGreater(held, 1)
        self.assertLessEqual(held, process.maxrss_mb())
        self.assertGreater(process.maxrss_mb(), 64)

    def test_a_line_leaves_out_the_instructions_a_system_does_not_give(self):
        cost = {"secs": 1.5, "cpu_secs": 2.25, measure.PEAK: 48.4}
        peak = measure.PEAK.removesuffix("_mb")
        self.assertEqual(measure.shown(cost), f"secs=1.50 cpu_secs=2.25 {peak}=48MB")
        self.assertEqual(measure.shown({**cost, "instructions": 15.9e9}),
                         f"secs=1.50 cpu_secs=2.25 instructions=15.900G {peak}=48MB")


if __name__ == "__main__":
    unittest.main(argv=[sys.argv[0], "-v"])
