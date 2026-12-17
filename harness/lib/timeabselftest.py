#!/usr/bin/env python3
"""usage: harness time selftest

Checks what `time ab` runs and prints over a stand-in run: the order of the sides in each round and the medians of
its last lines. The runs are stand-ins, so it needs no /usr/bin/time, no uptime and no configuration.
"""
import contextlib
import io
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import timeab  # noqa: E402

FIGURES = {
    "p-bin": {"secs": 10.0, "instructions": 4e9, "footprint_mb": 100.0},
    "q-bin": {"secs": 12.0, "instructions": 5e9, "footprint_mb": 100.0},
    "r-bin": {"secs": 9.0, "instructions": 3e9, "footprint_mb": 150.0},
}


# A bin's runs, over three rounds, as shares of its FIGURES: neither the first run, the mean, the min nor the max is the
# median.
SPREAD = (1.5, 1.0, 0.9)


class TimeAb(unittest.TestCase):
    def ab(self, *argv):
        """`time ab` with `argv` over a stand-in run that answers each bin's FIGURES times SPREAD's entry for the bin's
        how-manieth run: the bins it ran in order, its exit code, its lines and its stderr."""
        calls = []

        def run(binary, args, env):
            scale = SPREAD[calls.count(binary) % len(SPREAD)]
            calls.append(binary)
            return {field: value * scale for field, value in FIGURES[binary].items()}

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
        self.assertEqual(out[-3:], [
            f"b,c vs a median {'secs':13} a {10:14.2f}  b {12:14.2f}  {20:+6.2f}%  c {9:14.2f}  {-10:+6.2f}%",
            f"b,c vs a median {'instructions':13} a {4e9:14.2f}  b {5e9:14.2f}  {25:+6.2f}%"
            f"  c {3e9:14.2f}  {-25:+6.2f}%",
            f"b,c vs a median {'footprint_mb':13} a {100:14.2f}  b {100:14.2f}  {0:+6.2f}%  c {150:14.2f}  {50:+6.2f}%",
        ])

    def test_two_sides_keep_one_change_per_line(self):
        calls, code, out, err = self.ab("3", "p-bin", "q-bin", "--", "tree")
        self.assertEqual(out[-3], f"b vs a median {'secs':13} a {10:14.2f}  b {12:14.2f}  {20:+6.2f}%")

    def test_refuses_a_single_bin(self):
        calls, code, out, err = self.ab("2", "p-bin", "--", "tree")
        self.assertEqual(code, 2)
        self.assertIn("give 2 to 26 bins, not 1", err)
        self.assertEqual(calls, [])


if __name__ == "__main__":
    unittest.main(argv=[sys.argv[0], "-v"])
