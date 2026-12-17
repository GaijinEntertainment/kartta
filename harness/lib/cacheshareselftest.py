#!/usr/bin/env python3
"""usage: harness time cacheshare-selftest

Checks what `time cacheshare` starts and prints over stand-in processes: the build each process gets, the roots taken
in turn, the cache directory's packs and bytes before and after the batch, the counts added up over the processes, and
a process that fails. The processes are stand-ins, so it needs no /usr/bin/time, no wirecall and no configuration.
"""
import contextlib
import io
import json
import sys
import tempfile
import threading
import types
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import cacheshare  # noqa: E402

TIME = ("        1.50 real         1.20 user         0.10 sys\n"
        "  15900000000  instructions retired\n"
        "     48000000  peak memory footprint\n")


class CacheShare(unittest.TestCase):
    def batch(self, *argv, answer=None, barrier=None, clock=None):
        """`time cacheshare` with `argv` over stand-in processes, each publishing one pack named after its root into
        the build's cache directory, waiting at `barrier` when one is given, and answering `answer(root)` (default a
        hit per process), with `clock`'s readings in turn as the monotonic clock when one is given: the commands it
        started, its exit code and its lines."""
        commands, lock = [], threading.Lock()
        readings = iter(clock or ())

        def monotonic():
            with lock:
                return next(readings)

        def launch(command):
            root, build = command[3], json.loads(command[4])
            with lock:
                commands.append(command)
            if barrier:
                barrier.wait()
            (Path(build["content_cache"]) / f"{Path(root).name}.pack").write_bytes(b"p" * 10)
            if answer:
                return answer(root)
            return 0, json.dumps({"ok": {"entries": 5, "content_cache": {"hits": 1, "misses": 2}}}) + "\n", TIME

        real, real_uptime, real_time, real_argv = cacheshare.launch, cacheshare.uptime, cacheshare.time, sys.argv
        cacheshare.launch, cacheshare.uptime, sys.argv = launch, lambda: "load averages: 0", ["cacheshare.py", *argv]
        if clock:
            cacheshare.time = types.SimpleNamespace(monotonic=monotonic)
        out, code = io.StringIO(), None
        try:
            with contextlib.redirect_stdout(out):
                cacheshare.main()
        except SystemExit as exited:
            code = exited.code
        finally:
            cacheshare.launch, cacheshare.uptime, cacheshare.time, sys.argv = real, real_uptime, real_time, real_argv
        return sorted(commands, key=lambda command: command[3]), code, out.getvalue().splitlines()

    def test_each_process_builds_its_root_into_the_cache_and_asks_stats(self):
        with tempfile.TemporaryDirectory(prefix="cacheshare-selftest.") as held:
            cache = Path(held) / "cache"
            commands, code, out = self.batch("wirecall", str(cache), str(Path(held) / "a"), str(Path(held) / "b"),
                                             "--processes", "3", "--build", '{"threads": 4, "languages": ["rust"]}')
        self.assertIsNone(code)
        self.assertEqual([(line.split()[1], Path(line.split()[2].removeprefix("root=")).name)
                          for line in out if line.startswith("process ")], [("1", "a"), ("2", "b"), ("3", "a")])
        self.assertEqual([Path(command[3]).name for command in commands], ["a", "a", "b"])
        for command in commands:
            self.assertEqual(command[:3] + command[5:], ["/usr/bin/time", "-l", "wirecall", "stats", "{}"])
            self.assertEqual(json.loads(command[4]),
                             {"threads": 4, "languages": ["rust"], "content_cache": str(cache.resolve())})

    def test_threads_default_unless_the_build_names_them(self):
        threads = []
        for argv in ([], ["--threads", "3"], ["--threads", "3", "--build", '{"threads": 5}']):
            with tempfile.TemporaryDirectory(prefix="cacheshare-selftest.") as held:
                commands, code, out = self.batch("wirecall", str(Path(held) / "cache"), str(Path(held) / "a"), *argv)
            threads.append(json.loads(commands[0][4])["threads"])
        self.assertEqual(threads, [2, 3, 5])

    def test_the_cache_directory_given_wins_over_one_in_the_build(self):
        with tempfile.TemporaryDirectory(prefix="cacheshare-selftest.") as held:
            cache = Path(held) / "cache"
            commands, code, out = self.batch("wirecall", str(cache), str(Path(held) / "a"),
                                             "--build", json.dumps({"content_cache": str(Path(held) / "other")}))
        self.assertIsNone(code)
        self.assertEqual(json.loads(commands[0][4])["content_cache"], str(cache.resolve()))

    def test_starts_the_processes_together(self):
        with tempfile.TemporaryDirectory(prefix="cacheshare-selftest.") as held:
            commands, code, out = self.batch("wirecall", str(Path(held) / "cache"), str(Path(held) / "a"),
                                             str(Path(held) / "b"), barrier=threading.Barrier(2, timeout=10))
        self.assertIsNone(code)
        self.assertEqual(len(commands), 2)

    def test_merger_leaves_the_merge_to_one_process(self):
        for build in ("{}", '{"content_cache_skip_merge": true}'):
            with self.subTest(build=build), tempfile.TemporaryDirectory(prefix="cacheshare-selftest.") as held:
                roots = [str(Path(held) / name) for name in ("a", "b", "c")]
                commands, code, out = self.batch("wirecall", str(Path(held) / "cache"), *roots, "--merger", "2",
                                                 "--build", build)
                self.assertIsNone(code)
                self.assertEqual([(Path(command[3]).name, json.loads(command[4]).get("content_cache_skip_merge"))
                                  for command in commands], [("a", True), ("b", False), ("c", True)])
        with tempfile.TemporaryDirectory(prefix="cacheshare-selftest.") as held:
            commands, code, out = self.batch("wirecall", str(Path(held) / "cache"), str(Path(held) / "a"))
        self.assertNotIn("content_cache_skip_merge", json.loads(commands[0][4]))

    def test_refuses_no_process_and_a_merger_outside_the_batch(self):
        for argv, says in ((["--processes", "0"], "--processes takes 1 or more"),
                           (["--merger", "3"], "--merger takes a process number from 1 to 2")):
            with self.subTest(argv=argv), tempfile.TemporaryDirectory(prefix="cacheshare-selftest.") as held:
                with contextlib.redirect_stderr(io.StringIO()) as err:
                    commands, code, out = self.batch("wirecall", str(Path(held) / "cache"), str(Path(held) / "a"),
                                                     str(Path(held) / "b"), *argv)
                self.assertEqual((code, commands), (2, []))
                self.assertIn(says, err.getvalue())

    def test_prints_the_cache_before_and_after_and_the_counts_added_up(self):
        with tempfile.TemporaryDirectory(prefix="cacheshare-selftest.") as held:
            cache = Path(held) / "cache"
            cache.mkdir()
            (cache / "old.pack").write_bytes(b"o" * 7)
            (cache / ".tmp-1-2-3").write_bytes(b"t" * 3)
            (cache / "nested").mkdir()
            (cache / "nested" / "unopened.pack").write_bytes(b"n" * 5)
            commands, code, out = self.batch("wirecall", str(cache), str(Path(held) / "a"), str(Path(held) / "b"),
                                             clock=(10.0, 11.0, 12.0, 13.5))
        self.assertIsNone(code)
        self.assertEqual(out[:2], ["uptime before: load averages: 0",
                                   "cache before: 1 packs, 7 bytes; 3 files, 15 bytes"])
        for line, number in ((out[2], 1), (out[4], 2)):
            self.assertTrue(line.startswith(f"process {number} root="), line)
            self.assertTrue(line.endswith(" entries=5 secs=1.50 instructions=15.900G footprint=48MB exit=0"), line)
        self.assertEqual([out[3], out[5]], ["  content_cache hits=1 misses=2"] * 2)
        self.assertEqual(out[6:], ["batch: 2 processes at once, 3.50 s wall",
                                   "uptime after: load averages: 0",
                                   "cache after: 3 packs, 27 bytes; 5 files, 35 bytes",
                                   "content_cache total over 2 of 2 processes hits=2 misses=4"])

    def test_a_failed_process_prints_its_output_and_fails_the_batch(self):
        def answer(root):
            stats = json.dumps({"ok": {"content_cache": {"hits": 1}}}) + "\n"
            if Path(root).name == "b":
                return 101, stats, "panicked at build\n" + TIME
            return 0, stats, TIME

        with tempfile.TemporaryDirectory(prefix="cacheshare-selftest.") as held:
            commands, code, out = self.batch("wirecall", str(Path(held) / "cache"), str(Path(held) / "a"),
                                             str(Path(held) / "b"), answer=answer)
        self.assertEqual(code, "1 of 2 processes failed")
        self.assertIn("  FAILED: exit 101; its output ends:", out)
        self.assertIn("panicked at build", out)
        self.assertEqual(out[-1], "content_cache total over 1 of 2 processes hits=1")

    def test_an_answer_without_content_cache_fails_the_batch(self):
        with tempfile.TemporaryDirectory(prefix="cacheshare-selftest.") as held:
            commands, code, out = self.batch("wirecall", str(Path(held) / "cache"), str(Path(held) / "a"),
                                             answer=lambda root: (0, '{"err": "no cache"}\n', TIME))
        self.assertEqual(code, "1 of 1 processes failed")
        self.assertIn("  FAILED: no content_cache in its stats answer; its output ends:", out)


if __name__ == "__main__":
    unittest.main(argv=[sys.argv[0], "-v"])
