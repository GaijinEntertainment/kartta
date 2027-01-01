#!/usr/bin/env python3
"""usage: harness eval selftest

Runs harness eval over a throwaway repository with a stand-in for the claude command, and checks the checkouts it
makes and the scores it prints. It reads no configured tree and no configured arm, and starts no agent.
"""
import ensurepip
import io
import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
import zipfile
from pathlib import Path
from unittest import mock

HARNESS = Path(__file__).resolve().parent.parent / "harness"
STAND_IN = """#!/usr/bin/env python3
import json, os, subprocess, sys, time
args = sys.argv[1:]
servers = json.loads(args[args.index("--mcp-config") + 1])["mcpServers"]
if os.environ.get("STAND_IN_WRITES"):
    open(os.environ["STAND_IN_WRITES"], "w").close()
with open(os.path.join(os.environ["STAND_IN_LOG"], f"{time.time_ns()}-{os.getpid()}"), "w") as log:
    json.dump({"cwd": os.getcwd(), "files": sorted(os.listdir(".")), "args": args}, log)
calls = [{"type": "tool_use", "name": "Grep"}] + [{"type": "tool_use", "name": f"mcp__{name}__find"} for name in servers]
for path, text in json.loads(os.environ["STAND_IN_EDITS"]).items():
    calls.append({"type": "tool_use", "name": "Edit", "input": {"file_path": path}})
    calls += [{"type": "tool_use", "name": f"mcp__{name}__check"} for name in servers]
    if text is None:
        os.remove(path)
    elif isinstance(text, dict):
        os.rename(path, text["moved_to"])
    else:
        with open(path, "w", newline="") as edited:
            edited.write(text)
tools = ["Grep", *(f"mcp__{name}__{tool}" for name in servers for tool in ("find", "check", "unused"))]
print(json.dumps({"type": "system", "subtype": "init", "claude_code_version": "0.0.0", "plugins": [{"name": "seated"}],
                  "tools": tools,
                  "mcp_servers": [{"name": name} for name in [*servers, "machine-wide"]]}))
print(json.dumps({"type": "assistant", "message": {"content": calls}}))
if os.environ.get("STAND_IN_LINGERS"):
    beat = "import sys, time\\nwhile True:\\n    open(sys.argv[1], 'a').write('.')\\n    time.sleep(0.05)"
    orphan = "import subprocess, sys; subprocess.Popen([sys.executable, '-c', *sys.argv[1:]])"
    subprocess.run([sys.executable, "-c", orphan, beat, os.environ["STAND_IN_LINGERS"]])
    while not os.path.exists(os.environ["STAND_IN_LINGERS"]):
        time.sleep(0.01)
print(json.dumps({"type": "result", "duration_ms": 2000,
                  "modelUsage": {"m": {"inputTokens": 10, "outputTokens": 5}},
                  "structured_output": json.loads(os.environ["STAND_IN_ANSWER"])}), flush=True)
if os.environ.get("STAND_IN_LINGERS"):
    time.sleep(600)
"""


def install(directory, name, script):
    """Put the script in the directory as the command of that name. Windows starts only an .exe by a bare name and would
    go on to the installed one, so there the script is appended to the launcher pip makes a console script from."""
    directory.mkdir()
    if os.name != "nt":
        (directory / name).write_text(script)
        (directory / name).chmod(0o755)
        return
    pip = next((Path(ensurepip.__file__).parent / "_bundled").glob("pip-*.whl"))
    with zipfile.ZipFile(pip) as wheel:
        launcher = wheel.read("pip/_vendor/distlib/t64.exe")
    packed = io.BytesIO()
    with zipfile.ZipFile(packed, "w") as archive:
        archive.writestr("__main__.py", script)
    (directory / f"{name}.exe").write_bytes(launcher + f'#!"{sys.executable}"\n'.encode() + packed.getvalue())


class Eval(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="eval-selftest.")
        self.addCleanup(held.cleanup)
        self.root = Path(held.name).resolve()
        self.repo = self.root / "repo"
        self.commit({"svc/api/handler.go": "old", "svc/store/store.go": "old", "svc/doc.go": "old"})
        task = self.commit({"svc/api/handler.go": "new", "svc/store/store.go": "new", "svc/doc.go": "new",
                            "svc/added.go": "new"})
        install(self.root / "bin", "claude", STAND_IN)
        (self.root / "log").mkdir()
        (self.root / "config.toml").write_text(
            '[[arms]]\nname = "base"\n[[arms]]\nname = "tool"\nsetup = "echo {root} >> setup.txt"\n'
            '[arms.mcp.graph]\ncommand = "serve"\nargs = ["{root}"]\n')
        (self.root / "suite.json").write_text(json.dumps({"repo": str(self.repo), "ignore": ["*_test.go"], "tasks": [{
            "id": "t1", "commit": task, "statement": "change the service", "optional": ["svc/doc.go"],
            "required": ["svc/api/handler.go", "svc/store/store.go"]}]}))

    def commit(self, files, message="change"):
        for rel, text in files.items():
            path = self.repo / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
        git = ["git", "-C", str(self.repo), "-c", "user.name=t", "-c", "user.email=t@example.com"]
        subprocess.run(["git", "init", "-q", str(self.repo)], check=True)
        subprocess.run([*git, "add", "-A"], check=True)
        subprocess.run([*git, "commit", "-q", "-m", message], check=True)
        return subprocess.run([*git, "rev-parse", "HEAD"], check=True, capture_output=True, text=True).stdout.strip()

    def eval(self, action, *args, answer=(), writes="", lingers="", edits=()):
        env = dict(os.environ, STAND_IN_WRITES=writes, STAND_IN_LINGERS=lingers, STAND_IN_EDITS=json.dumps(dict(edits)),
                   HARNESS_CONFIG=str(self.root / "config.toml"),
                   PATH=f"{self.root / 'bin'}{os.pathsep}{os.environ['PATH']}", STAND_IN_LOG=str(self.root / "log"),
                   STAND_IN_ANSWER=json.dumps({"files_to_modify": [{"path": path} for path in answer]}))
        return subprocess.run([sys.executable, str(HARNESS), "eval", action, str(self.root / "suite.json"),
                               str(self.root / "out"), *args], env=env, capture_output=True, text=True, timeout=120)

    def asked(self):
        return [json.loads(asked.read_text()) for asked in sorted((self.root / "log").iterdir())]

    def rows(self, done):
        table = done.stdout.split("\n\n")[0].splitlines()
        return [dict(zip(table[0].split("\t"), line.split("\t"))) for line in table[1:]]

    def test_each_arm_works_in_the_parent_commit_and_its_setup_ran_there(self):
        done = self.eval("run")
        self.assertEqual(done.returncode, 0, done.stderr)
        by_arm = {Path(ask["cwd"]).name: ask for ask in self.asked()}
        self.assertEqual(by_arm["base"]["files"], ["svc"])
        self.assertEqual(by_arm["tool"]["files"], ["setup.txt", "svc"])
        checkout = self.root / "out" / "trees" / "t1" / "tool"
        self.assertEqual((checkout / "setup.txt").read_text().strip(), str(checkout))
        self.assertEqual((checkout / "svc/api/handler.go").read_text(), "old")
        self.assertFalse((checkout / "svc/added.go").exists())
        servers = json.loads(by_arm["tool"]["args"][by_arm["tool"]["args"].index("--mcp-config") + 1])
        self.assertEqual(servers, {"mcpServers": {"graph": {"command": "serve", "args": [str(checkout)],
                                                            "env": {"KARTTA_UPDATE_CHECK": "off"}}}})

    def test_a_checkout_holds_a_repository_with_a_symbolic_link(self):
        git = ["git", "-C", str(self.repo), "-c", "user.name=t", "-c", "user.email=t@example.com"]
        target = subprocess.run([*git, "hash-object", "-w", "--stdin"], input=b"svc/doc.go", check=True,
                                capture_output=True).stdout.decode().strip()
        subprocess.run([*git, "update-index", "--add", "--cacheinfo", f"120000,{target},link.go"], check=True)
        subprocess.run([*git, "commit", "-q", "-m", "link"], check=True)
        suite = json.loads((self.root / "suite.json").read_text())
        suite["tasks"][0]["commit"] = self.commit({"svc/doc.go": "newer"})
        (self.root / "suite.json").write_text(json.dumps(suite))
        done = self.eval("run", "--arms", "base")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(self.asked()[0]["files"], ["link.go", "svc"])

    def test_a_second_run_keeps_the_checkouts_and_the_finished_transcripts(self):
        self.eval("run", "--arms", "tool")
        self.eval("run", "--arms", "tool", "--runs", "2")
        self.assertEqual(len(self.asked()), 2)
        self.assertEqual(len((self.root / "out/trees/t1/tool/setup.txt").read_text().splitlines()), 1)

    def test_coverage_counts_the_required_files_an_answer_names(self):
        done = self.eval("run", "--arms", "tool", answer=[
            str(self.root / "out/trees/t1/tool/svc/api/handler.go"), "store/store.go", "svc/doc.go",
            "svc/api/handler_test.go", "svc/unrelated.go"])
        row, = self.rows(done)
        self.assertEqual((row["coverage"], row["found"], row["extra"]), ("1.00", "2/2", "1"))
        self.assertEqual((row["calls"], row["own_calls"], row["seconds"], row["tokens"]), ("2", "1", "2", "15"))

    def test_a_required_file_counts_though_an_ignore_pattern_matches_it(self):
        suite = json.loads((self.root / "suite.json").read_text())
        (self.root / "suite.json").write_text(json.dumps(suite | {"ignore": ["svc/store/*"]}))
        row, = self.rows(self.eval("run", "--arms", "base", answer=["svc/api/handler.go", "svc/store/store.go"]))
        self.assertEqual(row["found"], "2/2")

    def test_a_missed_required_file_lowers_coverage(self):
        row, = self.rows(self.eval("run", "--arms", "base", answer=["svc/api/handler.go"]))
        self.assertEqual((row["coverage"], row["found"], row["own_calls"]), ("0.50", "1/2", "0"))

    def test_the_report_lists_what_a_run_loaded_beside_its_arm(self):
        done = self.eval("run", "--arms", "tool")
        self.assertIn('"other_servers": ["machine-wide"], "plugins": ["seated"]', done.stdout)

    def test_run_lists_the_files_an_agent_wrote_in_its_checkout(self):
        done = self.eval("run", writes="svc/left-behind.txt")
        self.assertEqual(done.stdout.split("files written in a checkout since its setup:\n")[1],
                         "t1\tbase\t1\tsvc/left-behind.txt\nt1\ttool\t1\tsvc/left-behind.txt\n")

    def test_a_run_ends_with_its_answer_and_stops_what_the_agent_left_running(self):
        done = self.eval("run", "--arms", "base", lingers=str(self.root / "left"), answer=["svc/api/handler.go"])
        self.assertEqual(self.rows(done)[0]["found"], "1/2")
        beats = -1
        for _ in range(10):
            earlier, beats = beats, (self.root / "left").stat().st_size
            if beats == earlier:
                return
            time.sleep(0.5)
        self.fail("a process the agent left outlived its run")

    def test_no_memory_writes_is_said_to_the_agent_only_when_asked_for(self):
        self.eval("run", "--arms", "base")
        self.eval("run", "--arms", "base", "--runs", "2", "--no-memory-writes")
        plain, told = (ask["args"][1] for ask in self.asked())
        self.assertNotIn("memory", plain)
        self.assertEqual(told, plain.replace("change the service", "Write nothing to a memory, a note store or a "
                         "knowledge base while you work: a later run of this task would read it.\n\n"
                         "change the service"))

    def test_score_reads_the_transcripts_a_run_left(self):
        ran = self.eval("run", "--runs", "2", answer=["svc/api/handler.go"])
        self.assertEqual(len(self.rows(ran)), 4)
        self.assertEqual(self.eval("score").stdout + "\nfiles written in a checkout since its setup:\n", ran.stdout)
        self.assertEqual(len(self.asked()), 4)

    def score(self, answers, *args, calls=None, section=2):
        suite = json.loads((self.root / "suite.json").read_text())
        suite["tasks"].append(suite["tasks"][0] | {"id": "t2", "required": ["svc/doc.go"], "optional": []})
        (self.root / "suite.json").write_text(json.dumps(suite))
        for (task_id, arm, run), answer in answers.items():
            transcript = self.root / "out" / "runs" / f"{task_id}.{arm}.{run}.jsonl"
            transcript.parent.mkdir(parents=True, exist_ok=True)
            result = [] if answer is None else [{"type": "result", "structured_output": {
                "files_to_modify": [{"path": path} for path in answer]}}]
            made = (calls or {}).get((task_id, arm, run), [])
            used = [{"type": "assistant", "message": {"content": [
                {"type": "tool_use", "name": name, "input": given} for name, given in made]}}]
            transcript.write_text("".join(json.dumps(event) + "\n" for event in [{"type": "system"}, *used, *result]))
        done = self.eval("score", *args)
        self.assertEqual(done.returncode, 0, done.stderr)
        parts = done.stdout.split("\n\n")
        table = parts[1].splitlines()
        by_arm = {line.split("\t")[0]: dict(zip(table[0].split("\t"), line.split("\t"))) for line in table[1:]}
        return {arm: (row["mean coverage"], row["mean coverage, unsaturated tasks"]) for arm, row in by_arm.items()}, \
            parts[section]

    def test_score_names_the_tasks_every_run_of_every_arm_covers_fully(self):
        both = ["svc/api/handler.go", "svc/store/store.go"]
        answers = {("t1", "base", 1): both, ("t1", "base", 2): both, ("t1", "tool", 1): both,
                   ("t2", "base", 1): ["svc/doc.go"], ("t2", "tool", 1): [], ("t2", "tool", 2): ["svc/doc.go"]}
        means, saturated = self.score(answers)
        self.assertEqual(means, {"base": ("1.00", "1.00"), "tool": ("0.67", "0.50")})
        self.assertEqual(saturated, "tasks every run of every arm covers fully: 1 of 2\nt1")
        means, saturated = self.score(answers, "--only", "t1")
        self.assertEqual(means, {"base": ("1.00", "-"), "tool": ("1.00", "-")})
        self.assertEqual(saturated, "tasks every run of every arm covers fully: 1 of 1\nt1")

    def test_a_task_no_arm_ran_counts_among_the_tasks(self):
        both = ["svc/api/handler.go", "svc/store/store.go"]
        _, saturated = self.score({("t1", "base", 1): both, ("t1", "tool", 1): both})
        self.assertEqual(saturated, "tasks every run of every arm covers fully: 1 of 2\nt1")

    def test_a_task_an_arm_did_not_finish_is_not_saturated(self):
        both = ["svc/api/handler.go", "svc/store/store.go"]
        means, saturated = self.score({("t1", "base", 1): both, ("t1", "tool", 1): both, ("t1", "tool", 2): None,
                                       ("t2", "base", 1): ["svc/doc.go"]})
        self.assertEqual(means, {"base": ("1.00", "1.00"), "tool": ("1.00", "1.00")})
        self.assertEqual(saturated, "tasks every run of every arm covers fully: 0 of 2")

    def test_score_lists_the_runs_that_named_a_path_outside_their_checkout(self):
        both = ["svc/api/handler.go", "svc/store/store.go"]
        checkout = self.root / "out" / "trees" / "t1" / "tool"
        calls = {("t1", "tool", 1): [("Read", {"file_path": str(checkout / "svc/doc.go")}),
                                     ("Glob", {"pattern": "**/*.go", "path": str(checkout)}),
                                     ("Grep", {"pattern": "/page", "path": "svc"}),
                                     ("Grep", {"pattern": "page", "path": ".."}),
                                     ("Glob", {"pattern": "*.go", "path": str(self.root)}),
                                     ("Read", {"file_path": str(self.repo / "svc/api/handler.go")}),
                                     ("Glob", {"pattern": "../**/handler.go"}),
                                     ("Bash", {"command": f"cat {checkout}/svc/doc.go 2>/dev/null"}),
                                     ("Bash", {"command": "find / /opt -name repo -type d"}),
                                     ("Bash", {"command": "ls /dev/../tmp"}),
                                     ("Bash", {"command": "ls ~/notes"}),
                                     ("Read", {"file_path": "/dev/../etc/hosts"}),
                                     ("Bash", {"command": "true;/etc/hosts"}),
                                     ("Bash", {"command": "cat {,/etc/passwd}"}),
                                     ("Bash", {"command": "cat '/tmp/outside file'"})],
                 ("t1", "base", 1): [("Bash", {"command": "rg -n page svc 2>/dev/null"})]}
        _, listed = self.score({("t1", "base", 1): both, ("t1", "tool", 1): both}, calls=calls, section=3)
        self.assertEqual(listed, "runs that named a path outside their checkout, a Bash command by the paths its text "
                         f"holds: 1 of 2\nt1\ttool\t1\t11\t..\t{self.root}\t{self.repo / 'svc/api/handler.go'}\t"
                         "../**/handler.go\t/")
        row, = (row for row in json.loads((self.root / "out" / "scores.json").read_text()) if row["outside"])
        self.assertEqual(row["outside"][-1], "/tmp/outside file")

    @unittest.skipUnless(os.name == "nt", "drive letters and /c/ paths are how Windows writes a path")
    def test_a_windows_path_names_the_checkout_in_each_form_the_agent_writes(self):
        checkout = self.root / "out" / "trees" / "t1" / "tool"
        bash = f"/{checkout.drive[0].lower()}{checkout.as_posix()[2:]}"
        calls = {("t1", "tool", 1): [("Bash", {"command": f"cat {bash}/svc/doc.go '{checkout}' {checkout.as_posix()}"}),
                                     ("Bash", {"command": "ls /c/outside"}), ("Bash", {"command": "ls C:/outside"}),
                                     ("Bash", {"command": 'ls "C:\\outside dir"'})]}
        answer = [f"{bash}/svc/api/handler.go", str(checkout / "svc/store/store.go")]
        means, _ = self.score({("t1", "tool", 1): answer}, "--arms", "tool", calls=calls)
        self.assertEqual(means, {"tool": ("1.00", "-")})
        row, = json.loads((self.root / "out" / "scores.json").read_text())
        self.assertEqual((row["extra"], row["outside"]), ([], ["/c/outside", "C:/outside", "C:\\outside dir"]))

    def test_score_of_one_arm_keeps_the_rows_of_the_others_while_their_transcripts_remain(self):
        both = ["svc/api/handler.go", "svc/store/store.go"]
        self.score({("t1", "base", 1): both, ("t1", "tool", 1): both, ("t1", "tool", 2): ["svc/doc.go"],
                    ("t2", "base", 1): ["svc/doc.go"]})
        scores = self.root / "out" / "scores.json"
        earlier = {(row["task"], row["arm"], row["run"]): row for row in json.loads(scores.read_text())}
        transcript = self.root / "out" / "runs" / "t1.base.1.jsonl"
        transcript.write_text(transcript.read_text().replace('"svc/store/store.go"', '"svc/unrelated.go"'))
        done = self.eval("score", "--arms", "base", "--only", "t1")
        earlier[("t1", "base", 1)] |= {"found": 1, "missed": ["svc/store/store.go"], "extra": ["svc/unrelated.go"]}
        self.assertEqual(sorted(json.dumps(row, sort_keys=True) for row in json.loads(scores.read_text())),
                         sorted(json.dumps(row, sort_keys=True) for row in earlier.values()))
        self.assertIn("\nscores.json keeps 3 rows an earlier score wrote for the tasks and arms this one did not "
                      "grade: tool 2, base 1\n", done.stdout)
        (self.root / "out" / "runs" / "t1.tool.2.jsonl").unlink()
        self.eval("score", "--arms", "base", "--only", "t1")
        self.assertEqual(sorted(json.dumps(row, sort_keys=True) for row in json.loads(scores.read_text())),
                         sorted(json.dumps(row, sort_keys=True) for key, row in earlier.items()
                                if key != ("t1", "tool", 2)))

    def reuse_suite(self, **changed):
        suite = json.loads((self.root / "suite.json").read_text())
        suite["tasks"].append({"id": "r1", "commit": suite["tasks"][0]["commit"], "statement": "page the listing",
                               "expected": ["clamp_page", "PageBounds"]} | changed)
        (self.root / "suite.json").write_text(json.dumps(suite))

    def reuse_rows(self, done):
        self.assertEqual(done.returncode, 0, done.stderr)
        runs, by_arm = done.stdout.split("\n\n")[:2]
        self.assertIn("\tused the expected code\t", runs)
        return self.rows(done), [line.split("\t") for line in by_arm.splitlines()[1:]]

    def test_a_reuse_run_used_the_expected_code_when_a_line_it_added_names_it_outside_a_comment(self):
        self.reuse_suite()
        texts = {"old\nreturn clamp_page(at)": "yes", "old\n/* bounds */ PageBounds(at)": "yes",
                 'old\nlog("issue # 5", `${clamp_page(at)}`)': "yes", "old\n*at = clamp_page(at)": "yes",
                 "old\nreturn at % 10": "no", "old\nclamp_page_two(at)": "no",
                 "old\n// clamp_page would do": "no", "old\n   # clamp_page": "no", "old\n * as clamp_page does": "no",
                 "old\nreturn at // not clamp_page": "no", "old\nreturn at /* clamp_page */": "no"}
        for run, (text, used) in enumerate(texts.items(), 1):
            with self.subTest(text):
                done = self.eval("run", "--only", "r1", "--arms", "base", "--runs", str(run),
                                 edits={"svc/api/handler.go": text})
                self.assertEqual(self.reuse_rows(done)[0][-1]["used the expected code"], used)
                diff = (self.root / "out" / "runs" / f"r1.base.{run}.diff").read_text()
                self.assertEqual([line for line in diff.splitlines()[4:] if line.startswith("+")],
                                 ["+" + text.splitlines()[1]])
        _, by_arm = self.reuse_rows(done)
        self.assertEqual(by_arm, [["base", "11", "4", "15", "2", "2"]])

    def test_a_reuse_run_implements_the_change_in_a_checkout_of_its_own(self):
        self.reuse_suite()
        done = self.eval("run", "--only", "r1", "--runs", "2", edits={"svc/doc.go": None, "svc/added.go": "clamp_page"})
        asked = self.asked()
        trees = self.root / "out" / "trees" / "r1"
        self.assertEqual(sorted(ask["cwd"] for ask in asked),
                         [str(trees / arm / run) for arm in ("base", "tool") for run in ("1", "2")])
        self.assertTrue(all("svc" in ask["files"] and (Path(ask["cwd"]) / "svc/added.go").exists() for ask in asked))
        diff = (self.root / "out" / "runs" / "r1.tool.2.diff").read_text()
        self.assertEqual([line for line in diff.splitlines() if line.startswith("diff")],
                         ["diff --git a/tool/2/svc/added.go b/tool/2/svc/added.go",
                          "diff --git a/tool/2.start/svc/doc.go b/tool/2.start/svc/doc.go"])
        self.assertTrue(all(row["used the expected code"] == "yes" for row in self.reuse_rows(done)[0]))
        args = asked[0]["args"]
        self.assertNotIn("--json-schema", args)
        self.assertEqual(args[args.index("--disallowedTools") + 1], "WebFetch WebSearch")
        self.assertIn("Edit Write NotebookEdit", args[args.index("--allowedTools") + 1])
        self.assertNotRegex(args[1].lower(), "exist|helper|reuse|re-use|duplicat|already")

    def test_what_the_setup_of_an_arm_wrote_is_not_the_work_of_a_reuse_run(self):
        self.reuse_suite(expected=["trees"])
        done = self.eval("run", "--only", "r1", "--arms", "tool")
        self.assertIn("trees", (self.root / "out/trees/r1/tool/1/setup.txt").read_text())
        self.assertEqual((self.root / "out/runs/r1.tool.1.diff").read_text(), "")
        row, = self.reuse_rows(done)[0]
        self.assertEqual((row["used the expected code"], row["own tools called before the first edit"]),
                         ("no", "no edit call"))
        self.assertIn("\nno edit call: the transcript holds no Edit, Write or NotebookEdit call; this report does not "
                      "tell a run that wrote through Bash from one that wrote nothing\n", done.stdout)

    def test_the_diff_of_a_reuse_run_holds_what_it_changed_since_the_setup(self):
        self.reuse_suite()
        setup = self.root / "setup.py"
        setup.write_text("import os\nos.remove('svc/doc.go')\nopen('index.txt', 'w').write('clamp_page\\n')\n"
                         "open('svc/store/store.go', 'w').write('clamp_page\\n')\n")
        config = (self.root / "config.toml").read_text()
        (self.root / "config.toml").write_text(config.replace(
            'setup = "echo {root} >> setup.txt"', f"setup = '\"{sys.executable}\" \"{setup}\"'"))
        done = self.eval("run", "--only", "r1", "--arms", "tool", edits={
            "svc/api/handler.go": {"moved_to": "svc/moved.go"}, "svc/store/store.go": "clamp_page\nmine\n"})
        self.assertEqual(self.reuse_rows(done)[0][0]["used the expected code"], "no")
        diff = (self.root / "out/runs/r1.tool.1.diff").read_text().splitlines()
        self.assertEqual([line for line in diff if line.startswith(("---", "+++"))],
                         ["--- a/tool/1.start/svc/api/handler.go", "+++ /dev/null",
                          "--- /dev/null", "+++ b/tool/1/svc/moved.go",
                          "--- a/tool/1.start/svc/store/store.go", "+++ b/tool/1/svc/store/store.go"])
        self.assertEqual([line for line in diff if line.startswith(("-", "+")) and line[1:3] not in ("--", "++")],
                         ["-old", "+old", "+mine"])

    def user_git_config(self, text):
        path = self.root / "gitconfig"
        path.write_text(text)
        patched = mock.patch.dict(os.environ, GIT_CONFIG_GLOBAL=str(path))
        patched.start()
        self.addCleanup(patched.stop)

    @unittest.skipUnless(os.name == "nt", "only Windows limits a path to 260 characters")
    def test_the_diff_of_a_reuse_run_holds_its_change_beside_a_path_over_260_characters(self):
        self.user_git_config("")
        parent = self.root / "out/trees/r1/.parent"
        name = "n" * (265 - len(str(parent / "svc")) - 1)
        self.commit({f"svc/{name}": "old"})
        self.reuse_suite(commit=self.commit({"svc/doc.go": "newer"}))
        done = self.eval("run", "--only", "r1", "--arms", "base", edits={"svc/api/handler.go": "clamp_page"})
        self.assertEqual(self.reuse_rows(done)[0][0]["used the expected code"], "yes")
        self.assertTrue((parent / "svc" / name).exists())
        diff = (self.root / "out/runs/r1.base.1.diff").read_text()
        self.assertEqual([line for line in diff.splitlines() if line.startswith("diff")],
                         ["diff --git a/.parent/svc/api/handler.go b/base/1/svc/api/handler.go"])

    def test_an_error_of_git_diff_stops_the_run_though_git_exits_as_for_a_difference(self):
        self.reuse_suite()
        (self.root / "attributes").write_text("*.go filter=broken\n")
        self.user_git_config(f'[core]\n\tattributesFile = "{(self.root / "attributes").as_posix()}"\n'
                             '[filter "broken"]\n\tclean = exit 3\n')
        done = self.eval("run", "--only", "r1", "--arms", "base", edits={"svc/doc.go": "clamp_page"})
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("git diff of .parent and base/1 failed in", done.stderr)
        self.assertIn("error: external filter 'exit 3' failed", done.stderr)
        self.assertFalse((self.root / "out/runs/r1.base.1.diff").exists())

    def test_a_warning_of_git_diff_about_line_endings_does_not_stop_the_run(self):
        self.reuse_suite()
        self.user_git_config("[core]\n\tautocrlf = input\n\tsafecrlf = warn\n")
        done = self.eval("run", "--only", "r1", "--arms", "base", edits={"svc/doc.go": "clamp_page\r\n"})
        self.assertEqual(self.reuse_rows(done)[0][0]["used the expected code"], "yes")
        trees = self.root / "out/trees/r1"
        warned = subprocess.run(["git", "diff", "--no-index", "--", ".parent", "base/1"], cwd=trees,
                                capture_output=True, text=True)
        self.assertRegex(warned.stderr, "^warning: .*CRLF will be replaced by LF")

    def test_a_task_with_an_empty_expected_list_is_a_change_task(self):
        self.reuse_suite(required=["svc/doc.go"], expected=[])
        done = self.eval("run", "--only", "r1", "--arms", "base", answer=["svc/doc.go"])
        self.assertEqual([(row["task"], row["coverage"]) for row in self.rows(done)], [("r1", "1.00")])
        self.assertIn("--json-schema", self.asked()[0]["args"])

    def test_a_reuse_run_that_did_not_finish_starts_again_in_a_new_checkout(self):
        self.reuse_suite()
        self.eval("run", "--only", "r1", "--arms", "base", edits={"svc/doc.go": "clamp_page"})
        (self.root / "out/runs/r1.base.1.jsonl").write_text('{"type": "system"}\n')
        done = self.eval("run", "--only", "r1", "--arms", "base", edits={"svc/api/handler.go": "other"})
        self.assertEqual(self.reuse_rows(done)[0][0]["used the expected code"], "no")
        self.assertEqual((self.root / "out/trees/r1/base/1/svc/doc.go").read_text(), "old")

    def test_the_report_counts_the_calls_of_each_tool_of_an_arm_and_those_before_the_first_edit(self):
        self.reuse_suite()
        done = self.eval("run", "--runs", "2", edits={"svc/doc.go": "new", "svc/added.go": "new"})
        self.assertEqual(done.returncode, 0, done.stderr)
        changes, _, saturated, reuse, _, _, tools, *_ = done.stdout.split("\n\n")
        self.assertEqual([line.split("\t")[:3] for line in changes.splitlines()[1:]],
                         [["t1", "base", "1"], ["t1", "base", "2"], ["t1", "tool", "1"], ["t1", "tool", "2"]])
        self.assertEqual(saturated, "tasks every run of every arm covers fully: 0 of 1")
        self.assertEqual([(line.split("\t")[1], line.split("\t")[-1]) for line in reuse.splitlines()[1:]],
                         [("base", "none")] * 2 + [("tool", "mcp__graph__find")] * 2)
        self.assertEqual(tools, "arm\ttool\tcalls\truns that called it\ntool\tmcp__graph__check\t8\t4\n"
                         "tool\tmcp__graph__find\t4\t4\ntool\tmcp__graph__unused\t0\t0")

    def test_a_task_with_required_files_and_expected_names_stops_the_run(self):
        self.reuse_suite(required=["svc/doc.go"])
        done = self.eval("run")
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("task 'r1' of", done.stderr)
        self.assertIn("needs either required files or expected names, one of the two", done.stderr)

    def test_mine_drafts_a_task_from_a_commit_that_changes_existing_files_in_several_places(self):
        wide = self.commit({"svc/api/handler.go": "3", "svc/store/store.go": "3", "svc/api/handler_test.go": "3",
                            "svc/doc.go": "3", "svc/new/added.go": "3"},
                           "widen the service\n\nNote: paging\nCallers could not page.\nTask: T-1\n\nThe second paragraph.")
        self.commit({"svc/api/handler.go": "4", "svc/store/store.go": "4", "svc/doc.go": "4", "svc/added.go": "4"},
                    "touch more files than asked for")
        done = subprocess.run([sys.executable, str(HARNESS), "eval", "mine", str(self.repo), "--files", "3-3",
                               "--dirs", "3", "--ignore", "*_test.go", "--max", "1"], capture_output=True, text=True)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(json.loads(done.stdout), {"repo": str(self.repo), "ignore": ["*_test.go"], "tasks": [{
            "id": wide[:9], "commit": wide, "statement": "widen the service\n\nNote: paging\nCallers could not page.",
            "required": ["svc/api/handler.go", "svc/doc.go", "svc/store/store.go"], "optional": []}]})

    def test_an_arm_named_twice_stops_the_run(self):
        with (self.root / "config.toml").open("a") as config:
            config.write('[[arms]]\nname = "base"\n')
        done = self.eval("run")
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("names an arm twice: base, tool, base", done.stderr)

    def test_an_arm_whose_name_cannot_name_a_directory_stops_the_run(self):
        with (self.root / "config.toml").open("a") as config:
            config.write('[[arms]]\nname = "base.ready"\n')
        done = self.eval("run")
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("an arm's name is letters, digits, _ and - only, since it names a directory; found 'base.ready'",
                      done.stderr)

    def test_an_arm_the_configuration_does_not_name_stops_the_run(self):
        done = self.eval("run", "--arms", "absent")
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("names no arm absent: the arms are base, tool", done.stderr)


if __name__ == "__main__":
    unittest.main(argv=[sys.argv[0]])
