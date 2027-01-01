#!/usr/bin/env python3
"""usage: harness dump selftest

Checks which families `dump families` reads as `SAME by source` over a throwaway workspace under a temporary directory:
commits and an edited checkout of crates that depend on one another as the shipped language crates can. Checks that it
refuses one state on both sides, stops a dump past its --timeout with the bin it runs, dumps and names each bin it is
given, with the tree and the bins on its last line, names what --plan would dump and dumps none, and names the commits
of main between the bases of the sides. Checks which commits of a range `dump bisect` dumps and names over the same
workspace, with a stand-in for the dump, and that it refuses a range whose start is no first-parent ancestor of its end.
Checks which
keys `dump prune` removes from a throwaway cache of a throwaway repository, run through the router. Checks what
`dump one` gives its bin and what it refuses, and what `dump many` prints and skips, run through the router with a
stand-in cargo whose bins write their arguments. It builds no real bin, and reads neither the machine's configuration
nor its trees.
"""
import contextlib
import json
import os
import time
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
from agentevalselftest import install  # noqa: E402 -- a sibling module
from system import locked  # noqa: E402 -- a sibling module

MANIFESTS = {
    "Cargo.toml": '[workspace]\nmembers = ["crates/*"]\n\n[workspace.dependencies]\n'
                  'kartta-lang-cpp = { version = "0.1.0", path = "crates/kartta-lang-cpp" }\n',
    "crates/kartta-lang-cpp/Cargo.toml": "",
    "crates/kartta-lang-dshl/Cargo.toml": "[dependencies]\nkartta-lang-cpp.workspace = true\n",
    "crates/kartta-lang-go/Cargo.toml": '[dev-dependencies]\nkartta-lang-cpp = { path = "../kartta-lang-cpp" }\n',
    "crates/kartta-lang-python/Cargo.toml": "[target.'cfg(unix)'.build-dependencies]\n"
                                            'kartta-lang-go = { path = "../kartta-lang-go" }\n',
    "crates/kartta-graph/Cargo.toml": "",
    "crates/kartta-mcp/Cargo.toml": "",
}


class SameBySource(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        held = tempfile.TemporaryDirectory(prefix="families-selftest.")
        cls.addClassCleanup(held.cleanup)
        cls.root = Path(held.name)
        cls.repo = cls.root / "kartta"
        for rel, text in MANIFESTS.items():
            crate = Path(rel).parent.name
            cls.write(rel, f'[package]\nname = "{crate}"\nversion = "0.1.0"\n\n{text}' if crate else text)
            if crate:
                cls.write(f"{Path(rel).parent}/src/lib.rs", "pub fn open() {}\n")
        cls.git("init", "-q", "-b", "main")
        cls.base = cls.commit("the workspace")
        (cls.root / "config.toml").write_text(
            f"[kartta]\ncheckout = {json.dumps(cls.repo.as_posix())}\n"
            f"[paths]\ncache = {json.dumps((cls.root / 'cache').as_posix())}\n")
        os.environ["HARNESS_CONFIG"] = str(cls.root / "config.toml")
        os.environ.setdefault("HARNESS", "harness")
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        import families
        cls.families = families

    @classmethod
    def git(cls, *args):
        return subprocess.run(["git", "-C", str(cls.repo), "-c", "user.name=selftest", "-c", "user.email=selftest@x",
                               *args], check=True, capture_output=True, text=True).stdout.strip()

    @classmethod
    def write(cls, rel, text):
        path = cls.repo / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    @classmethod
    def commit(cls, message):
        cls.git("add", "-A")
        cls.git("commit", "-q", "--allow-empty", "-m", message)
        return cls.git("rev-parse", "HEAD")

    def setUp(self):
        self.git("checkout", "-q", "--detach", self.base)
        self.git("reset", "-q", "--hard")

    def change(self, *rels):
        for rel in rels:
            self.write(rel, (self.repo / rel).read_text() + "// changed\n")
        return self.commit("a change")

    def dumped(self, rev_a, rev_b):
        differing, unchanged = self.families.unchanged_by_source(rev_a, rev_b)
        return differing, set(self.families.FAMILIES) - unchanged

    def test_a_crate_another_family_builds_from_dumps_both(self):
        head = self.change("crates/kartta-lang-cpp/src/lib.rs")
        self.assertEqual(self.dumped(self.base, head), ({"kartta-lang-cpp"}, {"cpp", "dshl"}))

    def test_a_family_crate_dumps_no_family_it_builds_from(self):
        head = self.change("crates/kartta-lang-dshl/src/lib.rs")
        self.assertEqual(self.dumped(self.base, head), ({"kartta-lang-dshl"}, {"dshl"}))

    def test_a_target_build_dependency_reached_by_relative_path_counts(self):
        head = self.change("crates/kartta-lang-go/src/lib.rs")
        self.assertEqual(self.dumped(self.base, head), ({"kartta-lang-go"}, {"go", "python"}))

    def test_a_dev_dependency_builds_no_source_the_dump_runs(self):
        head = self.change("crates/kartta-lang-cpp/src/lib.rs")
        self.assertNotIn("go", self.dumped(self.base, head)[1])

    def test_a_dependency_one_side_adds_reads_the_same_in_either_order(self):
        self.write("crates/kartta-lang-go/Cargo.toml",
                   (self.repo / "crates/kartta-lang-go/Cargo.toml").read_text()
                   + "\n[dependencies]\nkartta-lang-cpp.workspace = true\n")
        head = self.change("crates/kartta-lang-cpp/src/lib.rs")
        expected = {"kartta-lang-cpp", "kartta-lang-go"}, {"cpp", "dshl", "go", "python"}
        self.assertEqual(self.dumped(self.base, head), expected)
        self.assertEqual(self.dumped(head, self.base), expected)

    def test_a_checkout_reads_its_uncommitted_manifests(self):
        self.write("crates/kartta-lang-go/Cargo.toml",
                   (self.repo / "crates/kartta-lang-go/Cargo.toml").read_text()
                   + "\n[dependencies]\nkartta-lang-cpp.workspace = true\n")
        self.write("crates/kartta-lang-cpp/src/lib.rs", "pub fn changed() {}\n")
        self.assertEqual(self.dumped(self.base, str(self.repo)),
                         ({"kartta-lang-cpp", "kartta-lang-go"}, {"cpp", "dshl", "go", "python"}))

    def test_a_shared_crate_dumps_every_family(self):
        head = self.change("crates/kartta-graph/src/lib.rs")
        self.assertEqual(self.dumped(self.base, head), ({"kartta-graph"}, set(self.families.FAMILIES)))

    def test_the_module_the_family_bins_share_keys_their_dumps_and_no_measuring_bin(self):
        import dumpcache
        before = {name: dumpcache.source_digest(name) for name in ("edges", "extract")}
        with mock.patch.object(dumpcache, "SHARED", dumpcache.SOURCES["merge"]):
            self.assertNotEqual(dumpcache.source_digest("edges"), before["edges"])
            self.assertEqual(dumpcache.source_digest("extract"), before["extract"])

    def test_bisect_dumps_only_commits_that_change_the_family_s_sources_and_names_the_one_that_moved_it(self):
        import familybisect
        commits = [self.change(rel) for rel in ("crates/kartta-lang-cpp/src/lib.rs", "crates/kartta-mcp/src/lib.rs",
                                                "crates/kartta-lang-cpp/src/lib.rs", "crates/kartta-lang-go/src/lib.rs",
                                                "crates/kartta-lang-cpp/src/lib.rs")]
        picked = [commits[0], commits[2], commits[4]]
        self.assertEqual(familybisect.candidates(self.base, commits[-1], "cpp"), (commits, picked))
        order = {self.base: -1, **{commit: index for index, commit in enumerate(commits)}}
        for moved, before in ((0, self.base), (2, commits[0]), (4, commits[2])):
            asked = []

            def rows_of(rev, moved=moved):
                asked.append(rev)
                return ["moved"] if order[rev] >= moved else ["base"]

            self.assertEqual(familybisect.bisect(self.base, picked, rows_of), (before, commits[moved]))
            self.assertLessEqual(set(asked), {self.base, *picked})
            self.assertLessEqual(len(asked), 3)

    def test_bisect_refuses_a_range_whose_start_is_no_first_parent_ancestor_of_its_end(self):
        import familybisect
        side = self.change("crates/kartta-lang-cpp/src/lib.rs")
        self.git("checkout", "-q", "--detach", self.base)
        main = self.change("crates/kartta-lang-go/src/lib.rs")
        self.git("merge", "-q", "--no-ff", "-m", "the side", side)
        merged = self.git("rev-parse", "HEAD")
        self.assertIsNone(familybisect.candidates(side, merged, "cpp"))
        self.assertIsNone(familybisect.candidates(main, self.base, "cpp"))
        self.assertEqual(familybisect.candidates(main, merged, "cpp"), ([merged], [merged]))
        self.git("checkout", "-q", "--orphan", "unrelated")
        self.assertIsNone(familybisect.candidates(main, self.change("crates/kartta-lang-cpp/src/lib.rs"), "cpp"))

    def test_bisect_dumps_resolved_commits_and_names_the_one_that_moved_the_family_through_its_command(self):
        commits = [self.change(rel) for rel in ("crates/kartta-lang-cpp/src/lib.rs", "crates/kartta-mcp/src/lib.rs",
                                                "crates/kartta-lang-cpp/src/lib.rs", "crates/kartta-lang-go/src/lib.rs",
                                                "crates/kartta-lang-cpp/src/lib.rs")]
        self.git("branch", "-f", "bisect-end", commits[-1])
        dumps = self.root / "bisect-dumps"
        dumps.mkdir(exist_ok=True)
        for index, rev in enumerate([self.base, *commits], -1):
            (dumps / f"{rev}.tsv").write_text("moved\n" if index >= 2 else "base\n")
            (dumps / f"{rev}.tsv.tree").write_text("HEAD tree\n")
        stand_in = self.root / "bisect-harness"
        stand_in.write_text(STAND_IN_HARNESS)
        calls = self.root / "bisect-calls"
        env = dict(os.environ, HARNESS=str(stand_in), STAND_IN_DUMPS=str(dumps), STAND_IN_CALLS=str(calls))

        def bisect_to(end, **extra):
            calls.unlink(missing_ok=True)
            done = subprocess.run([sys.executable, str(Path(__file__).resolve().parent / "familybisect.py"), self.base,
                                   end, str(self.repo), "cpp", "--bin", "sites"], capture_output=True, text=True,
                                  env=dict(env, **extra))
            asked = calls.read_text().splitlines() if calls.exists() else []
            for line in asked:
                self.assertIn(f"--bin sites --language {','.join(self.families.FAMILIES['cpp'])} ", line)
            return done, [line.split()[2] for line in asked]

        done, dumped = bisect_to("bisect-end")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn(f"DIFF cpp at {commits[2]} ", done.stdout)
        self.assertIn("1 -> 1 rows, 1 only before, 1 only after", done.stdout)
        self.assertLessEqual(set(dumped), {self.base, commits[0], commits[2], commits[4]})
        done, dumped = bisect_to(commits[1])
        self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
        self.assertIn("SAME cpp", done.stdout)
        self.assertEqual(sorted(dumped), sorted([self.base, commits[1]]))
        done, dumped = bisect_to(self.base)
        self.assertEqual(done.returncode, 2, done.stdout + done.stderr)
        self.assertIn(f"are one commit, {self.base}", done.stderr)
        self.assertEqual(dumped, [])
        done, dumped = bisect_to("bisect-end", STAND_IN_FAIL=commits[4])
        self.assertEqual(done.returncode, 2, done.stdout + done.stderr)
        self.assertIn(f"dump one {commits[4]} --language", done.stderr)
        base_state = dumps / f"{self.base}.tsv.tree"
        done, dumped = bisect_to("bisect-end", STAND_IN_TOUCH=commits[4], STAND_IN_MOVE=str(base_state))
        base_state.write_text("HEAD tree\n")
        self.assertEqual(done.returncode, 2, done.stdout + done.stderr)
        self.assertIn(f"the tree changed between dumps: {self.base} dumped it at HEAD moved", done.stderr)
        self.assertNotIn("DIFF", done.stdout)

    def test_a_frontend_or_a_test_dumps_no_family(self):
        self.write("crates/kartta-lang-cpp/tests/open.rs", "#[test]\nfn open() {}\n")
        head = self.change("crates/kartta-mcp/src/lib.rs")
        self.assertEqual(self.dumped(self.base, head), ({"kartta-mcp"}, set()))


STAND_IN_HARNESS = """import os
import sys

with open(os.environ["STAND_IN_CALLS"], "a") as calls:
    print(*sys.argv[1:], file=calls)
rev = sys.argv[3]
if rev == os.environ.get("STAND_IN_FAIL"):
    sys.exit(1)
if rev == os.environ.get("STAND_IN_TOUCH"):
    with open(os.environ["STAND_IN_MOVE"], "w") as state:
        state.write("HEAD moved\\n")
print(os.path.join(os.environ["STAND_IN_DUMPS"], f"{rev}.tsv"))
"""


class Prune(unittest.TestCase):
    """One `dump prune` over a cache whose keys stand for each reason to keep a key or remove it."""

    @classmethod
    def setUpClass(cls):
        held = tempfile.TemporaryDirectory(prefix="prune-selftest.")
        cls.addClassCleanup(held.cleanup)
        root = Path(held.name)
        cls.repo = root / "kartta"
        cls.repo.mkdir()
        cls.git("init", "-q", "-b", "main")
        root_commit = cls.commit("the root")
        base = cls.commit("the base")
        main_tip = cls.commit("main's tip")
        cls.git("update-ref", "refs/remotes/origin/main", main_tip)
        cls.git("worktree", "add", "-q", "-b", "unit-1", str(root / "unit-1"), base)
        unit = cls.commit("a live unit's commit", cwd=root / "unit-1")
        cls.git("reset", "-q", "--hard", base, cwd=root / "unit-1")
        rebased = cls.commit("the live unit's commit, rebased", cwd=root / "unit-1")
        cls.git("worktree", "add", "-q", "-b", "unit-3", str(root / "unit-3"), root_commit)
        cls.git("branch", "-q", "unit-2", base)
        cls.git("checkout", "-q", "unit-2")
        gone = cls.commit("a landed unit's commit")
        cls.git("checkout", "-q", "main")
        cls.git("branch", "-q", "-D", "unit-2")

        cls.dumps = root / "cache" / "dumps"
        config = root / "config.toml"
        config.write_text(f"[kartta]\ncheckout = {json.dumps(cls.repo.as_posix())}\n"
                          f"[paths]\ncache = {json.dumps((root / 'cache').as_posix())}\n")
        harness = [sys.executable, str(Path(__file__).resolve().parent.parent / "harness")]
        cls.env = dict(os.environ, HARNESS_CONFIG=str(config))
        cls.main_key = subprocess.run([*harness, "dump", "one", main_tip, "--print-key"], check=True,
                                      capture_output=True, text=True, env=cls.env).stdout.strip()
        cls.main_variant = f"{cls.main_key}-0123abcd"
        cls.old = unit[:12]
        asked = {cls.main_key: main_tip, "base": base, "root": root_commit, "unit-0123abcd": rebased,
                 "before-rebase": unit, "gone": gone, cls.main_variant: main_tip}
        for key in (*asked, cls.old, "a" * 12, "b" * 12, "c" * 12, "target"):
            (cls.dumps / key).mkdir(parents=True)
            (cls.dumps / key / "edges.tsv").write_text("x" * 1000)
        for key, commit in asked.items():
            (cls.dumps / key / "commits").write_text(f"{commit}\n")
        (cls.dumps / ("a" * 12) / "pin").write_text("an ADR cites it\n")
        with (cls.dumps / ("b" * 12) / "bin").open("w") as large:
            large.truncate(100_000_000)
        cls.git("worktree", "add", "-q", "--detach", str(cls.dumps / "gone" / "src"), gone)

        cls.prune = [*harness, "dump", "prune"]
        with locked(cls.dumps / f".{'c' * 12}.lock", shared=True):
            cls.pruned = subprocess.run(cls.prune, capture_output=True, text=True, env=cls.env)
        cls.left = {entry.name for entry in cls.dumps.iterdir() if entry.is_dir()}

    @classmethod
    def git(cls, *args, cwd=None):
        command = ["git", "-C", str(cwd or cls.repo), "-c", "user.name=selftest", "-c", "user.email=selftest@x", *args]
        return subprocess.run(command, check=True, capture_output=True, text=True).stdout.strip()

    @classmethod
    def commit(cls, message, cwd=None):
        cls.git("commit", "-q", "--allow-empty", "-m", message, cwd=cwd)
        return cls.git("rev-parse", "HEAD", cwd=cwd)

    def test_it_runs(self):
        self.assertEqual(self.pruned.returncode, 0, self.pruned.stdout + self.pruned.stderr)

    def test_a_key_no_branch_holds_goes_whatever_its_age(self):
        self.assertNotIn("gone", self.left)
        self.assertNotIn("b" * 12, self.left)

    def test_a_key_that_records_no_commit_goes_though_its_name_is_a_live_commit(self):
        self.assertNotIn(self.old, self.left)

    def test_a_checkout_state_on_main_tip_goes(self):
        self.assertNotIn(self.main_variant, self.left)

    def test_a_removed_key_takes_its_worktree_registration(self):
        self.assertNotIn("/gone/src", self.git("worktree", "list", "--porcelain"))

    def test_main_tip_a_live_unit_its_base_its_tip_and_its_commit_before_a_rebase_a_pin_and_a_running_dump_stay(self):
        self.assertEqual(self.left, {self.main_key, "base", "root", "unit-0123abcd", "before-rebase", "a" * 12,
                                     "c" * 12, "target"})
        self.assertNotIn(f"pruned {'c' * 12}", self.pruned.stderr)

    def test_it_reports_the_cache_before_and_after(self):
        self.assertIn("0.1 GB in 11 keys before, 0.0 GB in 7 keys after", self.pruned.stdout)

    def test_it_waits_for_a_build(self):
        with locked(self.dumps / ".build.lock"):
            waiting = subprocess.Popen(self.prune, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=self.env)
            time.sleep(1)
            self.assertIsNone(waiting.poll())
        self.assertEqual(waiting.wait(timeout=60), 0)


STAND_IN = """#!/usr/bin/env python3
import os
import shutil
import sys
import sysconfig
import time
import tomllib
from pathlib import Path

program = Path(sys.argv[0])
role = "cargo" if program.stem == "cargo" else "bin"
if role == "bin":
    Path(os.environ["STAND_IN_CALLS"]).write_text("".join(f"{argument}\\n" for argument in sys.argv[1:]))
elif os.environ.get("STAND_IN_BUILD_FAILS"):
    print("error: a stand-in build failure", file=sys.stderr)
    sys.exit(101)
if os.environ.get("STAND_IN_STALL") == role:
    sys.path.insert(0, os.path.join(os.environ["HARNESS_ROOT"], "lib"))
    from system import locked
    stalled = locked(Path(os.environ["STAND_IN_STALLED"]))
    time.sleep(60)
if role == "cargo":
    tomllib.loads(Path(sys.argv[sys.argv.index("--manifest-path") + 1]).read_text())
    release = Path(os.environ["CARGO_TARGET_DIR"], "release")
    release.mkdir(parents=True, exist_ok=True)
    shutil.copy(program, release / (sys.argv[sys.argv.index("--bin") + 1] + sysconfig.get_config_var("EXE")))
else:
    rows = {"0": "", "self": f"{program}\\tcallee\\n"}
    out = next(argument for argument in sys.argv if argument.endswith(".partial"))
    Path(out).write_text(rows.get(os.environ.get("STAND_IN_ROWS"), "caller\\tcallee\\n"), newline="\\n")
"""


class DumpOne(unittest.TestCase):
    """`dump one` run through the router over a throwaway repository and configuration, with a stand-in cargo whose
    every bin writes its arguments, one per line, to STAND_IN_CALLS, and one row to its output: none under
    STAND_IN_ROWS=0, and its own path as the caller, which differs per key, under STAND_IN_ROWS=self.
    Under STAND_IN_BUILD_FAILS, the stand-in cargo prints an error and exits 101 before it builds any bin.
    Under STAND_IN_STALL=cargo or STAND_IN_STALL=bin, that stand-in holds the lock file STAND_IN_STALLED and sleeps for
    a minute first."""

    @classmethod
    def setUpClass(cls):
        held = tempfile.TemporaryDirectory(prefix="dumpone-selftest.")
        cls.addClassCleanup(held.cleanup)
        cls.root = Path(held.name).resolve()
        repo = cls.repo = cls.root / "kartta"
        repo.mkdir()
        (repo / "Cargo.lock").write_text("")
        git = ["git", "-C", str(repo), "-c", "user.name=selftest", "-c", "user.email=selftest@x"]
        subprocess.run([*git, "init", "-q", "-b", "main"], check=True)
        subprocess.run([*git, "add", "Cargo.lock"], check=True)
        subprocess.run([*git, "commit", "-q", "-m", "the root"], check=True)
        cls.commit = subprocess.run([*git, "rev-parse", "HEAD"], check=True, capture_output=True,
                                    text=True).stdout.strip()
        cls.reworded = subprocess.run([*git, "commit-tree", f"{cls.commit}^{{tree}}", "-m", "the root, reworded"],
                                      check=True, capture_output=True, text=True).stdout.strip()
        (repo / "README.md").write_text("no bin builds from this\n")
        (repo / "Cargo.lock").write_text("# a built source\n")
        for rel in ("README.md", "Cargo.lock"):
            subprocess.run([*git, "add", rel], check=True)
            subprocess.run([*git, "commit", "-q", "-m", f"a change to {rel}"], check=True)
        cls.docs, cls.built = subprocess.run([*git, "rev-parse", "HEAD~1", "HEAD"], check=True, capture_output=True,
                                             text=True).stdout.split()
        cls.named = cls.tree("named")
        stand_ins = cls.root / "bin"
        install(stand_ins, "cargo", STAND_IN)
        config = cls.root / "config.toml"
        config.write_text(f"[kartta]\ncheckout = {json.dumps(repo.as_posix())}\n"
                          f"[paths]\ncache = {json.dumps((cls.root / 'cache').as_posix())}\n"
                          '[[trees]]\nname = "named"\nlanguages = ["rust"]\nprivate = false\n'
                          f"path = {json.dumps(cls.named.as_posix())}\n")
        cls.env = dict(os.environ, HARNESS_CONFIG=str(config), PATH=f"{stand_ins}{os.pathsep}{os.environ['PATH']}")
        cls.harness = [sys.executable, str(Path(__file__).resolve().parent.parent / "harness"), "dump", "one"]
        cls.key = subprocess.run([*cls.harness, cls.commit, "--print-key"], check=True, capture_output=True, text=True,
                                 env=cls.env).stdout.strip()

    @classmethod
    def tree(cls, name):
        path = cls.root / "trees" / name
        path.mkdir(parents=True)
        return path

    def dump(self, tree, *args, rev=None, **env):
        """The finished run, and the arguments its bin was given, None when no bin ran."""
        calls = self.root / f"{self.id()}.calls"
        calls.unlink(missing_ok=True)
        done = subprocess.run([*self.harness, rev or self.commit, str(tree), "--threads", "1", *args],
                              capture_output=True, text=True, cwd=self.root, timeout=60,
                              env=dict(self.env, STAND_IN_CALLS=str(calls), **env))
        return done, calls.read_text().splitlines() if calls.exists() else None

    def test_a_failed_build_ends_in_one_line_naming_the_bin_and_the_key(self):
        tree = self.tree("unbuilt")
        for args in (("--print-bin",), (str(tree),)):
            with self.subTest(args=args):
                done = subprocess.run([*self.harness, self.commit, *args, "--bin", "implementors", "--threads", "1"],
                                      capture_output=True, text=True, cwd=self.root,
                                      env=dict(self.env, STAND_IN_BUILD_FAILS="1"))
                self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
                self.assertEqual(done.stdout, "")
                self.assertNotIn("Traceback", done.stderr)
                lines = done.stderr.splitlines()
                self.assertIn("error: a stand-in build failure", lines)
                self.assertEqual(lines[-1], f"dump one: cargo build of implementors at key {self.key} exited 101; "
                                            "cargo's errors are above")

    def test_a_commit_that_changes_no_built_source_is_served_the_dump_of_its_parent(self):
        tree = self.tree("shared")
        first, called = self.dump(tree)
        self.assertEqual(first.returncode, 0, first.stderr)
        self.assertIsNotNone(called)
        for rev in (self.reworded, self.docs):
            with self.subTest(rev=rev):
                again, called = self.dump(tree, rev=rev)
                self.assertEqual(again.returncode, 0, again.stderr)
                self.assertIsNone(called)
                self.assertEqual(again.stdout.splitlines()[-1], first.stdout.splitlines()[-1])

    def test_same_says_in_one_line_whether_two_revisions_share_every_dump(self):
        dumps = self.root / "cache" / "dumps"
        before = sorted(dumps.rglob("*")) if dumps.exists() else []
        for other, status, start in ((self.reworded, 0, f"SAME key {self.key}: "),
                                     (self.docs, 0, f"SAME key {self.key}: "), (self.built, 1, "NOT SAME: ")):
            with self.subTest(other=other):
                done = subprocess.run([*self.harness, self.commit, "--same", other], capture_output=True, text=True,
                                      cwd=self.root, env=self.env)
                self.assertEqual(done.returncode, status, done.stdout + done.stderr)
                self.assertEqual(len(done.stdout.splitlines()), 1, done.stdout)
                self.assertTrue(done.stdout.startswith(start), done.stdout)
        for other, status, start in ((self.built, 0, "SAME key "), (self.commit, 1, "NOT SAME: ")):
            with self.subTest(checkout=other):
                done = subprocess.run([*self.harness, str(self.repo), "--same", other], capture_output=True, text=True,
                                      cwd=self.root, env=self.env)
                self.assertEqual(done.returncode, status, done.stdout + done.stderr)
                self.assertTrue(done.stdout.startswith(start), done.stdout)
        self.assertEqual(sorted(dumps.rglob("*")) if dumps.exists() else [], before)

    def key_of(self, rev):
        return subprocess.run([*self.harness, rev, "--print-key"], check=True, capture_output=True, text=True,
                              env=self.env).stdout.strip()

    def test_a_key_records_each_commit_it_is_asked_for(self):
        tree = self.tree("recorded")
        for rev in (self.commit, self.reworded, self.commit):
            done, _ = self.dump(tree, rev=rev)
            self.assertEqual(done.returncode, 0, done.stderr)
        asked = (self.root / "cache" / "dumps" / self.key / "commits").read_text().split()
        self.assertEqual(asked.count(self.commit), 1, asked)
        self.assertEqual(asked.count(self.reworded), 1, asked)
        done, _ = self.dump(self.tree("recorded-checkout"), rev=str(self.repo))
        self.assertEqual(done.returncode, 0, done.stderr)
        head = (self.root / "cache" / "dumps" / self.key_of(str(self.repo)) / "commits").read_text().split()
        self.assertEqual(head, [self.built])

    def test_two_runs_that_want_one_dump_wait_for_each_other_and_build_and_dump_once(self):
        tree = self.tree("wanted-twice")
        calls = [self.root / f"wanted-twice.{run}" for run in range(2)]
        with locked(self.root / "cache" / "dumps" / ".build.lock"):
            runs = [subprocess.Popen([*self.harness, self.commit, str(tree), "--bin", "includes"], text=True,
                                     stdout=subprocess.PIPE, stderr=subprocess.PIPE, cwd=self.root,
                                     env=dict(self.env, STAND_IN_CALLS=str(path))) for path in calls]
            time.sleep(2)
            self.assertEqual([run.poll() for run in runs], [None, None])
        (out_a, err_a), (out_b, err_b) = (run.communicate(timeout=60) for run in runs)
        self.assertEqual([run.returncode for run in runs], [0, 0], err_a + err_b)
        self.assertEqual((err_a + err_b).count("built includes at"), 1, err_a + err_b)
        self.assertEqual([path.exists() for path in calls].count(True), 1)
        self.assertEqual(out_a.splitlines()[-1], out_b.splitlines()[-1])

    def test_a_run_dumps_while_another_holds_its_key(self):
        with locked(self.root / "cache" / "dumps" / f".{self.key}.lock", shared=True):
            done, called = self.dump(self.tree("held"))
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIsNotNone(called)

    def test_a_tree_that_changed_since_its_dump_is_dumped_again(self):
        tree = self.tree("changing")
        for definitions in (1, 2):
            (tree / "a.rs").write_text("fn a() {}\n" * definitions)
            done, called = self.dump(tree)
            self.assertEqual(done.returncode, 0, done.stderr)
            self.assertIsNotNone(called)

    def test_a_configured_tree_dumps_by_its_name(self):
        done, called = self.dump("named")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(called[0], str(self.named))

    def test_a_tree_neither_a_directory_nor_configured_is_refused_before_any_build(self):
        done, called = self.dump("nowhere", "--bin", "sites")
        self.assertNotEqual(done.returncode, 0, done.stderr)
        self.assertIn("names no tree `nowhere`: the trees are named", done.stderr)
        self.assertIsNone(called)
        self.assertEqual(list((self.root / "cache" / "dumps" / self.key / "bin").glob("sites-*")), [])

    def test_a_bin_is_given_the_tree_its_output_and_then_its_languages(self):
        tree = self.tree("arguments")
        for name in ("unbound", "defs", "calls"):
            with self.subTest(bin=name):
                done, called = self.dump(tree, "--bin", name, "--language", "rust")
                self.assertEqual(done.returncode, 0, done.stderr)
                self.assertEqual(len(called), 3, called)
                self.assertEqual(called[0], str(tree))
                self.assertTrue(called[1].endswith(".partial"), called)
                self.assertEqual(called[2], "rust")
                dumped = Path(done.stdout.splitlines()[-1])
                self.assertTrue(dumped.is_file() and dumped.suffix == ".tsv", done.stdout)

    def test_the_walks_bin_is_given_its_depth_which_keys_its_dump(self):
        tree = self.tree("walks")
        shallow, called = self.dump(tree, "--bin", "walks", "--language", "rust")
        self.assertEqual(shallow.returncode, 0, shallow.stderr)
        self.assertEqual(called[2:], ["rust", "1"])
        deep, called = self.dump(tree, "--bin", "walks", "--language", "rust", "--depth", "3")
        self.assertEqual(called[2:], ["rust", "3"])
        self.assertNotEqual(deep.stdout.splitlines()[-1], shallow.stdout.splitlines()[-1])
        refused, called = self.dump(tree, "--bin", "walks", "--depth", "0")
        self.assertEqual((refused.returncode, called), (2, None), refused.stderr)

    def test_a_family_s_languages_in_any_order_or_repeated_share_one_dump(self):
        tree = self.tree("spelled")
        first, called = self.dump(tree, "--language", "typescript,tsx")
        self.assertEqual(first.returncode, 0, first.stderr)
        self.assertEqual(called[-1], "tsx,typescript")
        again, called = self.dump(tree, "--language", "tsx,typescript,tsx")
        self.assertEqual(again.returncode, 0, again.stderr)
        self.assertIsNone(called)
        self.assertEqual(again.stdout.splitlines()[-1], first.stdout.splitlines()[-1])

    def test_languages_of_two_families_are_refused_before_any_dump(self):
        done, called = self.dump(self.tree("mixed"), "--language", "rust,cpp")
        self.assertNotEqual(done.returncode, 0, done.stderr)
        self.assertIn("rust,cpp spans the families cpp, rust", done.stderr)
        self.assertIsNone(called)

    def test_an_empty_dump_warns_each_time_it_is_served(self):
        tree = self.tree("empty")
        for served in ("dumped", "cached"):
            done, _ = self.dump(tree, STAND_IN_ROWS="0")
            self.assertEqual(done.returncode, 0, done.stderr)
            self.assertIn(served, done.stderr)
            self.assertIn(f"the edges dump of {tree} holds 0 rows for --language rust", done.stderr)
            self.assertTrue(Path(done.stdout.splitlines()[-1]).is_file(), done.stdout)

    def test_a_dump_with_rows_does_not_warn(self):
        done, _ = self.dump(self.tree("rows"))
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertNotIn("dump one:", done.stderr)


class OneStateOnBothSides(unittest.TestCase):
    """`dump families` run through the router with one state on both sides, which no comparison can tell apart."""

    @classmethod
    def setUpClass(cls):
        held = tempfile.TemporaryDirectory(prefix="families-same-selftest.")
        cls.addClassCleanup(held.cleanup)
        root = Path(held.name)
        cls.repo = root / "kartta"
        cls.repo.mkdir()
        git = ["git", "-C", str(cls.repo), "-c", "user.name=selftest", "-c", "user.email=selftest@x"]
        subprocess.run([*git, "init", "-q", "-b", "main"], check=True)
        (cls.repo / "Cargo.toml").write_text("[workspace]\n")
        subprocess.run([*git, "add", "Cargo.toml"], check=True)
        subprocess.run([*git, "commit", "-q", "-m", "the root"], check=True)
        (cls.repo / "README.md").write_text("no crate builds from this\n")
        subprocess.run([*git, "add", "README.md"], check=True)
        subprocess.run([*git, "commit", "-q", "-m", "a readme"], check=True)
        cls.first, cls.head = subprocess.run([*git, "rev-parse", "HEAD~1", "HEAD"], check=True, capture_output=True,
                                             text=True).stdout.split()
        config = root / "config.toml"
        config.write_text(f"[kartta]\ncheckout = {json.dumps(cls.repo.as_posix())}\n"
                          f"[paths]\ncache = {json.dumps((root / 'cache').as_posix())}\n")
        cls.families = [sys.executable, str(Path(__file__).resolve().parent.parent / "harness"), "dump", "families"]
        cls.env = dict(os.environ, HARNESS_CONFIG=str(config))

    def families_of(self, rev_a, rev_b):
        return subprocess.run([*self.families, rev_a, rev_b, str(self.repo)], capture_output=True, text=True,
                              env=self.env)

    def test_a_revision_named_twice_is_refused_before_any_dump(self):
        done = self.families_of(self.head, self.head)
        self.assertEqual(done.returncode, 2, done.stdout + done.stderr)
        key = subprocess.run([*self.families[:-1], "one", self.head, "--print-key"], check=True, capture_output=True,
                             text=True, env=self.env).stdout.strip()
        self.assertIn(f"one state, key {key}", done.stderr)
        self.assertEqual(done.stdout, "")

    def test_a_clean_checkout_and_its_head_are_one_state(self):
        done = self.families_of(str(self.repo), self.head)
        self.assertEqual(done.returncode, 2, done.stdout + done.stderr)
        self.assertIn("one state", done.stderr)

    def test_two_states_whose_built_sources_match_read_every_family_same(self):
        done = self.families_of(self.first, self.head)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn("sources that differ: none", done.stdout)
        self.assertIn(" DIFF=0", done.stdout)
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        from languages import FAMILIES
        self.assertEqual([line for line in done.stdout.splitlines() if line.startswith("SAME ")],
                         [f"SAME {family:8} {'edges':12} by source: no crate it builds from differs"
                          for family in FAMILIES])


class FamiliesDumped(unittest.TestCase):
    """`dump families` run through the router over two commits that differ in a shared crate, which dumps every family,
    with every family but rust skipped and the stand-in cargo of DumpOne."""

    @classmethod
    def setUpClass(cls):
        held = tempfile.TemporaryDirectory(prefix="families-dumped-selftest.")
        cls.addClassCleanup(held.cleanup)
        cls.root = Path(held.name).resolve()
        cls.repo = cls.root / "kartta"
        (cls.repo / "crates" / "kartta-graph" / "src").mkdir(parents=True)
        for rel, text in (("Cargo.toml", "[workspace]\n"), ("Cargo.lock", ""), ("crates/kartta-graph/src/lib.rs", "")):
            (cls.repo / rel).write_text(text)
        cls.git("init", "-q", "-b", "main")
        cls.base = cls.commit("the base")
        (cls.repo / "crates" / "kartta-graph" / "src" / "lib.rs").write_text("pub fn changed() {}\n")
        cls.head = cls.commit("a shared change")
        (cls.repo / "crates" / "kartta-lang-go" / "src").mkdir(parents=True)
        (cls.repo / "crates" / "kartta-lang-go" / "src" / "lib.rs").write_text("pub fn go() {}\n")
        cls.go = cls.commit("a go change")
        cls.git("update-ref", "refs/remotes/origin/main", cls.head)
        cls.tree = cls.root / "tree"
        cls.tree.mkdir()
        stand_ins = cls.root / "bin"
        install(stand_ins, "cargo", STAND_IN)
        config = cls.root / "config.toml"
        config.write_text(f"[kartta]\ncheckout = {json.dumps(cls.repo.as_posix())}\n"
                          f"[paths]\ncache = {json.dumps((cls.root / 'cache').as_posix())}\n")
        cls.env = dict(os.environ, HARNESS_CONFIG=str(config), PATH=f"{stand_ins}{os.pathsep}{os.environ['PATH']}",
                       STAND_IN_CALLS=str(cls.root / "calls"))
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        from languages import FAMILIES
        cls.skip = ",".join(family for family in FAMILIES if family != "rust")
        cls.family_names = list(FAMILIES)
        cls.families = [sys.executable, str(Path(__file__).resolve().parent.parent / "harness"), "dump", "families"]

    @classmethod
    def git(cls, *args):
        return subprocess.run(["git", "-C", str(cls.repo), "-c", "user.name=selftest", "-c", "user.email=selftest@x",
                               *args], check=True, capture_output=True, text=True).stdout.strip()

    @classmethod
    def commit(cls, message):
        cls.git("add", "-A")
        cls.git("commit", "-q", "-m", message)
        return cls.git("rev-parse", "HEAD")

    def families_of(self, *args, **env):
        return subprocess.run([*self.families, self.base, self.head, str(self.tree), "--skip", self.skip, *args],
                              capture_output=True, text=True, timeout=40, env=dict(self.env, **env))

    def key_of(self, rev):
        return subprocess.run([*self.families[:-1], "one", rev, "--print-key"], check=True, capture_output=True,
                              text=True, env=self.env).stdout.strip()

    def test_a_dump_past_its_timeout_fails_its_family_and_side_and_is_stopped_with_its_build_or_bin(self):
        for stalled in ("cargo", "bin"):
            with self.subTest(stalled=stalled):
                held = self.root / f"{stalled}.stalled"
                done = self.families_of("--timeout", "6", STAND_IN_STALL=stalled, STAND_IN_STALLED=str(held))
                self.assertEqual(done.returncode, 2, done.stdout + done.stderr)
                self.assertIn("FAIL rust     edges        side a, dump one", done.stderr)
                self.assertIn("ran past --timeout 6s", done.stderr)
                self.assertTrue(held.exists(), f"the stand-in {stalled} never started")
                for _ in range(50):
                    with contextlib.suppress(BlockingIOError):
                        locked(held, wait=False).close()
                        break
                    time.sleep(0.2)
                else:
                    self.fail(f"the stand-in {stalled} outlived the timeout")

    def test_a_diff_line_names_its_family_and_bin(self):
        tree = self.root / "differing"
        tree.mkdir()
        done = subprocess.run([*self.families, self.base, self.head, str(tree), "--skip", self.skip, "--bin", "sites"],
                              capture_output=True, text=True, env=dict(self.env, STAND_IN_ROWS="self"))
        self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
        self.assertIn("DIFF rust     sites        1 -> 1 rows, 1 only in a, 1 only in b  (", done.stdout)

    def test_each_bin_given_dumps_and_every_line_names_its_family_and_bin(self):
        done = self.families_of("--bin", "sites,edges,sites")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        lines = [line for line in done.stdout.splitlines() if line.startswith("SAME ")]
        self.assertEqual(lines, ["SAME rust     sites        1 rows", "SAME rust     edges        1 rows"])
        for commit in (self.base, self.head):
            held = self.root / "cache" / "dumps" / self.key_of(commit)
            dumped = {path.name.split("-")[0] for path in held.glob("*.tsv")}
            self.assertTrue({"edges", "sites"} <= dumped, dumped)

    def test_the_last_line_names_the_tree_and_the_bins(self):
        done = self.families_of("--bin", "implementors,edges")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual(done.stdout.splitlines()[-1], f"SAME=2 DIFF=0 tree={self.tree} bin=implementors,edges")

    def many(self, *args, **env):
        """The exit code of `dump many`, its rows and its stderr."""
        done = subprocess.run([*self.families[:-1], "many", *args], capture_output=True, text=True,
                              env=dict(self.env, **env))
        return done.returncode, [line.split("\t") for line in done.stdout.splitlines()], done.stderr

    def test_many_prints_the_dump_of_each_side_on_each_tree(self):
        other = self.root / "many"
        other.mkdir()
        code, rows, err = self.many("--bin", "defs", f"a={self.base}", f"b={self.head}", "--", str(self.tree),
                                    str(other))
        self.assertEqual(code, 0, err)
        self.assertEqual([row[:2] for row in rows], [[side, str(tree)] for tree in (self.tree, other) for side in "ab"])
        self.assertEqual([Path(dump).parent.name for _, _, dump in rows],
                         [self.key_of(self.base), self.key_of(self.head)] * 2)
        self.assertTrue(all(Path(dump).read_text() == "caller\tcallee\n" for _, _, dump in rows))

    def test_many_skips_a_tree_only_when_every_side_extracts_it_alike(self):
        sides = (f"a={self.base}", f"b={self.head}", "--")
        for rows_of, named in (("1", ["SKIPPED"]), ("self", ["a", "b"])):
            with self.subTest(rows_of=rows_of):
                tree = self.root / f"extracted-{rows_of}"
                tree.mkdir()
                code, rows, err = self.many("--skip-same-extracts", *sides, str(tree), STAND_IN_ROWS=rows_of)
                self.assertEqual(code, 0, err)
                self.assertEqual([row[0] for row in rows], named)
        code, rows, err = self.many("--skip-same-extracts", f"a={self.base}", "--", str(self.tree))
        self.assertEqual((code, rows), (2, []), err)

    def test_many_dumps_a_commit_with_substitutions_from_a_worktree_it_removes(self):
        before = self.git("worktree", "list")
        for name, found in (("fits", "pub fn changed() {}"), ("stale", "pub fn absent() {}")):
            (self.root / f"{name}.sub").write_text(f"path: crates/kartta-graph/src/lib.rs\n--- find\n{found}\n"
                                                   "--- replace\npub fn substituted() {}\n")
        code, rows, err = self.many(f"a={self.head}+{self.root / 'fits.sub'}", "--", str(self.tree))
        self.assertEqual(code, 0, err)
        self.assertRegex(Path(rows[0][2]).parent.name, f"^{self.key_of(self.head)}-[0-9a-f]{{8}}$")
        code, rows, err = self.many(f"a={self.head}+{self.root / 'stale.sub'}", "--", str(self.tree))
        self.assertEqual((code, rows), (2, []), err)
        self.assertIn(f"stale.sub does not apply at {self.head}", err)
        self.assertEqual(self.git("worktree", "list"), before)

    def test_many_refuses_a_bin_dump_one_does_not_dump_and_a_side_without_a_name_or_a_revision(self):
        for args, said in ((("--bin", "nothing", f"a={self.base}"), "invalid choice: 'nothing'"),
                           (("a=",), "a= is not <side>=<rev|checkout>"),
                           ((f"={self.base}",), f"={self.base} is not <side>=<rev|checkout>")):
            with self.subTest(args=args):
                code, rows, err = self.many(*args, "--", str(self.tree))
                self.assertEqual((code, rows), (2, []), err)
                self.assertIn(said, err)

    def test_many_names_the_side_and_tree_whose_dump_failed(self):
        code, rows, err = self.many("--bin", "calls", f"a={self.base}", "--", str(self.tree), STAND_IN_BUILD_FAILS="1")
        self.assertEqual((code, rows), (1, [["a", str(self.tree), "FAILED"]]), err)

    def test_many_gives_the_walks_bin_its_depth(self):
        code, rows, err = self.many("--bin", "walks", "--depth", "2", f"a={self.base}", "--", str(self.tree))
        self.assertEqual((code, len(rows)), (0, 1), err)
        self.assertEqual((self.root / "calls").read_text().splitlines()[-1], "2")

    def test_a_plan_names_what_it_would_dump_and_dumps_nothing(self):
        calls = self.root / "plan.calls"
        done = subprocess.run([*self.families, self.head, self.go, str(self.tree), "--plan", "--bin", "edges,sites"],
                              capture_output=True, text=True, env=dict(self.env, STAND_IN_CALLS=str(calls)))
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        lines = done.stdout.splitlines()
        self.assertEqual(lines[0], "sources that differ: kartta-lang-go")
        self.assertEqual([line for line in lines if line.startswith("DUMP ")],
                         ["DUMP go       edges        on both sides", "DUMP go       sites        on both sides"])
        self.assertEqual([line for line in lines if line.startswith("SAME ")],
                         [f"SAME {family:8} {kind:12} by source: no crate it builds from differs"
                          for kind in ("edges", "sites") for family in self.family_names if family != "go"])
        self.assertEqual(lines[-1], f"SAME={2 * (len(self.family_names) - 1)} DUMP=2 tree={self.tree} bin=edges,sites")
        self.assertFalse(calls.exists())
        self.assertFalse((self.root / "cache" / "dumps" / self.key_of(self.go)).exists())

    def test_main_s_commits_between_the_bases_of_the_sides_are_named(self):
        done = subprocess.run([*self.families, self.base, self.go, str(self.tree), "--plan"], capture_output=True,
                              text=True, env=self.env)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        lines = done.stdout.splitlines()
        self.assertEqual(lines[0], f"a sits on origin/main at {self.base[:12]} and b at {self.head[:12]}: the 1 "
                                   "commits between them, < under a alone and > under b alone, can move the dumps as "
                                   "the change can")
        self.assertEqual(lines[1], f"  > {self.head[:12]} a shared change")

    def test_sides_on_one_commit_of_main_name_no_commit_of_it(self):
        done = subprocess.run([*self.families, self.head, self.go, str(self.tree), "--plan"], capture_output=True,
                              text=True, env=self.env)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertNotIn("origin/main", done.stdout)
        self.assertTrue(done.stdout.startswith("sources that differ: "), done.stdout)

    def test_a_side_that_shares_no_commit_with_main_goes_unchecked(self):
        orphan = self.git("commit-tree", f"{self.base}^{{tree}}", "-m", "an orphan")
        done = subprocess.run([*self.families, orphan, self.go, str(self.tree), "--plan"], capture_output=True,
                              text=True, env=self.env)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual(done.stdout.splitlines()[0], "a shares no commit with origin/main: which commit of main each "
                                                      "side sits on goes unchecked")
        self.assertIn("DUMP ", done.stdout)

    def test_past_ten_commits_between_the_bases_the_rest_are_counted(self):
        tip = self.head
        for number in range(11):
            tip = self.git("commit-tree", f"{self.head}^{{tree}}", "-p", tip, "-m", f"main moved {number}")
        self.git("update-ref", "refs/remotes/origin/main", tip)
        self.addCleanup(self.git, "update-ref", "refs/remotes/origin/main", self.head)
        done = subprocess.run([*self.families, self.base, tip, str(self.tree), "--plan"], capture_output=True,
                              text=True, env=self.env)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        lines = done.stdout.splitlines()
        self.assertIn(": the 12 commits between them,", lines[0])
        self.assertEqual(len([line for line in lines[1:11] if line.startswith("  > ")]), 10)
        self.assertEqual(lines[11], f"  and 2 more: git log --left-right {self.base[:12]}...{tip[:12]}")

    def test_a_checkout_of_another_repository_goes_unchecked(self):
        foreign = self.root / "foreign"
        foreign.mkdir()
        for args in (("init", "-q", "-b", "main"), ("commit", "-q", "--allow-empty", "-m", "elsewhere")):
            subprocess.run(["git", "-C", str(foreign), "-c", "user.name=selftest", "-c", "user.email=selftest@x",
                            *args], check=True, capture_output=True)
        done = subprocess.run([*self.families, str(foreign), str(self.repo), str(self.tree), "--plan"],
                              capture_output=True, text=True, env=self.env)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual(done.stdout.splitlines()[0], f"a is no commit of {self.repo}: which commit of main each side "
                                                      "sits on goes unchecked")
        self.assertIn("DUMP ", done.stdout)

    def test_a_repository_without_origin_main_goes_unchecked(self):
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        self.addCleanup(self.git, "update-ref", "refs/remotes/origin/main", self.head)
        done = subprocess.run([*self.families, self.base, self.go, str(self.tree), "--plan"], capture_output=True,
                              text=True, env=self.env)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual(done.stdout.splitlines()[0], "no origin/main: which commit of main each side sits on goes "
                                                      "unchecked")
        self.assertIn("DUMP ", done.stdout)

    def test_a_plan_over_two_checkouts_says_it_read_no_source(self):
        other = self.root / "other"
        self.git("worktree", "add", "-q", "--detach", str(other), self.base)
        calls = self.root / "checkouts.calls"
        done = subprocess.run([*self.families, str(self.repo), str(other), str(self.tree), "--plan"],
                              capture_output=True, text=True, env=dict(self.env, STAND_IN_CALLS=str(calls)))
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertFalse(calls.exists())
        self.assertIn("sources that differ: not read, since both sides are checkouts, so no family reads SAME by "
                      "source\n", done.stdout)
        self.assertIn(f"SAME=0 DUMP={len(self.family_names)} tree=", done.stdout)

    def test_a_bin_families_does_not_read_is_refused(self):
        done = self.families_of("--bin", "edges,includes")
        self.assertEqual(done.returncode, 2, done.stdout + done.stderr)
        self.assertIn("includes: dump families reads the bins edges, sites, implementors", done.stderr)


def main():
    if "--help" in sys.argv[1:] or "-h" in sys.argv[1:]:
        print(__doc__)
        sys.exit(0)
    passed = unittest.main(module=__name__, argv=[sys.argv[0], *sys.argv[1:]], exit=False).result.wasSuccessful()
    sys.exit(0 if passed else 1)


if __name__ == "__main__":
    main()
