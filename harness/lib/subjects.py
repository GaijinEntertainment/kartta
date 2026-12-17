#!/usr/bin/env python3
"""usage: harness search subjects <tree> [--range REVS] [--path PATHSPEC]... [--language L,...] [--files MIN-MAX]
                                 [--count N] [--skip-scopes S,...] [--tests REGEX]
                                 [--tool NAME] [--args JSON] [--file-attrs A,...] [--depth N] [--threads N]
                                 [-- <server command>...]

The commit-subject measurement: asks a tool call each picked commit's subject, on the tree at the commit's parent, and
counts the changed files among the first --depth (10) distinct non-test files of each answer. It prints one row per
commit, then the call asked, the errors and the slowest call, and the two figures: the changed files hit, and the
commits with a hit.

It picks, newest first, from a configured tree's history: a commit outside merges whose scope is none of --skip-scopes
and that changes between MIN and MAX source files (1-6) outside tests, up to --count commits (30). Without a server
command it prints each picked commit with its question and its changed files instead. Either way a line counts the
commits scanned and why each one left out was left out.

  <tree>         a configured tree's name; its repository needs the history of --range, where a shallow fetch holds
                 one commit
  --range        the revisions git log walks (HEAD), as 5144f613..1499ec02
  --path         a pathspec the changed files fall under, as crates/; repeat it for several
  --language     the kartta languages whose files are source (the tree's languages); lib/languages.py gives each
                 language its files
  --skip-scopes  the scopes whose commits are left out (adr,workspace,ci,release,tooling); a commit is left out when a
                 word of its scope is one of them
  --tests        the regular expression of test paths, searched in each path
  --tool, --args the call asked (find_symbols, {"query": "{subject}", "limit": 200}): each "{subject}" in a string of
                 the arguments becomes the question, and a tool that takes a root gets the checkout's, whatever --args
                 names
  --file-attrs   the answer attributes that name a file, written name="value" with double quotes on the lines that open
                 an element, each value read up to a trailing :line or :first-last (path,loc)
  --threads      the KARTTA_THREADS of the server
  <server command>  a kartta-mcp binary, or any MCP server over stdio; it starts with every KARTTA_ variable removed,
                 the explicit tool set, the watch, the update check, the content cache and the grep index off, once per
                 commit, in a shared clone of the tree checked out at the commit's parent as its working directory,
                 which leaves the tree alone, and indexes it with index_root or index_repo where the server lists one;
                 a relative path among its arguments is read from that clone

A changed file is one the commit adds, modifies or deletes. The score reads only the paths an answer names and does not
check them against the parent, whose tree does not hold an added file. The question is the subject without its scope:
the scope is a leading [scope], or a leading word with no space that ends in a colon, as net/http: or fix(parser):.
"""
import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time

import harnesscfg
import languages

RECORD = "\x1e"
FIELD = "\x1f"
SCOPED = re.compile(r"\[(?P<bracket>[^\]]+)\]\s*(?P<rest>.*)|(?P<word>[^\s:\[]+):\s+(?P<after>.*)", re.S)
ATTR = re.compile(r'([A-Za-z_][\w:.-]*)="((?:[^"\\]|\\.)*)"')
ESCAPE = re.compile(r"\\(u\{([0-9a-fA-F]+)\}|.)")
ESCAPED = {"t": "\t", "r": "\r", "n": "\n", "0": "\0"}
TESTS = (r"(^|/)(tests?|testdata|__tests__|spec|benches)/|(^|/)tests?\.rs$|_test\.(go|py|rb)$|(^|/)test_[^/]*\.py$"
         r"|(^|/)conftest\.py$|\.(test|spec)\.[cm]?[jt]sx?$|_spec\.rb$")


def question(subject):
    """The subject without its scope, and the scope, empty when the subject has none."""
    scoped = SCOPED.fullmatch(subject.strip())
    if scoped is None:
        return subject.strip(), ""
    if scoped["bracket"] is not None:
        return scoped["rest"].strip(), scoped["bracket"]
    return scoped["after"].strip(), scoped["word"]


def source_claims(names):
    """Each file entry, an extension with its dot or a whole name, that one of the languages claims."""
    held = {language: entries for family in languages.FAMILIES.values() for language, entries in family.items()}
    unknown = [name for name in names if name not in held]
    if unknown:
        sys.exit(f"harness search subjects: no language {', '.join(unknown)}: lib/languages.py holds "
                 f"{', '.join(sorted(held))}")
    return tuple(entry for name in names for entry in held[name])


def is_source(path, claims):
    name = path.rpartition("/")[2].lower()
    return any(name.endswith(entry) if entry.startswith(".") else name == entry for entry in claims)


def commits(repo, revs, paths):
    """Each commit git log walks, newest first, as (commit, parent, subject, changed paths), read as git writes it, so
    a caller that stops early stops git and holds no more of the log than it read."""
    with subprocess.Popen(["git", "-C", str(repo), "-c", "core.quotePath=false", "log", "--no-merges", "--no-renames",
                           "--name-status", f"--format={RECORD}%H{FIELD}%P{FIELD}%s", revs, "--", *paths],
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8",
                          errors="replace") as log:
        try:
            head = None
            for line in log.stdout:
                line = line.rstrip("\n")
                if line.startswith(RECORD):
                    if head is not None:
                        yield (*head, names)
                    head, names = line[1:].split(FIELD), []
                elif line:
                    names.append(line.partition("\t")[2])
            if head is not None:
                yield (*head, names)
            if log.wait():
                sys.exit(f"harness search subjects: git log {revs} failed in {repo}: {log.stderr.read().strip()}")
        finally:
            log.kill()


def select(repo, revs, paths, claims, tests, fewest, most, count, skipped_scopes):
    """The commits the measurement asks, newest first, each as (commit, parent, question, changed files), and the
    count of the commits scanned and of each reason one was left out."""
    picked = []
    tally = {"scanned": 0, "scope": 0, "files": 0, "root": 0}
    walked = commits(repo, revs, paths)
    for commit, parent, subject, names in walked:
        if len(picked) >= count:
            break
        tally["scanned"] += 1
        asked, scope = question(subject)
        if set(re.findall(r"[\w-]+", scope.lower())) & skipped_scopes:
            tally["scope"] += 1
            continue
        changed = [path for path in names if is_source(path, claims) and not tests.search(path)]
        if not fewest <= len(changed) <= most:
            tally["files"] += 1
            continue
        if not parent:
            tally["root"] += 1
            continue
        picked.append((commit, parent, asked, changed))
    walked.close()
    return picked, tally


class Server:
    """One MCP server over stdio; stderr goes to an anonymous file so a chatty server never blocks."""

    def __init__(self, command, env, cwd):
        self.stderr = tempfile.TemporaryFile()
        self.proc = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.stderr,
                                     env=env, cwd=cwd)
        self.next_id = 1
        try:
            self.request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                        "clientInfo": {"name": "kartta-subjects", "version": "1"}})
            self.proc.stdin.write(b'{"jsonrpc": "2.0", "method": "notifications/initialized"}\n')
            listed = self.request("tools/list", {})
        except BaseException:
            self.close()
            raise
        self.schemas = {tool["name"]: tool.get("inputSchema") or {} for tool in listed.get("tools", [])}

    def request(self, method, params):
        ident = self.next_id
        self.next_id += 1
        self.proc.stdin.write((json.dumps({"jsonrpc": "2.0", "id": ident, "method": method, "params": params})
                               + "\n").encode())
        self.proc.stdin.flush()
        while True:
            line = self.proc.stdout.readline()
            if not line:
                raise RuntimeError(f"the server closed stdout at {method}:\n{self.stderr_tail()}")
            message = json.loads(line)
            if message.get("id") == ident:
                if "error" in message:
                    raise RuntimeError(f"{method} failed: {json.dumps(message['error'])}\n{self.stderr_tail()}")
                return message["result"]

    def call(self, tool, arguments):
        """The answer text of one call and whether it is an error."""
        result = self.request("tools/call", {"name": tool, "arguments": arguments})
        return "\n".join(part.get("text", "") for part in result.get("content", [])), bool(result.get("isError"))

    def takes_root(self, tool):
        return "root" in (self.schemas[tool].get("properties") or {})

    def index(self, root):
        """Indexes the root with the index tool the server lists, if any, waiting out a build the index call answers as
        building where the server lists index_stats to wait on; None, or the failure."""
        tool = next((name for name in ("index_root", "index_repo") if name in self.schemas), None)
        if tool is None:
            return None
        answer, failed = self.call(tool, {"root": str(root)})
        while not failed and 'status="building"' in answer and "index_stats" in self.schemas:
            time.sleep(1)
            answer, failed = self.call("index_stats", {"root": str(root)} if self.takes_root("index_stats") else {})
        return answer if failed or 'status="failed"' in answer else None

    def stderr_tail(self):
        self.stderr.seek(max(0, self.stderr.seek(0, os.SEEK_END) - 4000))
        return self.stderr.read().decode(errors="replace")

    def close(self):
        self.proc.stdin.close()
        try:
            self.proc.wait(timeout=60)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait()
        self.stderr.close()


def server_env(threads):
    env = {name: value for name, value in os.environ.items() if not name.startswith("KARTTA_")}
    env.update(KARTTA_TOOLS="explicit", KARTTA_WATCH="off", KARTTA_UPDATE_CHECK="off", KARTTA_CACHE_DIR="",
               KARTTA_GREP_INDEX="")
    if threads is not None:
        env["KARTTA_THREADS"] = str(threads)
    return env


def with_subject(value, asked):
    if isinstance(value, str):
        return value.replace("{subject}", asked)
    if isinstance(value, list):
        return [with_subject(each, asked) for each in value]
    if isinstance(value, dict):
        return {key: with_subject(each, asked) for key, each in value.items()}
    return value


def unescape(value):
    """An attribute value as kartta-mcp writes it, a Rust string's Debug escapes, decoded."""
    return ESCAPE.sub(lambda found: chr(int(found[2], 16)) if found[2] else ESCAPED.get(found[1], found[1]), value)


def answer_files(text, attrs, tests, depth):
    """The first `depth` distinct files outside tests that an answer's element lines name, in the order they name them;
    a line that does not open with < is an element's body, as source code, and names none."""
    files = []
    for line in text.splitlines():
        if not line.startswith("<"):
            continue
        for name, value in ATTR.findall(line):
            if name in attrs:
                path = re.sub(r":\d+(-\d+)?$", "", unescape(value))
                if path not in files and not tests.search(path):
                    files.append(path)
                    if len(files) == depth:
                        return files
    return files


def ask(repo, picked, command, options, tests):
    """Asks each picked commit's question on a fresh server over the commit's parent; prints a row per commit and
    returns the changed files hit, the commits with a hit, the error answers and the slowest call's ms."""
    files_hit = commits_hit = errors = slowest = 0
    if not picked:
        return files_hit, commits_hit, errors, slowest
    command = [os.path.abspath(shutil.which(command[0]) or command[0]), *command[1:]]
    template = json.loads(options.args)
    attrs = set(options.file_attrs.split(","))
    with tempfile.TemporaryDirectory(prefix="subjects.", ignore_cleanup_errors=True) as held:
        clone = os.path.join(held, "tree")
        subprocess.run(["git", "clone", "-q", "--shared", "--no-checkout", str(repo), clone], check=True,
                       capture_output=True)
        for commit, parent, asked, changed in picked:
            subprocess.run(["git", "-C", clone, "clean", "-q", "-f", "-d", "-x"], check=True, capture_output=True)
            subprocess.run(["git", "-C", clone, "checkout", "-q", "--detach", "--force", parent], check=True,
                           capture_output=True)
            server = Server(command, server_env(options.threads), clone)
            try:
                if options.tool not in server.schemas:
                    sys.exit(f"harness search subjects: the server lists no tool {options.tool}: it lists "
                             f"{', '.join(sorted(server.schemas))}")
                failure = server.index(clone)
                if failure is not None:
                    sys.exit(f"harness search subjects: indexing {parent[:12]} failed:\n{failure}")
                arguments = with_subject(template, asked)
                if server.takes_root(options.tool):
                    arguments["root"] = clone
                started = time.monotonic()
                text, failed = server.call(options.tool, arguments)
                ms = round((time.monotonic() - started) * 1000)
            finally:
                server.close()
            slowest = max(slowest, ms)
            if failed:
                errors += 1
                first = (text.strip().splitlines() or [""])[0]
                print(f"{commit[:12]} 0/{len(changed)} {ms} ms {asked} (error: {first})", flush=True)
                continue
            found = answer_files(text, attrs, tests, options.depth)
            hits = sum(path in found for path in changed)
            files_hit += hits
            commits_hit += hits > 0
            print(f"{commit[:12]} {hits}/{len(changed)} {ms} ms {asked}", flush=True)
    return files_hit, commits_hit, errors, slowest


def positive(value):
    number = int(value)
    if number < 1:
        raise argparse.ArgumentTypeError(f"{value} is not a positive count")
    return number


def arguments():
    parser = argparse.ArgumentParser(prog="harness search subjects", usage=__doc__)
    parser.add_argument("tree")
    parser.add_argument("--range", default="HEAD")
    parser.add_argument("--path", action="append", default=[])
    parser.add_argument("--language")
    parser.add_argument("--files", default="1-6")
    parser.add_argument("--count", type=int, default=30)
    parser.add_argument("--skip-scopes", default="adr,workspace,ci,release,tooling")
    parser.add_argument("--tests", default=TESTS)
    parser.add_argument("--tool", default="find_symbols")
    parser.add_argument("--args", default='{"query": "{subject}", "limit": 200}')
    parser.add_argument("--file-attrs", default="path,loc")
    parser.add_argument("--depth", type=positive, default=10)
    parser.add_argument("--threads", type=int)
    argv = sys.argv[1:]
    split = argv.index("--") if "--" in argv else len(argv)
    return parser.parse_args(argv[:split]), argv[split + 1:]


def main():
    options, command = arguments()
    tree = harnesscfg.tree(options.tree)
    names = options.language.split(",") if options.language else tree["languages"]
    fewest, most = map(int, options.files.split("-"))
    tests = re.compile(options.tests)
    picked, tally = select(tree["path"], options.range, options.path, source_claims(names), tests, fewest, most,
                           options.count, set(options.skip_scopes.split(",")) - {""})
    if command:
        files_hit, commits_hit, errors, slowest = ask(tree["path"], picked, command, options, tests)
    else:
        for commit, _, asked, changed in picked:
            print(f"{commit[:12]} {asked}")
            for path in changed:
                print(f"  {path}")
    print(f"{len(picked)} commits picked of {tally['scanned']} scanned in {options.range}: {tally['scope']} by scope, "
          f"{tally['files']} outside {fewest}-{most} source files and {tally['root']} with no parent left out")
    if command:
        print(f"asked {options.tool} {options.args} for the first {options.depth} non-test files: {errors} errors, "
              f"slowest {slowest} ms")
        print(f"changed files hit: {files_hit} of {sum(len(changed) for *_, changed in picked)}")
        print(f"commits with a hit: {commits_hit} of {len(picked)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())