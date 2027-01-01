#!/usr/bin/env -S python3 -I
"""Parity harness for kartta clean-up work: drives kartta-mcp over stdio, so it survives renames of the Rust API.

answers  run a fixed query plan derived from the tree's own answers and write one JSON line per call
compare  diff two answers files, by tool, tracing queries one side could not ask to the answer they came from
perf     alternate two binaries building each tree, cold or warm, the first side flipping each round: build seconds,
         peak footprint, resident memory after the build
rev      build a revision's release kartta-mcp in a detached worktree and print the binary's path
pair     rev, answers and compare for a base and a tip over several trees
call     index a tree and print the answers to a few calls, optionally repeated, to chase a difference by hand
tools    list each MCP tool of a binary with its parameters, as `call` takes them
diffcall ask two binaries on one tree one call, or each call two answers files differ in (--from), and list the
         record lines only one answer holds, by tag and kind, or print the diff of the whole answers of the compact set

Each server's own tools/list decides how it is spoken to (Dialect): one that lists index_root (kartta #170 on) gets
index_repo sent as index_root and the indexed root on every other call, one that lists index_repo gets index_root sent
as index_repo and a root equal to the indexed one dropped. A plan, a call and an answers file therefore read the same
against a binary on either side of that change.

Run it through the harness router, `harness parity <command> ...`. Everything it writes lives under the configured
cache directory or at the paths it is given.
"""

import argparse
import collections
import ctypes
import difflib
import hashlib
import json
import os
import re
import shutil
import signal
import statistics
import subprocess
import sys
import sysconfig
import tempfile
import threading
import time
import traceback
from pathlib import Path

import harnesscfg
import languages
from system import locked


# Bumped whenever the plan asks something new, so compare warns when it lines up two different plans.
PLAN_VERSION = 9

# Paths no tree holds: absolute, with a drive, with a backslash, one that climbs out of the root, and a well-formed
# relative one.
FOREIGN_PATHS = ["/etc/hosts", "C:/kartta-parity", "kartta-parity\\probe.rs", "../kartta-parity",
                 "kartta-parity/missing.rs"]
# constraint: in two parts, so that a search of this repository does not find the name here
MISSING_NAME = "kartta_parity" + "_missing"

CALLABLE = {"function", "method", "macro"}
TYPES = {"class", "struct", "interface", "trait", "defined-type", "enum", "type-alias"}
# The kinds find_implementations resolves; an enum or an alias only ever answers "did you mean".
CONTRACTS = {"class", "struct", "interface", "trait"}
DATA = {"field", "variable", "constant", "enum-variant"}

PERF_COUNT_SECONDS = 10
PERF_FIELDS = ("init_ms", "instr_g", "secs", "peak_mib", "rss_mib", "maxrss_mib")

IDENTIFIER = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")
ATTR = re.compile(r'([a-z_]+)="((?:[^"\\]|\\.)*)"')
ESCAPE = re.compile(r"\\(u\{[0-9a-fA-F]+\}|.)")
SIMPLE_ESCAPES = {"n": "\n", "t": "\t", "r": "\r", "0": "\0"}


def log(message):
    print(message, file=sys.stderr, flush=True)


# --- the server -------------------------------------------------------------------------------------------------------


def server_env(cache_dir=None, threads=None, grep_index=None, tools="explicit"):
    """The caller's environment less every KARTTA_ variable, with the tool set `tools`, the watch and the check for a
    newer release off, the content cache and the grep index off unless given (a server told nothing
    defaults both on), and, when given, a content cache, a thread count and a grep content index, a file or mmap one
    kept under the harness's own directory."""
    env = {name: value for name, value in os.environ.items() if not name.startswith("KARTTA_")}
    env["KARTTA_TOOLS"] = tools
    env["KARTTA_CACHE_DIR"] = ""
    env["KARTTA_GREP_INDEX"] = ""
    env["KARTTA_WATCH"] = "off"
    env["KARTTA_UPDATE_CHECK"] = "off"
    if cache_dir is not None:
        env["KARTTA_CACHE_DIR"] = str(cache_dir)
    if threads is not None:
        env["KARTTA_THREADS"] = str(threads)
    if grep_index is not None:
        env["KARTTA_GREP_INDEX"] = grep_index
        grep_index_dir = harnesscfg.cache("grep-index")
        env["KARTTA_GREP_INDEX_DIR"] = str(grep_index_dir)
        grep_index_dir.mkdir(parents=True, exist_ok=True)
    return env


class Dialect:
    """How one server names its index tool and its root, read from the server's own tools/list.

    A server from kartta #170 on lists index_root, and every tool of it but index_stats takes a required root; an
    index_stats without one lists every root held. A server before it lists index_repo, holds one index and takes no
    root but index_repo's. A server of the compact set lists neither: its glob builds the index of the root it names and
    waits for it, and every tool takes a root. adapt() turns a call written for either into the call this server takes,
    so the plan, a script and the keys of an answers file stay in one vocabulary whatever the binary."""

    def __init__(self, schemas):
        self.schemas = schemas
        self.index_tool = next((tool for tool in ("index_root", "index_repo") if tool in schemas), "glob")
        self.rooted = self.index_tool != "index_repo"
        self.root = None

    @classmethod
    def listed(cls, result):
        """The dialect of a server from its tools/list result."""
        return cls({tool["name"]: tool.get("inputSchema") or {} for tool in (result or {}).get("tools", [])})

    def adapt(self, tool, arguments):
        """The tool and arguments to send: the index call under this server's name, whose root becomes the one the
        other calls name; on a rooted server that root added to a call that takes one and names none, on a server
        without roots a root equal to it dropped. A root other than the indexed one is sent as written, so the server
        answers what it does with it."""
        if tool in ("index_repo", "index_root"):
            self.root = arguments.get("root", self.root)
            return self.index_tool, {"pattern": ".", **arguments} if self.index_tool == "glob" else arguments
        takes = self.schemas.get(tool, {}).get("properties") or {}
        if self.rooted:
            if self.root is not None and "root" not in arguments and "root" in takes:
                return tool, {"root": self.root, **arguments}
        elif "root" in arguments and "root" not in takes and arguments["root"] == self.root:
            return tool, {name: value for name, value in arguments.items() if name != "root"}
        return tool, arguments

    def params(self, tool, arguments):
        """The tools/call params of one call as adapt() turns it, for a script that speaks JSON-RPC itself."""
        tool, arguments = self.adapt(tool, arguments)
        return {"name": tool, "arguments": arguments}


class Server:
    """One kartta-mcp process spoken to over stdio; stderr goes to an anonymous file so a chatty server never blocks.

    It reads tools/list once after initialize, and call() sends each call through that Dialect."""

    def __init__(self, command, env):
        self.stderr = tempfile.TemporaryFile()
        launched = time.monotonic()
        self.proc = subprocess.Popen(
            command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.stderr, env=env
        )
        self.next_id = 1
        self.request("initialize", {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "kartta-parity", "version": str(PLAN_VERSION)},
        })
        self.init_secs = time.monotonic() - launched
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        listed, error = self.request("tools/list", {})
        if error is not None:
            raise RuntimeError(f"tools/list failed: {json.dumps(error)}\n" + self.stderr_text()[-4000:])
        self.dialect = Dialect.listed(listed)

    def send(self, message):
        self.proc.stdin.write((json.dumps(message) + "\n").encode())
        self.proc.stdin.flush()

    def stderr_text(self):
        self.stderr.seek(0)
        return self.stderr.read().decode(errors="replace")

    def request(self, method, params):
        """The result of one request, or None and the JSON-RPC error."""
        ident = self.next_id
        self.next_id += 1
        self.send({"jsonrpc": "2.0", "id": ident, "method": method, "params": params})
        while True:
            line = self.proc.stdout.readline()
            if not line:
                raise RuntimeError("server closed stdout:\n" + self.stderr_text()[-4000:])
            message = json.loads(line)
            if message.get("id") == ident:
                if "error" in message:
                    return None, message["error"]
                return message["result"], None

    def call(self, tool, arguments):
        """The answer text of one tool call and whether it is an error."""
        tool, arguments = self.dialect.adapt(tool, arguments)
        result, error = self.request("tools/call", {"name": tool, "arguments": arguments})
        if error is not None:
            return "JSON-RPC error: " + json.dumps(error, sort_keys=True), True
        text = "\n".join(part.get("text", "") for part in result.get("content", []))
        return text, bool(result.get("isError"))

    def close(self):
        self.proc.stdin.close()
        self.proc.wait(timeout=600)
        return self.stderr_text()


BUILDING = re.compile(r'status="building"|: building, ')
BUILD_FAILED = re.compile(r'status="failed"|: (?:failed|cannot be indexed): ')


def wait_built(ask, answer, failed, pause=1.0):
    """The index call's answer once the index is held, and whether it failed. A build past the index tool's 30 s wait
    answers status="building" (unit-1033 on), and one past the compact set's 15 minutes says so in a plain line, so this
    asks index_stats every `pause` seconds until no root it lists says so; a build that failed is a failure, which the
    compact set answers as no error. `ask(tool, arguments)` returns (text, failed), as
    Server.call does."""
    while not failed and BUILDING.search(answer):
        time.sleep(pause)
        answer, failed = ask("index_stats", {})
    return answer, failed or bool(BUILD_FAILED.search(answer))


# --- reading answers --------------------------------------------------------------------------------------------------


def unescape(value):
    """An attribute value as the server wrote it, Rust's Debug escaping undone."""

    def one(match):
        code = match.group(1)
        if code.startswith("u{"):
            return chr(int(code[2:-1], 16))
        return SIMPLE_ESCAPES.get(code, code)

    return ESCAPE.sub(one, value)


def records(text, tag):
    """The attributes of every `<tag .../>` or `<tag ...>` line of an answer."""
    opening = "<" + tag + " "
    for line in text.splitlines():
        stripped = line.lstrip()
        if stripped.startswith(opening):
            yield {key: unescape(value) for key, value in ATTR.findall(stripped)}


def rank(*parts):
    """A stable pseudo-random rank: the sample it orders moves by one when one candidate comes or goes."""
    return int(hashlib.sha1("\0".join(parts).encode()).hexdigest()[:15], 16)


def key_of(tool, args):
    return tool + " " + json.dumps(args, sort_keys=True, ensure_ascii=False)


# --- answers ----------------------------------------------------------------------------------------------------------


class Plan:
    """Asks each distinct call once, in plan order, and writes one JSON line per call. `picks` is the server whose
    answers the plan picks its files and symbols from: `server` itself, or, for a compact run, one of the explicit
    set."""

    def __init__(self, server, out, picks=None):
        self.server = server
        self.picks = picks or server
        self.compact = self.picks is not server
        self.out = out
        self.answers = {}
        self.seq = 0
        self.per_tool = collections.defaultdict(lambda: [0, 0.0])

    def ask(self, tool, args, parents=(), unkeyed=None):
        """`unkeyed` arguments reach the server and stay out of the key, so a binary that takes them and one that does
        not ask the same call."""
        key = key_of(tool, args)
        if key in self.answers:
            return key, self.answers[key]
        started = time.monotonic()
        text, error = self.server.call(tool, {**args, **(unkeyed or {})})
        elapsed = time.monotonic() - started
        self.seq += 1
        record = {
            "seq": self.seq, "key": key, "tool": tool, "args": args, "parents": sorted(set(parents)),
            "error": error, "ms": round(elapsed * 1000, 1), "text": text,
        }
        if unkeyed:
            record["unkeyed"] = unkeyed
        self.out.write(json.dumps(record, ensure_ascii=False) + "\n")
        self.answers[key] = text
        self.per_tool[tool][0] += 1
        self.per_tool[tool][1] += elapsed
        return key, text

    def pick(self, tool, args, parents, compact, unkeyed=None):
        """The explicit answer the plan picks from, and the key of the call it stands for in the file. A compact run
        leaves that answer out of the file and asks `compact`, the tool and arguments of the compact call nearest to
        it, so a call one side alone could ask still traces to an answer that differs."""
        if not self.compact:
            return self.ask(tool, args, parents, unkeyed)
        key, _ = self.ask(*compact, parents)
        text, error = self.picks.call(tool, {**args, **(unkeyed or {})})
        if error:
            raise SystemExit(f"the plan cannot pick from {key_of(tool, args)}: {text[:500]}")
        return key, text


def glob_paths(text, family):
    return [line for line in text.splitlines()
            if languages.claimed(line, family) and not line.startswith(("(", '"'))]


def outline_symbols(family, path, key, text):
    """The symbols of one outline; `body_local` marks one whose `in=` holder, listed before it, is a callable."""
    found, kinds = [], {}
    for attrs in records(text, "symbol"):
        kind = attrs.get("kind", "")
        start, _, end = attrs.get("lines", "0-0").partition("-")
        name = attrs.get("name", "")
        if not name:
            continue
        query = attrs.get("qn", name)
        found.append({
            "family": family, "file": path, "name": name, "query": query, "kind": kind,
            "start": int(start), "end": int(end or start), "parent": key,
            "body_local": kinds.get(attrs.get("in")) in CALLABLE,
        })
        kinds[query] = kind
    return found


def sample(candidates, kinds, count):
    """The `count` lowest-ranked candidates of `kinds`, one per query name."""
    chosen, seen = [], set()
    ordered = sorted(
        (symbol for symbol in candidates if symbol["kind"] in kinds),
        key=lambda symbol: rank(symbol["file"], symbol["query"], symbol["kind"], str(symbol["start"])),
    )
    for symbol in ordered:
        if len(chosen) >= count:
            break
        if symbol["query"] in seen:
            continue
        seen.add(symbol["query"])
        chosen.append(symbol)
    return chosen


def parent_dir(path):
    return path.rpartition("/")[0]


def synthetic_diff(symbols):
    """A unified diff touching one line in the middle of each symbol, files and hunks in order: every other hunk
    rewrites its line, the rest only delete it, which covers the lines either side."""
    by_file = collections.defaultdict(set)
    for symbol in symbols:
        by_file[symbol["file"]].add(symbol["start"] + (symbol["end"] - symbol["start"]) // 2)
    parts, hunks = [], 0
    for path in sorted(by_file):
        parts += [f"diff --git a/{path} b/{path}", f"--- a/{path}", f"+++ b/{path}"]
        for line in sorted(by_file[path]):
            if hunks % 2 == 0:
                parts += [f"@@ -{line},1 +{line},1 @@", "-kartta-parity old line", "+kartta-parity new line"]
            else:
                parts += [f"@@ -{line},1 +{line - 1},0 @@", "-kartta-parity deleted line"]
            hunks += 1
    return "\n".join(parts) + "\n"


def farthest_caller(text):
    """The name of the farthest caller an answer of find_callers lists, the last one among equals."""
    best, best_hops = None, 0
    for attrs in records(text, "ref"):
        hops = int(attrs.get("hops", "0") or 0)
        if hops >= best_hops and attrs.get("name"):
            best, best_hops = attrs.get("qn", attrs["name"]), hops
    return best


def mixed_batches(callables, types, data):
    """The distinct sampled symbols, kinds mixed, in batches of 10."""
    mixed = [symbol for triple in zip(callables, types + data + callables, data + types + callables)
             for symbol in triple]
    mixed = list({symbol["query"]: symbol for symbol in mixed}.values())
    return [mixed[at:at + 10] for at in range(0, len(mixed), 10)]


def ask_symbols(plan, family, callables, types, data):
    """The symbol tools, over one family's sampled symbols."""
    languages = [family]
    for symbol in callables + types + data:
        plan.ask("find_symbols", {"query": symbol["name"]}, [symbol["parent"]])
        if rank("symbols", symbol["query"]) % 2 == 0:
            plan.ask("find_symbols", {"query": symbol["query"], "languages": languages, "limit": 5}, [symbol["parent"]])
    for symbol in callables:
        name, parents = symbol["query"], [symbol["parent"]]
        callers_key, callers = plan.ask("find_callers", {"name": name, "languages": languages}, parents)
        variant = [
            {"name": name, "languages": languages, "hops": 1, "min_confidence": "certain"},
            {"name": name, "languages": languages, "role": "consumer", "min_confidence": "likely"},
            {"name": name, "hops": 2},
            {"name": symbol["name"], "languages": languages, "role": "test"},
        ][rank("callers", name) % 4]
        plan.ask("find_callers", variant, parents)
        plan.ask("find_callees", {"name": name, "languages": languages}, parents)
        variant = [
            {"name": name, "languages": languages, "hops": 2},
            {"name": name, "languages": languages, "min_confidence": "certain"},
            {"name": symbol["name"]},
        ][rank("callees", name) % 3]
        plan.ask("find_callees", variant, parents)
        plan.ask("find_references", {"name": name, "languages": languages}, parents)
        if rank("references", name) % 3 == 0:
            plan.ask("find_references", {"name": name, "languages": languages, "min_confidence": "likely"}, parents)
        if rank("implementations", name) % 4 == 0:
            plan.ask("find_implementations", {"name": name, "languages": languages}, parents)
        plan.ask("impact_of_edit", {"file": symbol["file"], "start_line": symbol["start"], "end_line": symbol["end"]},
                 parents)
        if rank("edit", name) % 3 == 1:
            plan.ask("impact_of_edit", {"file": symbol["file"], "start_line": symbol["start"],
                                        "end_line": symbol["start"]}, parents)
        start = farthest_caller(callers)
        if start is not None and start != name:
            plan.ask("find_call_path", {"from": start, "to": name, "languages": languages}, [callers_key])
    for first, second in zip(callables[0::2], callables[1::2]):
        args = {"from": first["query"], "to": second["query"], "languages": languages}
        if rank(first["query"]) % 3 == 0:
            args["min_confidence"] = "likely"
        plan.ask("find_call_path", args, [first["parent"], second["parent"]])
    for symbol in types:
        name, parents = symbol["query"], [symbol["parent"]]
        if symbol["kind"] in CONTRACTS:
            plan.ask("find_implementations", {"name": name}, parents)
            if rank("implementations", name) % 2 == 0:
                plan.ask("find_implementations", {"name": symbol["name"], "languages": languages}, parents)
        plan.ask("find_references", {"name": name, "languages": languages}, parents)
        plan.ask("find_references", {"name": name, "languages": languages, "access": "read"}, parents)
        plan.ask("find_references", {"name": name, "languages": languages, "access": "type"}, parents)
    for symbol in data:
        name, parents = symbol["query"], [symbol["parent"]]
        plan.ask("find_references", {"name": name, "languages": languages}, parents)
        plan.ask("find_references", {"name": name, "languages": languages, "access": "read"}, parents)
        plan.ask("find_references", {"name": name, "languages": languages, "access": "write"}, parents)
        plan.ask("find_callers", {"name": name, "languages": languages, "hops": 1}, parents)
    for number, batch in enumerate(mixed_batches(callables, types, data)):
        args = {"names": [symbol["query"] for symbol in batch], "from": batch[0]["file"]}
        if number % 3 == 2:
            args = {"names": [symbol["name"] for symbol in batch], "languages": languages, "limit": 5}
        plan.ask("read_definitions", args, [symbol["parent"] for symbol in batch])
    for at in range(0, len(callables), 5):
        group = callables[at:at + 5]
        parents = [symbol["parent"] for symbol in group]
        plan.ask("impact_of_change", {"diff": synthetic_diff(group)}, parents)
        regions = [{"file": symbol["file"], "start_line": symbol["start"], "end_line": symbol["end"]}
                   for symbol in group]
        plan.ask("impact_of_change", {"regions": regions, "limit": 5}, parents)


def ask_files(plan, family, files, glob_key, outlined, callables, count):
    """The file tools, over one family's files and the directories of its sampled symbols."""
    extensions = languages.globs(family)
    for path in sorted(outlined, key=lambda path: rank("importers", path))[:count]:
        plan.ask("find_importers", {"file": path}, [glob_key])
    directories = sorted({parent_dir(symbol["file"]) for symbol in callables} - {""}, key=lambda d: rank("dir", d))
    by_dir = {}
    for symbol in callables:
        by_dir.setdefault(parent_dir(symbol["file"]), symbol["parent"])
    plan.ask("find_unused", {"languages": [family], "limit": 30}, [glob_key])
    for directory in directories[:2]:
        plan.ask("find_unused", {"languages": [family], "path_prefix": directory + "/"}, [by_dir[directory]])
    if callables:
        symbol = callables[0]
        plan.ask("find_unused", {"path_prefix": symbol["file"], "limit": 5}, [symbol["parent"]])
    for path in sorted(files, key=lambda path: rank("find", path))[:max(2, count // 2)]:
        stem = path.rpartition("/")[2].partition(".")[0] or path.rpartition("/")[2]
        plan.ask("find_files", {"pattern": stem, "max_results": 20}, [glob_key])
        if rank("find", "pattern", path) % 2 == 0 and parent_dir(path):
            pattern = parent_dir(path).rpartition("/")[2] + " " + stem
            plan.ask("find_files", {"pattern": pattern, "includes": extensions, "max_results": 10}, [glob_key])
        else:
            plan.ask("find_files", {"pattern": stem[:4], "excludes": ["**/test*/**"], "max_results": 30}, [glob_key])
    words = [symbol for symbol in callables if IDENTIFIER.match(symbol["name"])]
    for index, symbol in enumerate(words[:max(2, count // 2)]):
        pattern, parents = r"\b" + symbol["name"] + r"\b", [symbol["parent"]]
        directory = parent_dir(symbol["file"])
        includes = [directory + "/**"] if directory else extensions
        plan.ask("grep", {"patterns": [pattern], "includes": includes, "context_lines": 1}, parents)
        if index < 2:
            plan.ask("grep", {"patterns": [pattern], "max_results": 20}, parents)
            plan.ask("grep", {"patterns": [pattern], "includes": includes, "context_lines": 50}, parents)
    if len(words) >= 2:
        plan.ask("grep", {"patterns": [words[0]["name"], words[1]["name"]], "case_insensitive": True,
                          "includes": extensions, "max_results": 50}, [words[0]["parent"], words[1]["parent"]])
    for index, directory in enumerate(directories[:3]):
        args = [{"path": directory}, {"path": directory, "max_depth": 2, "excludes": [], "skip_dotfiles": True},
                {"path": directory, "max_entries": 20}][index]
        plan.ask("list_dir", args, [by_dir[directory]])


def ask_foreign_paths(plan, parent):
    """Each path-taking tool on each of FOREIGN_PATHS, so `compare` shows a refusal that starts or stops firing. The
    plan asks these last, since a `refresh` that a binary accepts could move every answer after it."""
    for path in FOREIGN_PATHS:
        plan.ask("file_outline", {"file": path}, [parent])
        plan.ask("find_importers", {"file": path}, [parent])
        plan.ask("impact_of_edit", {"file": path, "start_line": 1, "end_line": 1}, [parent])
        plan.ask("impact_of_change", {"regions": [{"file": path}]}, [parent])
        plan.ask("list_dir", {"path": path}, [parent])
        plan.ask("find_unused", {"path_prefix": path}, [parent])
        plan.ask("read_definitions", {"names": ["main"], "from": path}, [parent])
        for tool in ("find_callers", "find_callees", "find_references", "find_implementations"):
            plan.ask(tool, {"name": "main", "path_prefix": path}, [parent])
        plan.ask("find_call_path", {"from": "main", "to": "main", "from_path_prefix": path}, [parent])
        plan.ask("refresh", {"paths": [path]}, [parent])


def ask_compact(plan, family, glob_key, outlined, callables, types, data, count):
    """The compact tools, over one family's outlined files and sampled symbols."""
    def pinned(symbol):
        return f"{symbol['query']}@{symbol['file']}:{symbol['start']}"

    for symbol in callables:
        name, parents = symbol["query"], [symbol["parent"]]
        callers_key, callers = plan.pick("find_callers", {"name": name, "languages": [family]}, parents,
                                         ("find_usages", {"of": name, "language": family}))
        start = farthest_caller(callers)
        if start is not None and start != name:
            plan.ask("find_call_path", {"from": start, "to": pinned(symbol), "language": family}, [callers_key])
    for first, second in zip(callables[0::2], callables[1::2]):
        plan.ask("find_call_path", {"from": pinned(first), "to": pinned(second)}, [first["parent"], second["parent"]])
    for symbol in callables + types + data:
        parents = [symbol["parent"]]
        plan.ask("find_usages", {"of": symbol["query"], "language": family}, parents)
        variant = [{"exact": True}, {"depth": 2}, {"depth": 3, "exact": True}][rank("usages", symbol["query"]) % 3]
        plan.ask("find_usages", {"of": pinned(symbol), **variant}, parents)
    for symbol in callables + types:
        plan.ask("find_usages", {"of": f"{symbol['file']}:{symbol['start']}-{symbol['end']}"}, [symbol["parent"]])
    for batch in mixed_batches(callables, types, data):
        names, parents = [symbol["query"] for symbol in batch], [symbol["parent"] for symbol in batch]
        plan.ask("find_usages", {"of": names, "language": family}, parents)
        plan.ask("read_definitions", {"names": names, "language": family}, parents)
        plan.ask("read_definitions", {"names": pinned(batch[0])}, parents[:1])
    for path in sorted(outlined, key=lambda path: rank("importers", path))[:count]:
        plan.ask("find_usages", {"of": path}, [glob_key])
    words = [symbol for symbol in callables if IDENTIFIER.match(symbol["name"])]
    for index, symbol in enumerate(words[:max(2, count // 2)]):
        pattern, parents = r"\b" + symbol["name"] + r"\b", [symbol["parent"]]
        directory, _, file_name = symbol["file"].rpartition("/")
        plan.ask("grep", {"pattern": pattern, "path": directory or ".", "context": 1}, parents)
        if index < 2:
            plan.ask("grep", {"pattern": pattern}, parents)
        plan.ask("glob", {"pattern": [file_name, (directory or ".") + "/"]}, parents)
    if len(words) >= 2:
        plan.ask("grep", {"pattern": [words[0]["name"], words[1]["name"]], "output_mode": "files_with_matches"},
                 [words[0]["parent"], words[1]["parent"]])


def ask_compact_misses(plan, parent):
    """Each compact tool that takes a name or a pattern, on one no tree holds."""
    plan.ask("find_usages", {"of": MISSING_NAME}, [parent])
    plan.ask("read_definitions", {"names": MISSING_NAME}, [parent])
    plan.ask("find_call_path", {"from": MISSING_NAME, "to": MISSING_NAME}, [parent])
    plan.ask("grep", {"pattern": MISSING_NAME}, [parent])
    plan.ask("glob", {"pattern": MISSING_NAME}, [parent])


def ask_below(plan, root, below, parent):
    """`--below`: an index of a directory below the tree's top, last, so the plan's own answers come first. It shows a
    change to how a root below its repository's top is read (its repository, its ignore files), which the plan, built
    at the top, never asks. A server with roots holds both and answers each call from the root named last; one
    without replaces its index."""
    sub = str(Path(root, below).resolve())
    if not sub.startswith(root + os.sep) or not Path(sub).is_dir():
        raise SystemExit(f"--below {below}: not a directory below {root}")
    if plan.compact:
        key, _ = plan.ask("glob", {"root": sub, "pattern": ["**", "./"]}, [parent])
        plan.ask("index_stats", {"root": sub}, [key])
        return
    key, text = plan.ask("index_repo", {"root": sub}, [parent])
    log(f"index_repo of {below}: {text.splitlines()[0][:200] if text else ''}")
    # Each call names the root, so its key differs from the plan's own call at the top, which the plan asked already;
    # the dialect drops it again for a server without roots.
    plan.ask("index_stats", {"root": sub}, [key])
    plan.ask("index_stats", {"root": sub, "coverage": True}, [key])
    plan.ask("glob_files", {"root": sub, "globs": ["**"], "max_results": 50}, [key])
    plan.ask("list_dir", {"root": sub, "path": ".", "max_depth": 2, "max_entries": 200}, [key])


def answers(args):
    root = str(Path(args.tree).resolve())
    out_path = Path(args.out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.unlink(missing_ok=True)
    partial = out_path.with_name(out_path.name + ".partial")
    started = time.monotonic()
    server = picks = Server([args.binary], server_env(args.cache_dir, args.threads, args.grep_index, args.tools))
    if args.tools == "compact":
        picks = Server([args.binary], server_env(args.cache_dir, args.threads))
    servers = list(dict.fromkeys((server, picks)))
    with partial.open("w", encoding="utf-8") as out:
        meta = {"binary": args.binary, "tree": root, "stride": args.stride, "sample": args.sample,
                "threads": args.threads, "grep_index": args.grep_index, "cache_dir": args.cache_dir,
                "plan": PLAN_VERSION, "tools": args.tools, "index_tool": server.dialect.index_tool, "below": args.below,
                "started": time.strftime("%Y-%m-%dT%H:%M:%S")}
        out.write(json.dumps({"meta": meta}) + "\n")
        plan = Plan(server, out, picks)
        # A build past index_repo's 30 s wait answers status="building" (unit-1033 on): wait for the index, then ask the
        # repeat, which answers the held index on both sides.
        for held in servers:
            waited, failed = wait_built(held.call, *held.call("index_repo", {"root": root}))
            if failed:
                # Every later call would answer the same refusal on both sides, which compare reads as IDENTICAL.
                for opened in servers:
                    opened.close()
                raise SystemExit(f"{held.dialect.index_tool} of {root} failed, so no plan runs: {waited[:500]}")
        index_key, index = plan.pick("index_repo", {"root": root}, (), ("glob", {"pattern": "."}))
        build = time.monotonic() - started
        log(f"index_repo {build:.1f}s: {index.splitlines()[0][:200]}")
        plan.ask("index_stats", {}, [index_key])
        coverage_key, coverage = plan.pick("index_stats", {"coverage": True}, [index_key], ("index_stats", {}))
        families = sorted(attrs["name"] for attrs in records(coverage, "language"))
        # The sample is drawn from whole outlines: a binary whose file_outline takes a limit gets one past any file,
        # so a capped binary samples the symbols an uncapped one does.
        whole = ({"limit": 1_000_000} if "limit" in tool_schemas(picks).get("file_outline", {}).get("properties", {})
                 else None)
        unknown = [family for family in families if family not in languages.FAMILIES]
        if unknown:
            log(f"no files known for {unknown}: those families are skipped - add them to harness/lib/languages.py")
        if plan.compact:
            plan.ask("glob", {"pattern": ["**", "**/*.md", "*/"]}, [index_key])
        else:
            plan.ask("glob_files", {"globs": ["**"], "max_results": 50}, [index_key])
            plan.ask("glob_files", {"globs": ["**/*.md", "**/*.txt"], "excludes": ["**/doc*/**"], "max_results": 100},
                     [index_key])
            plan.ask("list_dir", {}, [index_key])
            plan.ask("list_dir", {"path": ".", "max_depth": 2, "max_entries": 200}, [index_key])
        firsts = []
        for family in families:
            if family in unknown:
                continue
            phase = time.monotonic()
            globs = languages.globs(family)
            # The sample is drawn from the whole family: `max_results` 0 lists every match on a binary with a default
            # cap and on one without.
            glob_key, listing = plan.pick("glob_files", {"globs": globs}, [coverage_key],
                                          ("glob", {"pattern": globs}), {"max_results": 0})
            files = glob_paths(listing, family)
            candidates, outlined = [], files[::args.stride]
            for path in outlined:
                key, text = plan.pick("file_outline", {"file": path}, [glob_key],
                                      ("read_definitions", {"names": path}), whole)
                candidates += outline_symbols(family, path, key, text)
            if outlined and not plan.compact:
                plan.ask("file_outline", {"file": "./" + outlined[0]}, [glob_key])
            callables = sample(candidates, CALLABLE, args.sample)
            types = sample(candidates, TYPES, max(1, args.sample // 2))
            data = sample(candidates, DATA, max(1, args.sample // 2))
            count = max(2, args.sample // 2)
            if plan.compact:
                ask_compact(plan, family, glob_key, outlined, callables, types, data, count)
                log(f"{family}: {len(files)} files, {len(outlined)} outlined, {len(candidates)} symbols, sampled "
                    f"{len(callables)} callables {len(types)} types {len(data)} data, "
                    f"{time.monotonic() - phase:.1f}s")
                continue
            ask_symbols(plan, family, callables, types, data)
            sampled = {symbol["query"] for symbol in callables}
            body_local = sample([symbol for symbol in candidates if symbol["body_local"]
                                 and symbol["query"] not in sampled], CALLABLE, max(1, args.sample // 10))
            for symbol in body_local:
                plan.ask("find_callers", {"name": symbol["query"], "languages": [family]}, [symbol["parent"]])
            ask_files(plan, family, files, glob_key, outlined, callables, count)
            firsts += callables[:1]
            log(f"{family}: {len(files)} files, {len(outlined)} outlined, {len(candidates)} symbols, sampled "
                f"{len(callables)} callables {len(types)} types {len(data)} data {len(body_local)} body-local, "
                f"{time.monotonic() - phase:.1f}s")
        if len(firsts) >= 2:
            plan.ask("impact_of_change", {"diff": synthetic_diff(firsts)}, [symbol["parent"] for symbol in firsts])
        if plan.compact:
            ask_compact_misses(plan, index_key)
        else:
            ask_foreign_paths(plan, index_key)
        if args.below:
            ask_below(plan, root, args.below, index_key)
        summary = {tool: {"calls": calls, "secs": round(secs, 2)}
                   for tool, (calls, secs) in sorted(plan.per_tool.items())}
        total = time.monotonic() - started
        out.write(json.dumps({"summary": {"calls": plan.seq, "secs": round(total, 1), "tools": summary}}) + "\n")
    partial.replace(out_path)
    for held in servers:
        held.close()
    log(f"{plan.seq} calls in {total:.1f}s (build {build:.1f}s) -> {out_path}")
    for tool, (calls, secs) in sorted(plan.per_tool.items()):
        log(f"  {tool:22} {calls:6} calls {secs:8.2f}s")


# --- compare ----------------------------------------------------------------------------------------------------------


def load(path):
    meta, calls = {}, {}
    with open(path, encoding="utf-8") as lines:
        for line in lines:
            record = json.loads(line)
            if "meta" in record:
                meta = record["meta"]
            elif "key" in record:
                calls[record["key"]] = record
    return meta, calls


def tool_set(path):
    """The tool set an answers file records; a file without the field holds the explicit set."""
    with open(path, encoding="utf-8") as lines:
        return json.loads(next(lines)).get("meta", {}).get("tools", "explicit")


def load_pair(path_a, path_b):
    """Two answers files, each its meta line and its calls. Files of two tool sets hold no call in common, so they are
    refused with exit 2."""
    sets = [tool_set(path) for path in (path_a, path_b)]
    if sets[0] != sets[1]:
        print(f"{path_a} holds answers of the {sets[0]} tool set, {path_b} of the {sets[1]} set: give two files of one "
              "set", file=sys.stderr)
        raise SystemExit(2)
    return load(path_a), load(path_b)


LANG_ATTR = re.compile(r'\blang="([^"]+)"')


def regular_expression(text):
    """A pattern of --mask-text or --drop-lines, refused as a usage error when it does not compile."""
    try:
        re.compile(text)
    except re.error as error:
        raise argparse.ArgumentTypeError(f"not a regular expression: {text!r} ({error})") from None
    return text


def dropper(drops):
    """A function of an answer text that deletes every line one of `drops` matches, so a record or a note only one
    side carries compares equal, and returns the text left and the count of lines it deleted."""
    patterns = [re.compile(pattern) for pattern in drops]

    def dropped(text):
        if not patterns:
            return text, 0
        lines = text.split("\n")
        kept = [line for line in lines if not any(drop.search(line) for drop in patterns)]
        return "\n".join(kept), len(lines) - len(kept)

    return dropped


def masker(names, patterns):
    """The answer text with the attributes `names` removed and each of `patterns` replaced by `<masked>`, so a
    difference a change is meant to make compares equal, an attribute only one side carries included."""
    attributes = [re.compile(rf'\s*\b{re.escape(name)}="(?:[^"\\]|\\.)*"') for name in names]
    texts = [re.compile(pattern) for pattern in patterns]

    def masked(text):
        for attribute in attributes:
            text = attribute.sub("", text)
        for pattern in texts:
            text = pattern.sub("<masked>", text)
        return text

    return masked


REFRESH_TIME = re.compile(r' elapsed_ms="\d+"')


def untimed(record):
    """The answer's text without the time a refresh took, which two runs of one server never share."""
    text = record["text"]
    return REFRESH_TIME.sub("", text, count=1) if record["tool"] == "refresh" else text


COUNT_ATTRIBUTES = ["total", "passed_over", "passed_over_from", "passed_over_to", "symbols", "calls", "uses", "live",
                    "entry", "uncertain", "count", "callers"]


def graph_masks(language):
    """The patterns that leave only what is not a graph record: `language`'s coverage line and `<match>` lines,
    footprints, and one pattern over each run of record lines, because `--mask-text` replaces each match by `<masked>`
    and a pattern per line would still differ by the lines' count. A record line names no language of its own and
    `<unjudged/>` sums every graph's, so the runs are masked inside every language's matches. The name of `lang=` as
    a language family prints it."""
    tags = ("ref|candidate|symbol|seed|seeds|file|self_call|note|callers|callees|step|hop|unjudged|unresolved|"
            "hotspot|hotspots")
    no_records = "no call chain|no callees|no recorded site"
    return [f'<coverage lang="{language}"[^>]*/>', ' footprint="[^\n]*', "<unused [^\n]*",
            rf'(?:(?:<(?:/?(?:{tags})\b|/match\b|match lang="{language}")[^\n]*|(?:{no_records})[^\n]*)\n?)+']


SLOW_MS = 1000


def timing(a, b, say):
    """Per tool the ms of the calls both runs asked, summed per side, and each such call that took SLOW_MS or more on
    either side, slowest first."""
    sums = collections.defaultdict(lambda: [0, 0.0, 0.0])
    slow = []
    for key in a.keys() & b.keys():
        ms_a, ms_b = a[key]["ms"], b[key]["ms"]
        row = sums[a[key]["tool"]]
        row[0] += 1
        row[1] += ms_a
        row[2] += ms_b
        if max(ms_a, ms_b) >= SLOW_MS:
            slow.append((max(ms_a, ms_b), ms_a, ms_b, key))
    say("ms of the calls both runs asked, per tool:")
    say(f"{'tool':22} {'calls':>6} {'ms-a':>10} {'ms-b':>10} {'b vs a':>7}")
    for tool, (calls, ms_a, ms_b) in sorted(sums.items()):
        change = f"{(ms_b - ms_a) / ms_a * 100:+6.1f}%" if ms_a else "      -"
        say(f"{tool:22} {calls:6} {ms_a:10.1f} {ms_b:10.1f} {change}")
    say(f"calls of {SLOW_MS} ms or more on either side: {len(slow)}")
    for _, ms_a, ms_b, key in sorted(slow, reverse=True):
        say(f"  a {ms_a:9.1f}  b {ms_b:9.1f}  {key[:300]}")


def compare(args):
    """The compare report, whole on stdout, or with --out whole in the file, written once both answers files are read,
    and on stdout without its per-call records: the counts and the verdict."""
    report = []

    def say(line="", detail=False):
        if args.out:
            report.append(line)
        if not (args.out and detail):
            print(line)

    if args.out:
        print(f"whole report: {args.out}")
    code = compare_report(args, say)
    if args.out:
        Path(args.out).write_text("\n".join(report) + "\n", encoding="utf-8")
    return code


def differing(a, b):
    """The keys of the calls two answers files both hold whose answers differ, in a's order."""
    return [key for key in a if key in b
            and (untimed(a[key]) != untimed(b[key]) or a[key]["error"] != b[key]["error"])]


def compare_report(args, say):
    (meta_a, a), (meta_b, b) = load_pair(args.a, args.b)
    for field in ("plan", "stride", "sample", "tree", "grep_index", "below"):
        if meta_a.get(field) != meta_b.get(field):
            say(f"warning: the runs differ in {field}: {meta_a.get(field)!r} vs {meta_b.get(field)!r}")
    # A run before the field was recorded spoke index_repo. The keys stay in the plan's words either way, so the two
    # line up, and an answer that names the index tool differs as it should.
    tools_a, tools_b = (meta.get("index_tool", "index_repo") for meta in (meta_a, meta_b))
    if tools_a != tools_b:
        say(f"note: a's server speaks {tools_a}, b's {tools_b}: calls line up by the plan's words")
    keys = list(a) + [key for key in b if key not in a]
    differ = set(differing(a, b))
    names = [name for group in args.mask for name in group.split(",") if name]
    names += COUNT_ATTRIBUTES if args.mask_counts else []
    args.mask_text = args.mask_text + [pattern for language in args.mask_graph for pattern in graph_masks(language)]
    masked, drop = masker(names, args.mask_text), dropper(args.drop_lines)
    floored = {key for key in differ if args.mask_floor and a[key]["args"].get("min_confidence", "any") != "any"}
    unexplained, drops = set(), collections.defaultdict(lambda: [0, 0, 0])
    for key in differ:
        (text_a, dropped_a), (text_b, dropped_b) = drop(untimed(a[key])), drop(untimed(b[key]))
        row = drops[a[key]["tool"]]
        row[0] += dropped_a
        row[1] += dropped_b
        if key in floored:
            continue
        if masked(text_a) != masked(text_b) or a[key]["error"] != b[key]["error"]:
            unexplained.add(key)
        elif dropped_a or dropped_b:
            row[2] += masked(untimed(a[key])) != masked(untimed(b[key]))
    masking = bool(names or args.mask_text or args.mask_floor or args.drop_lines)

    def origin(key, seen=()):
        """The nearest answer both sides hold that differs, among the answers a one-sided query came from."""
        record = a.get(key) or b.get(key)
        for parent in record["parents"]:
            if parent in differ:
                return parent
            if parent in seen:
                continue
            if (parent in a) != (parent in b):
                found = origin(parent, seen + (key,))
                if found is not None:
                    return found
        return None

    table = collections.OrderedDict()
    traced, untraced = collections.Counter(), []
    for key in keys:
        record = a.get(key) or b.get(key)
        row = table.setdefault(record["tool"], collections.Counter())
        row["calls"] += 1
        if key in differ:
            row["differ"] += 1
            row["unexplained"] += key in unexplained
        elif key not in b:
            row["only_a"] += 1
        elif key not in a:
            row["only_b"] += 1
        if (key in a) != (key in b):
            source = origin(key)
            if source is None:
                untraced.append(key)
            else:
                traced[(a[source]["tool"])] += 1
    say(f"calls: a={len(a)} b={len(b)} differ={len(differ)} one-sided={sum(traced.values()) + len(untraced)}")
    if masking:
        dropped = f", lines dropped {args.drop_lines}" if args.drop_lines else ""
        say(f"masked: attributes {names or '-'}, patterns {args.mask_text or '-'}{dropped}; "
            f"{len(unexplained)} still differ once masked")
        if args.mask_floor:
            say(f"left out: {len(floored)} differing calls that set a confidence floor; read them with diffcall")
    extra = f" {'masked':>6}" if masking else ""
    extra += f" {'drop-a':>6} {'drop-b':>6} {'drop-only':>9}" if args.drop_lines else ""
    say(f"{'tool':22} {'calls':>6} {'differ':>6} {'only-a':>6} {'only-b':>6}{extra}")
    for tool in sorted(table):
        row = table[tool]
        extra = f" {row['unexplained']:6}" if masking else ""
        extra += " {:6} {:6} {:9}".format(*drops[tool]) if args.drop_lines else ""
        say(f"{tool:22} {row['calls']:6} {row['differ']:6} {row['only_a']:6} {row['only_b']:6}{extra}")
    if args.by_language:
        languages = collections.Counter()
        for key in differ:
            found = set(LANG_ATTR.findall(a[key]["text"])) | set(LANG_ATTR.findall(b[key]["text"]))
            for language in found or {"-"}:
                languages[(a[key]["tool"], language)] += 1
        say("differing answers by tool and the languages their records name (- when none does):")
        for (tool, language), count in sorted(languages.items(), key=lambda item: (item[0][0], -item[1])):
            say(f"  {tool:22} {language:10} {count:6}")
    if args.timing:
        timing(a, b, say)
    if traced:
        say("one-sided queries, by the tool whose differing answer they came from (already counted there):")
        for tool, count in traced.most_common():
            say(f"  {tool:22} {count:6}")
    if untraced:
        say(f"UNTRACED one-sided queries: {len(untraced)} - a change of the symbol list shifts the plan's sample; "
            "with no such change the plan is not deterministic, fix it:")
        for key in untraced[:args.show]:
            say(f"  {'a' if key in a else 'b'} only: {key[:300]}")
    shown = collections.Counter()
    for key in keys:
        if key not in unexplained:
            continue
        tool = a[key]["tool"]
        shown[tool] += 1
        if shown[tool] > args.show:
            continue
        say(f"\n=== {tool} #{shown[tool]}: {json.dumps(a[key]['args'], ensure_ascii=False)[:600]}", detail=True)
        if args.records:
            if a[key]["error"] != b[key]["error"]:
                say(f"error: a {a[key]['error']}, b {b[key]['error']}", detail=True)
            texts = (masked(drop(untimed(side[key]))[0]) for side in (a, b))
            print_only_records(*texts, args.lines, args.width, lambda line: say(line, detail=True))
            continue
        diff = list(difflib.unified_diff(
            (("ERROR " if a[key]["error"] else "") + a[key]["text"]).splitlines(),
            (("ERROR " if b[key]["error"] else "") + b[key]["text"]).splitlines(),
            fromfile=args.a, tofile=args.b, n=args.context, lineterm=""))
        for line in diff[:args.lines]:
            say(line[:args.width], detail=True)
        if len(diff) > args.lines:
            say(f"... {len(diff) - args.lines} more diff lines", detail=True)
    if masking:
        clean = not unexplained and not untraced
        say("\nIDENTICAL once masked" if clean else "\nDIFFERENT once masked")
        return 0 if clean else 1
    clean = not differ and not traced and not untraced
    say("\nIDENTICAL" if clean else "\nDIFFERENT")
    return 0 if clean else 1


# --- perf -------------------------------------------------------------------------------------------------------------


def child_of(pid):
    for _ in range(100):
        found = subprocess.run(["pgrep", "-P", str(pid)], capture_output=True, text=True).stdout.split()
        if found:
            return int(found[0])
        time.sleep(0.05)
    raise RuntimeError(f"no child process under {pid}")


class BuildTimeout(Exception):
    """A build still running at its time limit."""


def one_build(binary, root, cache_dir, settle, grep_index=None, threads=None, *, limit):
    """One build's figures. A watchdog kills the server `limit` seconds after the build started unless one_build has
    read the ready index and cancelled it first; the kill ends the read that waits on the server, the index call's own
    wait included, however the read then fails, and raises BuildTimeout, since a killed server leaves nothing to
    measure. A `limit` of 0 sets no watchdog."""
    server = Server(["/usr/bin/time", "-l", binary], server_env(cache_dir, threads, grep_index))
    pid = child_of(server.proc.pid)
    started = time.monotonic()
    expired = threading.Event()

    def expire():
        expired.set()
        os.kill(pid, signal.SIGKILL)

    watchdog = threading.Timer(limit, expire) if limit else None
    if watchdog:
        watchdog.start()
    # A build past index_repo's 30 s wait answers status="building": time the build to the ready index instead.
    try:
        text, error = wait_built(server.call, *server.call("index_repo", {"root": root}), pause=0.1)
    except Exception:
        if not expired.is_set():
            raise
    finally:
        if watchdog:
            watchdog.cancel()
            watchdog.join()
    if expired.is_set():
        server.proc.wait()
        raise BuildTimeout()
    secs = time.monotonic() - started
    if error:
        raise RuntimeError(text)
    load = load_averages()
    if settle:
        time.sleep(settle)
    rss = int(subprocess.run(["ps", "-o", "rss=", "-p", str(pid)], capture_output=True, text=True).stdout.strip())
    err = server.close()
    peak = re.search(r"(\d+)\s+peak memory footprint", err)
    maxrss = re.search(r"(\d+)\s+maximum resident set size", err)
    retired = re.search(r"(\d+)\s+instructions retired", err)
    return {
        "instr_g": int(retired.group(1)) / 1e9 if retired else float("nan"),
        "secs": secs, "init_ms": server.init_secs * 1000,
        "peak_mib": int(peak.group(1)) / 2**20 if peak else float("nan"),
        "rss_mib": rss / 1024, "maxrss_mib": int(maxrss.group(1)) / 2**20 if maxrss else float("nan"),
        "index": text.splitlines()[0][:160], "load": load,
    }


def uptime():
    return subprocess.run(["uptime"], capture_output=True, text=True).stdout.strip()


def load_averages():
    """The 1, 5 and 15-minute load averages, as a build's line prints them."""
    return "/".join(f"{average:.2f}" for average in os.getloadavg())


def unmeasurable(root):
    """Why a tree must not be measured, or None: CLAUDE.md's performance rules exclude a whole volume and a home
    directory, which grow between runs and whose build does not finish."""
    home = Path.home().resolve()
    if root.parent == root or os.path.ismount(root):
        return "is a whole volume"
    if root == home or root in home.parents:
        return f"is the home directory {home} or holds it"
    return None


def count_entries(root, budget):
    """The files and directories under root, the directories it could not read, and whether the count finished
    within `budget` seconds."""
    deadline = time.monotonic() + budget
    count, unreadable, pending = 0, 0, [root]
    while pending:
        if time.monotonic() > deadline:
            return count, unreadable, False
        try:
            with os.scandir(pending.pop()) as listing:
                for entry in listing:
                    if time.monotonic() > deadline:
                        return count, unreadable, False
                    count += 1
                    if entry.is_dir(follow_symlinks=False):
                        pending.append(entry.path)
        except OSError:
            unreadable += 1
    return count, unreadable, True


def perf(args):
    """Each tree in each of --modes in turn, a run of its own; a tree that must not be measured refuses the whole call
    before any build."""
    if args.warm and args.modes:
        raise SystemExit("--warm is --modes warm: give one of them")
    modes = args.modes or (["warm"] if args.warm else ["cold"])
    roots = [Path(tree).resolve() for tree in args.tree]
    for root in roots:
        reason = unmeasurable(root)
        if reason:
            print(f"perf: refusing {root}: it {reason}; measure one repository or a fixed directory of several",
                  file=sys.stderr)
            return 2
    for root in roots:
        for mode in modes:
            code = perf_tree(args, str(root), mode == "warm")
            if code:
                return code


def cache_modes(text):
    """The cache modes of --modes, as cold,warm."""
    named = text.split(",")
    if set(named) - {"cold", "warm"}:
        raise argparse.ArgumentTypeError(f"modes are cold and warm, comma-separated, not {text!r}")
    return named


def perf_tree(args, root, warm):
    """One tree's run: the two binaries alternating, cold or on a warm content cache."""
    sides = {"a": args.binary_a, "b": args.binary_b}
    caches = {side: None for side in sides}
    print(f"uptime before: {uptime()}", flush=True)
    entries, unreadable, finished = count_entries(root, PERF_COUNT_SECONDS)
    print(f"tree {root}: {'' if finished and not unreadable else 'at least '}{entries} entries"
          + (f", {unreadable} directories unreadable" if unreadable else "")
          + ("" if finished else f" (count stopped after {PERF_COUNT_SECONDS} s)"), flush=True)
    builds = 2 * args.rounds + (2 if warm else 0)
    first = True

    def build(side, binary, label):
        nonlocal first
        print(f"{side} {label} started {time.strftime('%H:%M:%S')}", flush=True)
        try:
            run = one_build(binary, root, caches[side], args.settle, args.grep_index, args.threads, limit=args.limit)
        except BuildTimeout:
            print(f"perf: stopped at {side} {label}: the build ran past --limit {args.limit:g} s", file=sys.stderr)
            raise
        if first:
            first = False
            print(f"first build {run['secs']:.2f} s: {builds} builds take about "
                  f"{(run['secs'] + args.settle) * builds / 60:.1f} min", flush=True)
        return run

    # constraint: one directory per run, so two runs at once do not wipe each other's caches
    run_cache = harnesscfg.cache("perf-cache", str(os.getpid()))
    results = {side: [] for side in sides}
    try:
        if warm:
            for side, binary in sides.items():
                caches[side] = run_cache / side
                caches[side].mkdir(parents=True)
                run = build(side, binary, "fill")
                print(f"{side} fill (not counted) secs={run['secs']:.2f} init_ms={run['init_ms']:.1f} "
                      f"peak_mib={run['peak_mib']:.0f} load={run['load']}", flush=True)
        for round_ in range(args.rounds):
            order = list(sides.items())
            for side, binary in order[::-1] if round_ % 2 else order:
                run = build(side, binary, f"round {round_ + 1}")
                results[side].append(run)
                print(f"{side} round {round_ + 1} secs={run['secs']:.2f} init_ms={run['init_ms']:.1f} "
                      f"peak_mib={run['peak_mib']:.0f} rss_after_build_mib={run['rss_mib']:.0f} "
                      f"maxrss_mib={run['maxrss_mib']:.0f} load={run['load']}", flush=True)
    except BuildTimeout:
        return 1
    finally:
        shutil.rmtree(run_cache, ignore_errors=True)
    print(f"uptime after: {uptime()}")
    print(f"tree {root}, {'warm' if warm else 'cold'} content cache, {args.rounds} rounds, "
          f"content index {args.grep_index or 'none'}, threads {args.threads or 'every core'}")
    print(f"index: {results['a'][0]['index'] if results['a'] else ''}")
    medians = {}
    for side, binary in sides.items():
        print(f"{side}: {binary}")
        for field in PERF_FIELDS:
            values = [run[field] for run in results[side]]
            medians[(side, field)] = statistics.median(values)
            print(f"  {field:11} min {min(values):9.2f}  max {max(values):9.2f}  median {medians[(side, field)]:9.2f}")
    for field in PERF_FIELDS:
        base = medians[("a", field)]
        change = (medians[("b", field)] - base) / base * 100 if base else float("nan")
        a, b = ([run[field] for run in results[side]] for side in ("a", "b"))
        spread = "ranges overlap" if min(a) <= max(b) and min(b) <= max(a) else "ranges apart"
        print(f"b vs a median {field:11} a {base:9.2f}  b {medians[('b', field)]:9.2f}  {change:+6.1f}%  "
              f"(a {min(a):.2f}-{max(a):.2f}, b {min(b):.2f}-{max(b):.2f}: {spread})")


# --- rev --------------------------------------------------------------------------------------------------------------


TARGET_KEEP_SECONDS = 48 * 3600


def prune_targets(now):
    """Remove the revision binaries no `rev` asked for in 48 hours; a build takes about 17 s to redo."""
    targets = harnesscfg.cache("targets")
    for target in targets.iterdir() if targets.exists() else []:
        if target.name == "shared":
            continue
        if target.is_dir() and now - target.stat().st_mtime >= TARGET_KEEP_SECONDS:
            shutil.rmtree(target, ignore_errors=True)
            log(f"pruned target {target.name}")


# What a kartta-mcp build reads, so an uncommitted doc edit in a checkout keys no new binary (as dumpcache.py keys one).
BUILT_FROM = ["--", "crates", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo"]


def checkout_key(checkout):
    """A checkout's key as it stands: its HEAD, plus a digest of its uncommitted and untracked changes to what the build
    reads, as edges/tools/dumpcache.py takes it, so an unchanged state reuses its binary and an edit builds anew."""
    head = subprocess.run(["git", "-C", str(checkout), "rev-parse", "HEAD"], capture_output=True, text=True,
                          check=True).stdout.strip()
    changes = subprocess.run(["git", "-C", str(checkout), "diff", "HEAD", "--binary", *BUILT_FROM], capture_output=True,
                             check=True).stdout
    untracked = subprocess.run(["git", "-C", str(checkout), "ls-files", "--others", "--exclude-standard", "-z",
                                *BUILT_FROM], capture_output=True, text=True, check=True).stdout.split("\0")
    for name in sorted(filter(None, untracked)):
        changes += name.encode() + (checkout / name).read_bytes()
    return f"{head[:12]}-{hashlib.sha256(changes).hexdigest()[:8]}" if changes else head[:12]


def built(args):
    """The path of the revision's binary, built where the cache holds none."""
    repo = Path(args.repo or harnesscfg.kartta())
    given, checkout = Path(args.rev).expanduser(), None
    if given.is_dir():
        checkout = Path(subprocess.run(["git", "-C", str(given), "rev-parse", "--show-toplevel"], capture_output=True,
                                       text=True, check=True).stdout.strip())
        sha = checkout_key(checkout)
    else:
        sha = subprocess.run(["git", "-C", str(repo), "rev-parse", "--verify", "--short=12", args.rev + "^{commit}"],
                             capture_output=True, text=True, check=True).stdout.strip()
    prune_targets(time.time())
    package, example = "kartta-mcp", None
    if args.example:
        package, _, example = args.example.partition(":")
        if not package or not example:
            raise SystemExit(f"--example takes CRATE:NAME, as kartta-fs:probe, not {args.example!r}")
    built_name = (f"examples/{example}" if example else "kartta-mcp") + sysconfig.get_config_var("EXE")
    target = harnesscfg.cache("targets", sha)
    binary = target / "release" / built_name
    if binary.exists() and not args.force:
        os.utime(target)
        return binary
    # constraint: every revision builds into one shared target under a lock, so the dependencies compile once and a
    # revision keeps only its 33 MB binary, where a target of its own took 575 MB
    shared = harnesscfg.cache("targets", "shared")
    with locked(harnesscfg.cache("targets", ".build.lock")):
        if binary.exists() and not args.force:
            return binary
        worktree = checkout or Path(tempfile.gettempdir(), f"kartta-parity-{sha}")
        if checkout is None:
            # a run killed mid-build leaves its worktree, whose files nothing vouches for
            subprocess.run(["git", "-C", str(repo), "worktree", "remove", "--force", str(worktree)], check=False,
                           capture_output=True)
            shutil.rmtree(worktree, ignore_errors=True)
            subprocess.run(["git", "-C", str(repo), "worktree", "add", "--detach", str(worktree), sha],
                           check=True, stdout=sys.stderr)
        try:
            env = dict(os.environ, CARGO_TARGET_DIR=str(shared))
            if args.jobs:
                env["CARGO_BUILD_JOBS"] = str(args.jobs)
            subprocess.run(["cargo", "build", "--release", "--locked", "-p", package]
                           + (["--example", example] if example else []),
                           cwd=worktree, env=env, check=True, stdout=sys.stderr)
        finally:
            if checkout is None:
                subprocess.run(["git", "-C", str(repo), "worktree", "remove", "--force", str(worktree)], check=False)
        if checkout is not None and checkout_key(checkout) != sha:
            raise SystemExit(f"{checkout} changed while it built for key {sha}, so the binary holds either state; hold "
                             "edits until the build ends, then run again")
        binary.parent.mkdir(parents=True, exist_ok=True)
        partial = binary.with_name(binary.name + ".partial")
        shutil.copy2(shared / "release" / built_name, partial)
        partial.replace(binary)
    return binary


def rev(args):
    print(built(args))


# --- pair -------------------------------------------------------------------------------------------------------------


def pair(args):
    """`rev`, `answers` and `compare` for a base and a tip over several trees, each file named by the tree's last path
    component. The last lines, also in summary.txt, hold each tree's call counts and verdict, so a caller that bounds
    the output with `tail` keeps every tree."""
    trees = {Path(tree).resolve().name: tree for tree in args.tree}
    if len(trees) < len(args.tree):
        print("parity pair: two trees share a last path component, which names their files", file=sys.stderr)
        return 2
    out = Path(args.out_dir)
    try:
        out.mkdir(parents=True, exist_ok=True)
    except OSError as error:
        print(f"parity pair: no directory at {out}: {error}", file=sys.stderr)
        return 2
    summary, code, stage = [], 0, "the build"
    try:
        binaries = {side: built(argparse.Namespace(rev=revision, repo=None, example=None, force=False,
                                                   jobs=args.threads))
                    for side, revision in (("base", args.base), ("tip", args.tip))}
        for name, tree in trees.items():
            files = {side: str(out / f"{name}-{side}.jsonl") for side in binaries}
            for side, binary in binaries.items():
                stage = f"{name}: the {side} answers run"
                answers(argparse.Namespace(**(vars(args) | {"binary": str(binary), "tree": tree, "out": files[side]})))
            stage = f"{name}: the compare"
            print(f"== {name}", flush=True)
            report = out / f"{name}-compare.txt"
            code = max(code, compare(argparse.Namespace(**(vars(args) | {"a": files["base"], "b": files["tip"],
                                                                        "out": str(report)}))))
            lines = report.read_text(encoding="utf-8").splitlines()
            summary.append(f"{name}: {next(line for line in lines if line.startswith('calls: '))} {lines[-1]}")
    except (Exception, SystemExit):
        traceback.print_exc()
        summary.append(f"{stage} failed")
        code = 2
    print("== summary", *summary, sep="\n")
    (out / "summary.txt").write_text("\n".join(summary) + "\n")
    return code


# --- call -------------------------------------------------------------------------------------------------------------


def tool_schemas(server):
    """Each tool's name mapped to its input schema, as the server listed them after initialize."""
    return server.dialect.schemas


def check_calls(calls, schemas):
    """Stop before any index is built when a call names a tool or an argument the server does not take. Give it the
    calls as the Dialect sends them."""
    for tool, arguments in calls:
        if tool not in schemas:
            raise SystemExit(f"no tool {tool!r}; the tools are: {', '.join(sorted(schemas))}")
        known = schemas[tool].get("properties") or {}
        unknown = sorted(set(arguments) - set(known))
        if unknown:
            raise SystemExit(f"{tool} takes no {', '.join(unknown)}; it takes: {', '.join(sorted(known))}")


def tools(args):
    server = Server([args.binary], server_env())
    schemas = tool_schemas(server)
    log(f"{args.binary}: {server.dialect.index_tool}"
        + (", every tool but index_stats takes a required root" if server.dialect.rooted else ", one index, no root"))
    server.close()
    for name in sorted(schemas):
        if args.names and name not in args.names:
            continue
        schema = schemas[name]
        required = set(schema.get("required") or [])
        print(name)
        for parameter, spec in sorted((schema.get("properties") or {}).items()):
            kind = spec.get("type") or [option.get("type", "?") for option in spec.get("anyOf", [])]
            kind = "|".join(map(str, kind)) if isinstance(kind, list) else kind
            enum = f" one of {spec['enum']}" if "enum" in spec else ""
            mark = " (required)" if parameter in required else ""
            text = " ".join((spec.get("description") or "").split())[:150]
            print(f"  {parameter}: {kind or 'any'}{enum}{mark} — {text}")


RUSAGE_INFO_V4 = 4


class RusageInfoV4(ctypes.Structure):
    """struct rusage_info_v4 of the macOS SDK's sys/resource.h: a 16-byte uuid, then 35 counters, of which
    ri_user_time is the first and ri_instructions the 30th."""
    _fields_ = [("uuid", ctypes.c_uint8 * 16), ("counters", ctypes.c_uint64 * 35)]


def rusage(pid):
    """The instructions a live process has retired and its user seconds, read through macOS libproc's
    proc_pid_rusage, whose ri_user_time counts Mach time units."""
    info, timebase = RusageInfoV4(), (ctypes.c_uint32 * 2)()
    libproc = ctypes.CDLL("/usr/lib/libproc.dylib", use_errno=True)
    if libproc.proc_pid_rusage(pid, RUSAGE_INFO_V4, ctypes.byref(info)) != 0:
        raise RuntimeError(f"proc_pid_rusage of pid {pid} failed: errno {ctypes.get_errno()}")
    ctypes.CDLL(None).mach_timebase_info(timebase)
    return info.counters[29], info.counters[0] * timebase[0] / timebase[1] / 1e9


def call(args):
    root = str(Path(args.tree).resolve())
    if len(args.calls) % 2:
        raise SystemExit("calls come in pairs: <tool> '<json arguments>'")
    if args.cost and sys.platform != "darwin":
        raise SystemExit("--cost reads the server's counters through macOS libproc, which this host lacks")
    if args.cost and args.repeat < 1:
        raise SystemExit("--cost takes --repeat 1 or more: it reads the cost of one pass")
    calls = [(args.calls[at], json.loads(args.calls[at + 1])) for at in range(0, len(args.calls), 2)]
    seen, took = collections.defaultdict(list), collections.defaultdict(list)

    def session():
        """One server: index the tree, wait out its build, ask every call --repeat times and keep the answers and
        their ms; under --cost, the server's instructions and user seconds per pass of the calls, read before and
        after the asks, so the build is left out."""
        server = Server([args.binary], server_env(threads=args.threads, tools=args.tools))
        server.dialect.root = root
        check_calls([server.dialect.adapt(tool, arguments) for tool, arguments in calls], tool_schemas(server))
        text, failed = wait_built(server.call, *server.call("index_repo", {"root": root}))
        if failed:
            server.close()
            raise SystemExit(f"the index failed: {text[:500]}")
        log(f"server pid {server.proc.pid}: index held, asking")
        before = rusage(server.proc.pid) if args.cost else None
        for _ in range(args.repeat):
            for tool, arguments in calls:
                started = time.monotonic()
                text, error = server.call(tool, arguments)
                took[key_of(tool, arguments)].append((time.monotonic() - started) * 1000)
                seen[key_of(tool, arguments)].append(("ERROR " if error else "") + text)
        after = rusage(server.proc.pid) if args.cost else None
        server.close()
        return None if before is None else [(end - start) / args.repeat for start, end in zip(before, after)]

    costs = [session() for _ in range(args.restarts)]
    for key, texts in seen.items():
        distinct = list(dict.fromkeys(texts))
        ms = took[key]
        timing = f"{ms[0]:.1f} ms" if len(ms) == 1 else \
            f"ms min {min(ms):.1f} median {statistics.median(ms):.1f} max {max(ms):.1f}"
        print(f"=== {key[:300]}: {len(texts)} answers, {len(distinct)} distinct, {timing}")
        if args.quiet:
            continue
        print(distinct[0])
        for other in distinct[1:]:
            print("--- differs:")
            print("\n".join(difflib.unified_diff(distinct[0].splitlines(), other.splitlines(), n=1, lineterm="")))
    if args.cost:
        for number, (instructions, user) in enumerate(costs, 1):
            print(f"cost per pass of the calls, server {number}: {instructions / 1e9:.4f} G instructions, "
                  f"{user * 1000:.2f} ms user (read in the session, R={args.repeat})")


RECORD_LINE = re.compile(r"^<(\w+)(?: [^\n]*)?/>$", re.M)
KIND_ATTR = re.compile(r'\bkind="([^"]+)"')


def print_only_records(text_a, text_b, show, width, say=print):
    """The record lines only one of two answers holds, per side and grouped by tag and kind, largest group first:
    each group's count and its first `show` lines, cut at `width` characters."""
    records = [collections.Counter(match.group(0) for match in RECORD_LINE.finditer(text)) for text in (text_a, text_b)]
    for label, only in (("only a", records[0] - records[1]), ("only b", records[1] - records[0])):
        groups = collections.defaultdict(list)
        for line, count in only.items():
            kind = KIND_ATTR.search(line)
            groups[(RECORD_LINE.match(line).group(1), kind.group(1) if kind else "-")].extend([line] * count)
        say(f"{label}: {sum(only.values())} records")
        for (tag, kind), lines in sorted(groups.items(), key=lambda item: -len(item[1])):
            say(f"  {tag} kind={kind}: {len(lines)}")
            for line in sorted(lines)[:show]:
                say(f"    {line[:width]}")


def differing_calls(path_a, path_b, root):
    """The calls whose answers differ between two answers files, in a's order, the count of calls only one file holds,
    and the files' tool set; warns when a file was asked of another tree."""
    (meta_a, a), (meta_b, b) = load_pair(path_a, path_b)
    for path, meta in ((path_a, meta_a), (path_b, meta_b)):
        if meta.get("tree", root) != root:
            log(f"warning: {path} was asked of {meta['tree']}, not {root}")
    return ([(a[key]["tool"], a[key]["args"], (a[key].get("unkeyed", {}), b[key].get("unkeyed", {})))
             for key in differing(a, b)], len(a.keys() ^ b.keys()), tool_set(path_a))


def diffcall(args):
    """Calls asked of two binaries on one tree: the record lines only one answer holds, by tag and kind. One call is
    named on the command line; --from asks every call whose answers differ between two answers files, each after an
    index of the root it names, as `answers --below` asked it."""
    root = str(Path(args.tree).resolve())
    if (args.answers is None) == (args.arguments is None) or (args.tool is None) != (args.arguments is None):
        raise SystemExit("diffcall takes a tool and its JSON arguments, or --from <a.jsonl> <b.jsonl>")
    one_sided = 0
    if args.answers:
        calls, one_sided, args.tools = differing_calls(*args.answers, root)
        if not calls:
            print(f"no call differs between the answers files; {one_sided} calls only one of them holds, not asked")
            return 0
    else:
        calls = [(args.tool, json.loads(args.arguments), ({}, {}))]
    sides = []
    for side, binary in enumerate((args.binary_a, args.binary_b)):
        server = Server([binary], server_env(threads=args.threads, tools=args.tools))
        asks, indexed = [], root
        for tool, arguments, unkeyed in calls:
            if arguments.get("root", root) != indexed:
                indexed = arguments.get("root", root)
                asks.append(("index_repo", {"root": indexed}, True))
            asks.append((tool, {**arguments, **unkeyed[side]}, False))
        server.dialect.root = root
        check_calls([server.dialect.adapt(tool, arguments) for tool, arguments, _ in asks], tool_schemas(server))
        _, failed = wait_built(server.call, *server.call("index_repo", {"root": root}))
        answers = []
        for tool, arguments, index in asks:
            if index:
                _, failed = wait_built(server.call, *server.call(tool, arguments))
                continue
            text, error = server.call(tool, arguments)
            text = untimed({"tool": tool, "text": text}) if args.answers else text
            answers.append((("ERROR " if error else "") + text, error or failed))
        server.close()
        sides.append(answers)
    counts = collections.Counter()
    for number, ((tool, arguments, _), a, b) in enumerate(zip(calls, *sides), 1):
        if args.answers:
            print(f"=== {number}/{len(calls)} {key_of(tool, arguments)[:300]}")
        counts[diff_one(args, a, b)] += 1
    if args.answers:
        print(f"asked again {len(calls)} calls that differ between the answers files: {counts[1]} differ, "
              f"{counts[0]} agree, {counts[2]} answered an error; {one_sided} calls only one file holds, not asked")
    return max(counts)


def diff_one(args, a, b):
    """One call's two answers, each its text and whether it failed: their first lines, the record lines only one
    holds, or for the compact set, whose answers hold no records, the diff of the whole answers, and 0 when they agree,
    1 when they differ, 2 when either is an error."""
    answers, errors = (a[0], b[0]), (a[1], b[1])
    heads = [next(iter(text.splitlines()), "") for text in answers]
    print(f"a: {heads[0][:300]}\nb: {heads[1][:300]}")
    compact = args.tools == "compact"
    if args.text or compact:
        for line in difflib.unified_diff(answers[0].splitlines(), answers[1].splitlines(), "a", "b", lineterm="", n=0):
            print(line[:args.width])
    if not compact:
        print_only_records(*answers, args.show, args.width)
    if any(errors):
        print(f"ERROR: {' and '.join(side for side, error in zip('ab', errors) if error)} answered an error, so the "
              "lines above compare nothing (exit 2)")
        return 2
    return 0 if answers[0] == answers[1] else 1


def main():
    parser = argparse.ArgumentParser(prog="parity.py", description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    tool_set = argparse.ArgumentParser(add_help=False)
    tool_set.add_argument("--tools", choices=["explicit", "compact"], default="explicit",
                          help="the tool set the servers serve: explicit, or compact, a server's own default, whose "
                               "plan is another one (default explicit)")
    plan = command = argparse.ArgumentParser(add_help=False, parents=[tool_set])
    command.add_argument("--stride", type=int, default=20, help="outline every Kth file of each language (default 20)")
    command.add_argument("--sample", type=int, default=120,
                         help="callables sampled per language; types and data get half each (default 120)")
    command.add_argument("--grep-index", choices=["memory", "file", "mmap"],
                         help="KARTTA_GREP_INDEX for the server (default: none); compare only against a run with the "
                              "same storage, since grep answers then carry ruled_out=")
    command.add_argument("--cache-dir", help="KARTTA_CACHE_DIR for the server (default: none); a run on a warm "
                                             "cache must answer as a cold one does")
    command.add_argument("--below", metavar="REL",
                         help="after the plan, index the tree's directory REL as a root of its own and ask its stats, "
                              "a glob and a listing: how a root below its repository's top is read (default: none)")
    command = commands.add_parser("answers", parents=[plan], help="run the query plan against one binary and tree")
    command.add_argument("binary")
    command.add_argument("tree")
    command.add_argument("out")
    command.add_argument("--threads", type=int,
                         help="KARTTA_THREADS for the server (default: unset, every core); a run on another count "
                              "tests that answers do not depend on the thread count")
    report = command = argparse.ArgumentParser(add_help=False)
    command.add_argument("--show", type=int, default=3, help="differences printed per tool (default 3)")
    command.add_argument("--lines", type=int, default=80,
                         help="diff lines printed per difference, or record lines per tag and kind under --records "
                              "(default 80)")
    command.add_argument("--context", type=int, default=2, help="context lines in each diff (default 2)")
    command.add_argument("--width", type=int, default=400, help="characters printed per diff line (default 400)")
    command.add_argument("--mask", action="append", default=[], metavar="ATTR[,ATTR...]",
                         help="remove these attributes before comparing, as ambiguous,count, so one only the tip "
                              "carries compares equal too; the table's "
                              "masked column and the diffs then hold only the answers that still differ")
    command.add_argument("--mask-text", action="append", default=[], type=regular_expression, metavar="REGEX",
                         help="replace this pattern, as a note a change rewords, before comparing; repeatable")
    command.add_argument("--mask-counts", action="store_true",
                         help="mask the attributes that every added or removed symbol moves, for an extraction change")
    command.add_argument("--mask-graph", action="append", default=[], metavar="LANG",
                         help="mask the graph records, the coverage line and the footprints of this `lang=`, for an "
                              "edge change, which adds and removes records; repeatable")
    command.add_argument("--mask-floor", action="store_true",
                         help="leave the differing calls that set a min_confidence floor out of the masked check and "
                              "count them: a change that only moves confidence changes what a floor drops")
    command.add_argument("--by-language", action="store_true",
                         help="count the differing answers per tool by the lang= their records name")
    command.add_argument("--timing", action="store_true",
                         help="print per tool the ms each run's calls took, summed over the calls both runs asked, and "
                              f"each call of {SLOW_MS} ms or more on either side; the verdict ignores ms either way")
    command.add_argument("--drop-lines", action="append", default=[], type=regular_expression, metavar="REGEX",
                         help="delete every answer line this pattern matches on both sides before comparing, so a "
                              "record, note or cut line a change adds or drops compares equal; repeatable. The table "
                              "then counts per tool the lines deleted from each side's differing answers (drop-a, "
                              "drop-b) and the answers that differ under every other mask and compare equal once "
                              "the lines are deleted (drop-only)")
    command.add_argument("--records", action="store_true",
                         help="print for each differing call, in place of its diff, the record lines only one side "
                              "holds once masked, grouped by tag and kind as diffcall groups them")
    command = commands.add_parser("compare", parents=[report], help="diff two answers files")
    command.add_argument("a")
    command.add_argument("b")
    command.add_argument("--out", metavar="FILE",
                         help="write the whole report to FILE, once both answers files are read, and print it "
                              "without the per-call diffs or records")
    command = commands.add_parser("pair", parents=[plan, report],
                                  help="rev, answers and compare for a base and a tip over several trees",
                                  epilog="Exit 2 when a build, an answers run or a compare failed, which ends the run, "
                                         "else 1 when a tree reads DIFFERENT.")
    command.add_argument("base", help="a revision, as rev takes one")
    command.add_argument("tip")
    command.add_argument("out_dir", help="the directory of each tree's <tree>-base.jsonl and <tree>-tip.jsonl, its "
                                         "whole compare report <tree>-compare.txt, and summary.txt")
    command.add_argument("tree", nargs="+")
    command.add_argument("--threads", type=int, default=2,
                         help="KARTTA_THREADS for both servers, and the cargo jobs of both builds (default 2)")
    command = commands.add_parser("perf", help="alternate two binaries building each tree")
    command.add_argument("binary_a")
    command.add_argument("binary_b")
    command.add_argument("tree", nargs="+", help="the trees, each measured in turn")
    command.add_argument("rounds", type=int)
    command.add_argument("--warm", action="store_true",
                         help="a KARTTA_CACHE_DIR per side, filled by a first run that is not counted; --modes warm")
    command.add_argument("--modes", type=cache_modes, metavar="cold,warm",
                         help="the cache modes each tree runs in, in this order, each a run of its own (default cold)")
    command.add_argument("--settle", type=float, default=1.0,
                         help="seconds to wait after the build before reading resident memory (default 1)")
    command.add_argument("--grep-index", choices=["memory"],
                         help="build a content index in memory too (default: none); file and mmap storage would share "
                              "one directory between the sides")
    command.add_argument("--threads", type=int,
                         help="KARTTA_THREADS for both sides (default: unset, every core)")
    command.add_argument("--limit", type=float, default=1800,
                         help="seconds one build may run before the run stops, naming the side and round; 0 for "
                              "none (default 1800)")
    command = commands.add_parser("rev", help="build a revision's release kartta-mcp and print its path")
    command.add_argument("rev", help="a commit, or the path of a checkout to build as it stands, keyed by its HEAD and "
                                     "a digest of its uncommitted changes (targets/<head12>-<digest8>/)")
    command.add_argument("--repo", help="the repository a commit names (default: the configured kartta checkout)")
    command.add_argument("--force", action="store_true", help="rebuild even when the binary exists")
    command.add_argument("--example", metavar="CRATE:NAME",
                         help="build that crate's example instead of kartta-mcp, as kartta-fs:probe for the walk and "
                              "the index, which perf's whole engine build hides; kept at "
                              "targets/<sha>/release/examples/<NAME>")
    command.add_argument("--jobs", type=int,
                         help="cargo build jobs, to keep the build inside a thread budget (default: CARGO_BUILD_JOBS, "
                              "else every core)")
    command = commands.add_parser("call", parents=[tool_set],
                                  help="index a tree and print the answers to <tool> '<json>' pairs")
    command.add_argument("binary")
    command.add_argument("tree")
    command.add_argument("calls", nargs="+")
    command.add_argument("--repeat", type=int, default=1, help="ask each call this many times per server")
    command.add_argument("--restarts", type=int, default=1, help="start and index this many servers")
    command.add_argument("--quiet", action="store_true", help="print only the count of distinct answers")
    command.add_argument("--threads", type=int, help="KARTTA_THREADS for the server (default: unset, every core)")
    command.add_argument("--cost", action="store_true",
                         help="print each server's instructions and user ms per pass of the calls, read through "
                              "macOS libproc before and after the asks, so the index build is left out; macOS only")
    command = commands.add_parser("tools", help="list each MCP tool of a binary with its parameters")
    command.add_argument("binary")
    command.add_argument("names", nargs="*", help="only these tools (default: every tool)")
    command = commands.add_parser("diffcall", parents=[tool_set],
                                  help="ask calls of two binaries and list the records only one holds")
    command.add_argument("binary_a")
    command.add_argument("binary_b")
    command.add_argument("tree")
    command.add_argument("tool", nargs="?")
    command.add_argument("arguments", nargs="?", help="the call's JSON arguments")
    command.add_argument("--from", dest="answers", nargs=2, metavar=("A.jsonl", "B.jsonl"),
                         help="in place of one call, ask every call whose answers differ between these two answers "
                              "files of the tree, as compare counts them, each binary with the arguments the "
                              "plan kept out of the call's key as its own file records them, a's for binary a; a "
                              "call only one file holds is not asked, and the files' tool set takes the place of "
                              "--tools")
    command.add_argument("--show", type=int, default=10, help="record lines printed per tag and kind (default 10)")
    command.add_argument("--width", type=int, default=300, help="characters printed per record line (default 300)")
    command.add_argument("--text", action="store_true",
                         help="also print a diff of the whole answers, for a note or a text that moved; for the "
                              "compact set that diff is printed without it, in place of the record lines")
    command.add_argument("--threads", type=int, help="KARTTA_THREADS for the servers (default: unset, every core)")
    args = parser.parse_args()
    handler = {"answers": answers, "compare": compare, "perf": perf, "rev": rev, "pair": pair, "call": call,
               "tools": tools, "diffcall": diffcall}[args.command]
    sys.exit(handler(args) or 0)


if __name__ == "__main__":
    main()
