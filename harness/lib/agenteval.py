#!/usr/bin/env python3
"""Measure what an agent configuration reaches on changes taken from a repository's history.

usage: harness eval run <suite.json> <out-dir> [--arms a,b] [--only id,id] [--runs N] [--model M] [--effort E]
                        [--parallel N] [--budget USD] [--no-memory-writes]
       harness eval score <suite.json> <out-dir>

A suite names a git repository and its tasks. A task is a commit: the agent works in a checkout of the commit's
parent, reads the task's statement, prepares the change without writing it, and answers with the files it would
modify. The score counts how many of the task's required files the answer holds.

suite.json: {"repo": "<path of a git repository>", "ignore": ["<fnmatch pattern>", ...],
  "tasks": [{"id", "commit", "statement", "required": [path, ...], "optional": [path, ...]}]}.
  statement  the intent of the change, with no list of what to touch
  required   the files a correct implementation must modify
  optional   files the commit touched that an implementation may leave alone: answering one costs nothing
  ignore     patterns of paths dropped from every answer before it is scored, as tests and generated files; a path a
             task names as required or optional stays

An arm is an [[arms]] entry of the harness configuration: its MCP servers, a setup command that runs once in each of
its checkouts, and a text appended to the system prompt. {root} in a server's command, arguments and environment, and
in the setup command, is the checkout. An arm with no server is the baseline. --arms picks arms by name; without it
every configured arm runs.

Each run is claude -p in the arm's checkout with user and project settings off, the arm's servers as the only MCP
servers, and the edit tools denied. Bash stays allowed, so a run can still write, and the runs of one task and arm
share a checkout: run ends with the files written in each checkout since its setup, and a checkout it lists gave its
later runs another tree. Whatever the machine enforces system-wide stays loaded; score prints what each run loaded.
The prompt keeps the agent inside its checkout, and --no-memory-writes adds that it writes to no memory or note store,
for a client that keeps one between runs. A run ends with its answer: the processes the agent left are stopped then.

run writes <out-dir>/trees/<task>/<arm>/ (the checkouts), <out-dir>/runs/<task>.<arm>.<n>.jsonl (the transcripts),
skips a run whose transcript already holds a result, and ends with score. score reads every transcript of the chosen
tasks and arms, and prints one TSV row per run (task, arm, run, coverage, found/required, extra files, tokens, seconds,
tool calls, calls of the arm's servers), one row per arm, the tasks every run of every arm covers fully, the finished
runs that named a path outside their checkout, and the environments the runs loaded, and writes
<out-dir>/scores.json. The file keeps the rows an earlier score wrote for the tasks and arms this one does not grade,
while their transcripts remain, and the report counts them by arm. A Read, Grep or Glob call counts by its path arguments, Glob's pattern among them and Grep's
not, a Bash call by the absolute and ~ paths its text holds, /dev/ aside: a command can leave the checkout without
naming a path, and a search pattern in a command that starts with / reads as one.
"""
import argparse
import collections
import ctypes
import fnmatch
import json
import os
import posixpath
import re
import shutil
import signal
import stat
import statistics
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import harnesscfg

ARM_KEYS = {"name", "setup", "instructions", "mcp"}
DENIED_TOOLS = "Edit Write NotebookEdit WebFetch WebSearch"
ANSWER_SCHEMA = {"type": "object", "required": ["files_to_modify"], "properties": {
    "files_to_modify": {"type": "array", "items": {"type": "object", "required": ["path"], "properties": {
        "path": {"type": "string"}, "symbols": {"type": "array", "items": {"type": "string"}},
        "why": {"type": "string"}}}},
    "files_to_create": {"type": "array", "items": {"type": "string"}},
    "notes": {"type": "string"}}}
PROMPT = """You are preparing to implement the change described below in this repository. Do not edit, create or \
delete any file, and do not write the implementation. The repository is complete in the working directory: read and \
search nothing outside it.

Investigate the repository until you know everything the change has to touch, then stop and report it: every existing \
file that must be modified (its path from the repository root, the symbols in it that change, and why), and every new \
file that must be created. Completeness matters: a file the change needs that is missing from your list counts against \
you, and so does a file that does not need to change.

"""
TOOL_PATHS = {"Read": ("file_path",), "Grep": ("path",), "Glob": ("path", "pattern")}
ROOTED = r"(?:[~/]|[A-Za-z]:[\\/])" if os.name == "nt" else "[~/]"
BASH_PATH = re.compile(rf"'({ROOTED}[^']*)'|\"({ROOTED}[^\"]*)\"|(?:^|(?<=[\s'\"=<>(;|&,{{]))"
                       rf"({ROOTED}[^\s'\"`;|&<>(),{{}}]*)")
NO_MEMORY_WRITES = """Write nothing to a memory, a note store or a knowledge base while you work: a later run of this \
task would read it.

"""


def arms(names):
    """The configured arms, or those named, each checked for unknown keys."""
    configured = harnesscfg.get("arms", default=[], required=False)
    for arm in configured:
        if "name" not in arm or arm.keys() - ARM_KEYS:
            harnesscfg.fail(f"{harnesscfg.config_path()}: an [[arms]] entry needs name and takes only "
                            f"{', '.join(sorted(ARM_KEYS))}; found {', '.join(sorted(arm)) or 'no key'}")
        if not re.fullmatch(r"[\w-]+", str(arm["name"])):
            harnesscfg.fail(f"{harnesscfg.config_path()}: an arm's name is letters, digits, _ and - only, since it "
                            f"names a directory; found {arm['name']!r}")
    by_name = {arm["name"]: arm for arm in configured}
    if len(by_name) < len(configured):
        harnesscfg.fail(f"{harnesscfg.config_path()} names an arm twice: "
                        f"{', '.join(arm['name'] for arm in configured)}")
    missing = [name for name in names or [] if name not in by_name]
    if missing or not configured:
        harnesscfg.fail(f"{harnesscfg.config_path()} names no arm {', '.join(missing) or '(any)'}: "
                        f"the arms are {', '.join(by_name) or 'none'}")
    return [by_name[name] for name in names] if names else configured


def rooted(value, root):
    """A configured value with {root} replaced by the checkout, through strings, lists and tables."""
    if isinstance(value, str):
        return value.replace("{root}", str(root))
    if isinstance(value, list):
        return [rooted(item, root) for item in value]
    if isinstance(value, dict):
        return {key: rooted(item, root) for key, item in value.items()}
    return value


def arm_servers(arm, root):
    """The arm's MCP servers rooted in the checkout, each one started by a command given KARTTA_UPDATE_CHECK=off
    unless the arm's own env sets it."""
    servers = rooted(arm.get("mcp", {}), root)
    for server in servers.values():
        if "command" in server:
            server["env"] = {"KARTTA_UPDATE_CHECK": "off", **server.get("env", {})}
    return servers


def load_suite(path):
    with open(path, encoding="utf-8") as handle:
        suite = json.load(handle)
    repo = harnesscfg.expand(suite["repo"])
    if subprocess.run(["git", "-C", str(repo), "rev-parse", "--git-dir"], capture_output=True).returncode:
        sys.exit(f"harness eval: {path} names the repository {repo}, which is not a git repository")
    for task in suite["tasks"]:
        if not task.get("required"):
            sys.exit(f"harness eval: task {task.get('id')!r} of {path} has no required file, so it has no score")
    return suite, repo


def parent_tree(repo, task, out_dir):
    """The files of the task's parent commit, checked out once for every arm to copy, through an index of its own."""
    tree = out_dir / "trees" / task["id"] / ".parent"
    if not tree.with_suffix(".ready").exists():
        tree.mkdir(parents=True, exist_ok=True)
        env = dict(os.environ, GIT_INDEX_FILE=str(tree.with_suffix(".index")))
        for step in (["read-tree", task["commit"] + "^"], ["checkout-index", "--all", "--force"]):
            if subprocess.run(["git", "-C", str(repo), "--work-tree", str(tree), *step], env=env).returncode:
                sys.exit(f"harness eval: git {step[0]} of the parent of {task['commit']} failed in {repo}")
        tree.with_suffix(".ready").touch()
    return tree


def checkout(repo, task, arm, out_dir):
    """The arm's checkout of the task's parent commit, made and set up once."""
    root = out_dir / "trees" / task["id"] / arm["name"]
    ready = root.with_suffix(".ready")
    if ready.exists():
        return root
    parent = parent_tree(repo, task, out_dir)
    if os.name == "nt":
        shutil.copytree(parent, root, symlinks=True)
    else:
        clone = ["cp", "-Rc"] if sys.platform == "darwin" else ["cp", "-R", "--reflink=auto"]
        subprocess.run([*clone, str(parent), str(root)], check=True)
    if arm.get("setup"):
        done = subprocess.run(rooted(arm["setup"], root), shell=True, cwd=root, capture_output=True, text=True,
                              stdin=subprocess.DEVNULL)
        if done.returncode:
            sys.exit(f"harness eval: the setup of arm {arm['name']} exited {done.returncode} in {root}:\n"
                     f"{(done.stdout + done.stderr)[-2000:]}")
    ready.touch()
    return root


def written_since_setup(root):
    ready = root.with_suffix(".ready").stat().st_mtime_ns
    held = ((path, path.lstat()) for path in root.rglob("*"))
    return [path.relative_to(root).as_posix() for path, status in held
            if stat.S_ISREG(status.st_mode) and status.st_mtime_ns > ready]


def transcript_path(out_dir, task, arm, run):
    return out_dir / "runs" / f"{task['id']}.{arm['name']}.{run}.jsonl"


def runs_made(out_dir, task, arm):
    """The numbers of the runs of a task and arm that left a transcript."""
    stem = f"{task['id']}.{arm['name']}."
    numbers = (path.name[len(stem):-len(".jsonl")] for path in (out_dir / "runs").glob("*.jsonl")
               if path.name.startswith(stem))
    return sorted(int(number) for number in numbers if number.isdigit())


def events(path):
    out = []
    for line in path.read_text(encoding="utf-8").splitlines() if path.exists() else []:
        try:
            out.append(json.loads(line))
        except ValueError:
            continue
    return out


def stop_call(agent):
    """A call that stops the agent and every process it started, those whose own parent has ended included."""
    if os.name != "nt":
        return lambda: os.killpg(agent.pid, signal.SIGTERM)
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.CreateJobObjectW.restype = ctypes.c_void_p
    kernel32.AssignProcessToJobObject.argtypes = ctypes.c_void_p, ctypes.c_void_p
    kernel32.TerminateJobObject.argtypes = ctypes.c_void_p, ctypes.c_uint
    kernel32.CloseHandle.argtypes = (ctypes.c_void_p,)
    job = kernel32.CreateJobObjectW(None, None)
    if not kernel32.AssignProcessToJobObject(job, int(agent._handle)):
        raise ctypes.WinError(ctypes.get_last_error())

    def stop():
        kernel32.TerminateJobObject(job, 1)
        kernel32.CloseHandle(job)
    return stop


def ask(task, arm, run, root, out_dir, options):
    path = transcript_path(out_dir, task, arm, run)
    if any(event.get("type") == "result" for event in events(path)):
        return
    servers = arm_servers(arm, root)
    prompt = PROMPT + (NO_MEMORY_WRITES if options.no_memory_writes else "") + task["statement"]
    command = ["claude", "-p", prompt, "--output-format", "stream-json", "--verbose",
               "--setting-sources", "", "--strict-mcp-config", "--mcp-config", json.dumps({"mcpServers": servers}),
               "--json-schema", json.dumps(ANSWER_SCHEMA), "--model", options.model, "--effort", options.effort,
               "--max-budget-usd", str(options.budget), "--disallowedTools", DENIED_TOOLS,
               "--allowedTools", " ".join(["Read", "Grep", "Glob", "Bash", "Agent", "ToolSearch",
                                           *(f"mcp__{name}" for name in servers)]),
               "--permission-prompts", "none", "--no-session-persistence"]
    if arm.get("instructions"):
        command += ["--append-system-prompt", harnesscfg.expand(arm["instructions"]).read_text(encoding="utf-8")]
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", encoding="utf-8") as transcript, path.with_suffix(".err").open("w") as errors:
        agent = subprocess.Popen(command, cwd=root, stdout=subprocess.PIPE, stderr=errors, stdin=subprocess.DEVNULL,
                                 encoding="utf-8", start_new_session=True)
        stop = stop_call(agent)
        for line in agent.stdout:
            transcript.write(line)
            if '"result"' in line and json.loads(line).get("type") == "result":
                break
        try:
            stop()
        except ProcessLookupError:
            pass
        agent.wait()


def named_path(path, root):
    """The absolute path that a path an agent wrote names from its checkout; on Windows its Bash writes C:/x as /c/x."""
    if os.name == "nt":
        path = re.sub(r"^/([A-Za-z])(?=/|$)", r"\1:/", path)
    return Path(os.path.normpath(root / os.path.expanduser(path)))


def answered_files(answer, root, known, ignore):
    """The files an answer says to modify, as repository paths: a path one known file ends with names that file."""
    out = []
    for entry in answer.get("files_to_modify", []):
        path = str(entry.get("path", ""))
        named = named_path(path, root)
        path = named.relative_to(root).as_posix() if root in named.parents else path
        if path not in known:
            ending = [each for each in known if each.endswith("/" + path)]
            path = ending[0] if len(ending) == 1 else path
        if path and path not in out and (path in known or not any(fnmatch.fnmatch(path, each) for each in ignore)):
            out.append(path)
    return out


def outside_path(call, root):
    """The first path a tool call names outside the checkout, or None."""
    given = call.get("input") or {}
    if call["name"] == "Bash":
        paths = [path for quoted in BASH_PATH.findall(str(given.get("command", ""))) for path in quoted
                 if path and not posixpath.normpath(path).startswith("/dev/")]
    else:
        paths = [given[key] for key in TOOL_PATHS.get(call["name"], ()) if isinstance(given.get(key), str)]
    for path in paths:
        target = named_path(path, root)
        if target != root and root not in target.parents:
            return path
    return None


def grade(task, arm, run, root, out_dir, ignore):
    """One run's row, or None when its transcript holds no result."""
    log = events(transcript_path(out_dir, task, arm, run))
    result = next((event for event in log if event.get("type") == "result"), None)
    if result is None:
        return None
    started = next((event for event in log if event.get("subtype") == "init"), {})
    own = set(arm.get("mcp", {}))
    calls = [block for event in log if event.get("type") == "assistant"
             for block in (event.get("message") or {}).get("content") or []
             if isinstance(block, dict) and block.get("type") == "tool_use"]
    required, optional = task["required"], task.get("optional", [])
    answer = result.get("structured_output") or {}
    files = answered_files(answer, root, required + optional, ignore)
    usage = (result.get("modelUsage") or {}).values()
    return {
        "task": task["id"], "arm": arm["name"], "run": run, "answered": bool(answer),
        "found": sum(path in files for path in required), "required": len(required),
        "missed": [path for path in required if path not in files],
        "extra": [path for path in files if path not in required and path not in optional],
        "seconds": (result.get("duration_ms") or 0) / 1000,
        "tokens": sum(each.get(key, 0) for each in usage for key in
                      ("inputTokens", "outputTokens", "cacheReadInputTokens", "cacheCreationInputTokens")),
        "calls": len(calls),
        "own_calls": sum(call["name"].startswith("mcp__") and call["name"].split("__")[1] in own for call in calls),
        "outside": [path for path in (outside_path(call, root) for call in calls) if path],
        "environment": {
            "client": started.get("claude_code_version"),
            "plugins": sorted(plugin.get("name", "") for plugin in started.get("plugins") or []),
            "other_servers": sorted(server.get("name", "") for server in started.get("mcp_servers") or []
                                    if server.get("name") not in own)},
    }


def kept_rows(out_dir, cells):
    """The rows of scores.json for the tasks and arms this command does not grade, while their transcripts remain."""
    path = out_dir / "scores.json"
    return [row for row in (json.loads(path.read_text(encoding="utf-8")) if path.exists() else [])
            if (row["task"], row["arm"]) not in cells
            and transcript_path(out_dir, {"id": row["task"]}, {"name": row["arm"]}, row["run"]).exists()]


def report(rows, out_dir, task_ids, arm_names, unfinished):
    by_task = {}
    for row in rows:
        by_task.setdefault(row["task"], []).append(row)
    saturated = [task for task in task_ids if task not in unfinished
                 and {row["arm"] for row in by_task.get(task, [])} == set(arm_names)
                 and all(row["found"] == row["required"] for row in by_task[task])]
    print("task\tarm\trun\tcoverage\tfound\textra\ttokens\tseconds\tcalls\town_calls")
    for row in rows:
        print("\t".join(str(value) for value in (
            row["task"], row["arm"], row["run"], f"{row['found'] / row['required']:.2f}",
            f"{row['found']}/{row['required']}", len(row["extra"]), row["tokens"],
            round(row["seconds"]), row["calls"], row["own_calls"])))
    print("\narm\truns\tunanswered\tmean coverage\tmean coverage, unsaturated tasks\tfull coverage\t"
          "runs that called the arm\tmedian tokens\tmedian seconds\tmedian calls\tmean extra")
    for arm in dict.fromkeys(row["arm"] for row in rows):
        of_arm = [row for row in rows if row["arm"] == arm]
        unsaturated = [row["found"] / row["required"] for row in of_arm if row["task"] not in saturated]
        print("\t".join(str(value) for value in (
            arm, len(of_arm), sum(not row["answered"] for row in of_arm),
            f"{statistics.mean(row['found'] / row['required'] for row in of_arm):.2f}",
            f"{statistics.mean(unsaturated):.2f}" if unsaturated else "-",
            sum(row["found"] == row["required"] for row in of_arm), sum(row["own_calls"] > 0 for row in of_arm),
            round(statistics.median(row["tokens"] for row in of_arm)),
            round(statistics.median(row["seconds"] for row in of_arm)),
            statistics.median(row["calls"] for row in of_arm),
            f"{statistics.mean(len(row['extra']) for row in of_arm):.1f}")))
    print(f"\ntasks every run of every arm covers fully: {len(saturated)} of {len(task_ids)}"
          + "".join(f"\n{task}" for task in saturated))
    outside = [row for row in rows if row["outside"]]
    print(f"\nruns that named a path outside their checkout, a Bash command by the paths its text holds: "
          f"{len(outside)} of {len(rows)}" + "".join(
              "\n" + "\t".join(str(value) for value in (row["task"], row["arm"], row["run"], len(row["outside"]),
                                                         *row["outside"][:5]))
              for row in outside))
    print("\nenvironments the runs loaded beside each arm's own servers:")
    loaded = {}
    for row in rows:
        loaded.setdefault(json.dumps(row["environment"], sort_keys=True), []).append(row)
    for environment, of_environment in loaded.items():
        print(f"{len(of_environment)} runs: {environment}")
    kept = kept_rows(out_dir, {(task, arm) for task in task_ids for arm in arm_names})
    if kept:
        by_arm = collections.Counter(row["arm"] for row in kept)
        print(f"\nscores.json keeps {len(kept)} rows an earlier score wrote for the tasks and arms this one did not "
              f"grade: {', '.join(f'{arm} {count}' for arm, count in by_arm.items())}")
    (out_dir / "scores.json").write_text(json.dumps(kept + rows, indent=1))


def main():
    parser = argparse.ArgumentParser(usage=__doc__)
    parser.add_argument("action", choices=("run", "score"))
    parser.add_argument("suite")
    parser.add_argument("out_dir", type=Path)
    parser.add_argument("--arms", type=lambda names: names.split(","))
    parser.add_argument("--only", type=lambda ids: ids.split(","))
    parser.add_argument("--runs", type=int, default=1)
    parser.add_argument("--model", default="sonnet")
    parser.add_argument("--effort", default="high")
    parser.add_argument("--parallel", type=int, default=4)
    parser.add_argument("--budget", type=float, default=4.0)
    parser.add_argument("--no-memory-writes", action="store_true")
    options = parser.parse_args()
    suite, repo = load_suite(options.suite)
    out_dir = options.out_dir.resolve()
    tasks = [task for task in suite["tasks"] if not options.only or task["id"] in options.only]
    chosen = arms(options.arms)
    cells = [(task, arm, out_dir / "trees" / task["id"] / arm["name"]) for task in tasks for arm in chosen]
    if options.action == "run":
        for task, arm, _ in cells:
            checkout(repo, task, arm, out_dir)
        jobs = [(task, arm, run, root) for task, arm, root in cells for run in range(1, options.runs + 1)]
        with ThreadPoolExecutor(options.parallel) as pool:
            list(pool.map(lambda job: ask(*job, out_dir, options), jobs))
    graded = [(task["id"], grade(task, arm, run, root, out_dir, suite.get("ignore", [])))
              for task, arm, root in cells for run in runs_made(out_dir, task, arm)]
    rows = [row for _, row in graded if row]
    if not rows:
        sys.exit(f"harness eval: {out_dir} holds no finished run of these tasks and arms")
    report(rows, out_dir, [task["id"] for task in tasks], [arm["name"] for arm in chosen],
           {task for task, row in graded if row is None})
    if options.action == "run":
        print("\nfiles written in a checkout since its setup:")
        for task, arm, root in cells:
            files = written_since_setup(root)
            if files:
                print(f"{task['id']}\t{arm['name']}\t{len(files)}\t{' '.join(files[:5])}")


if __name__ == "__main__":
    main()
