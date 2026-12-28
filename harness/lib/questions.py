#!/usr/bin/env python3
"""usage: harness search questions <file> <set>=<root>... [--tool NAME] [--args JSON] [--tools explicit|compact]
                                  [--tests REGEX] [--leave-out REGEX] [--file-attrs A,...] [--threads N]
                                  -- <server command>...

The question measurement: asks a tool call each question of a file and finds the first place of the answer the question
expects. It prints one row per question, its rank, "-" where no place of the answer is expected, the ms of its call and
the question, then per set the questions whose expected place is the first, among the first 5 and among the first 10
distinct places of the answer, the errors, and the ms of the first call and of the later ones.

  <file>         JSON: each set by its name, an object of
                   place      "package directory", the directory of each file an answer names, or "file"
                   match      how a place meets "expected": "equal" to one of its strings, "equal or below" one of
                              them, or "regular expression on the path", a search for the string it holds
                   questions  a list of {"question", "expected", "phrasings"}
  <set>=<root>   a set of the file and the tree it is asked on; each set runs on a server of its own
  --tool, --args the call asked (find_symbols, {"query": "{phrasings}", "limit": 200}): in each string of the arguments
                 "{question}" becomes the question and "{phrasings}" its phrasings joined by a space, and a list item
                 that is "{phrasings}" alone becomes one item per phrasing; a tool that takes a root gets the set's
  --tools        the KARTTA_TOOLS of the server (explicit)
  --tests        the regular expression of test paths, which take no place, searched in each path
  --leave-out    a regular expression of more paths that take no place, as vendored ones (none)
  --file-attrs   the answer attributes that name a file on the lines that open an element (path,loc); a line of an
                 answer without elements names the path:line it opens with, an indented line none
  --threads      the KARTTA_THREADS of the server
  <server command>  a kartta-mcp binary, or any MCP server over stdio, started as search subjects starts one, with
                 "{root}" in its arguments replaced by the set's root; the tree's index is built before the first call
                 with index_root or index_repo where the server lists one, else by the launch that names the root

The trees are read alone: no command writes into one.
"""
import argparse
import json
import os
import re
import shutil
import statistics
import sys
import time

from subjects import TESTS, Server, answer_files, server_env

PATH_LINE = re.compile(r"([^\s:][^:]*):\d+")
PLACES = {"file": lambda path: path, "package directory": lambda path: path.rpartition("/")[0]}
MATCHES = {
    "equal": lambda place, expected: place in expected,
    "equal or below": lambda place, expected: any(place == each or place.startswith(each + "/") for each in expected),
    "regular expression on the path": lambda place, expected: re.search(expected, place) is not None,
}
WITHIN = (1, 5, 10)


def filled(value, asked):
    """The arguments with the question and its phrasings in place of their marks."""
    if isinstance(value, str):
        return value.replace("{question}", asked["question"]).replace("{phrasings}", " ".join(asked["phrasings"]))
    if isinstance(value, list):
        return [each for item in value
                for each in (asked["phrasings"] if item == "{phrasings}" else [filled(item, asked)])]
    if isinstance(value, dict):
        return {key: filled(each, asked) for key, each in value.items()}
    return value


def named_files(text, attrs, left_out):
    """The distinct files outside `left_out` an answer names, in the order it names them."""
    lines = text.splitlines()
    if any(line.startswith("<") for line in lines):
        return answer_files(text, attrs, left_out, None)
    opened = (PATH_LINE.match(line) for line in lines if not line.startswith("[repository "))
    return list(dict.fromkeys(found[1] for found in opened if found and not left_out.search(found[1])))


def rank(text, asked, held, attrs, left_out):
    """The rank of the first distinct place of the answer the question expects, None when it holds none."""
    place, meets = PLACES[held["place"]], MATCHES[held["match"]]
    places = dict.fromkeys(place(path) for path in named_files(text, attrs, left_out))
    return next((at for at, each in enumerate(places, 1) if meets(each, asked["expected"])), None)


def build(server, root):
    """Builds the root's index before a call is timed: with the index tool the server lists, else by waiting out the
    build its launch started."""
    failure = server.index(root)
    while failure is None and "index_stats" in server.schemas:
        answer, failed = server.call("index_stats", {"root": root} if server.takes_root("index_stats") else {})
        if failed or "failed:" in answer:
            failure = answer
        elif ": building" not in answer:
            return
        time.sleep(0.5)
    if failure is not None:
        sys.exit(f"harness search questions: indexing {root} failed:\n{failure}")


def ask(name, held, root, command, options):
    """Asks every question of a set on one server over its root, and prints a row per question and the set's figures."""
    env = dict(server_env(options.threads), KARTTA_TOOLS=options.tools)
    left_out = re.compile("|".join(f"(?:{each})" for each in (options.tests, options.leave_out) if each) or "$^")
    attrs, template = set(options.file_attrs.split(",")), json.loads(options.args)
    server = Server([part.replace("{root}", root) for part in command], env, root)
    ranks, times, errors = [], [], 0
    try:
        if options.tool not in server.schemas:
            sys.exit(f"harness search questions: the server lists no tool {options.tool}: it lists "
                     f"{', '.join(sorted(server.schemas))}")
        build(server, root)
        for asked in held["questions"]:
            arguments = filled(template, asked)
            if server.takes_root(options.tool):
                arguments["root"] = root
            started = time.monotonic()
            text, failed = server.call(options.tool, arguments)
            times.append((time.monotonic() - started) * 1000)
            errors += failed
            ranks.append(None if failed else rank(text, asked, held, attrs, left_out))
            print(f"{ranks[-1] or '-':>4} {times[-1]:7.1f} ms  {asked['question']}", flush=True)
    finally:
        server.close()
    hits = ", ".join(f"{sum(at is not None and at <= within for at in ranks)} within {within}" for within in WITHIN)
    closing = f"{name}: {hits} of {len(ranks)}; {errors} errors; first call {times[0]:.1f} ms"
    if later := times[1:]:
        closing += f", later calls median {statistics.median(later):.1f} ms, slowest {max(later):.1f} ms"
    print(closing, flush=True)


def arguments():
    parser = argparse.ArgumentParser(prog="harness search questions", usage=__doc__)
    parser.add_argument("file")
    parser.add_argument("sets", nargs="+")
    parser.add_argument("--tool", default="find_symbols")
    parser.add_argument("--args", default='{"query": "{phrasings}", "limit": 200}')
    parser.add_argument("--tools", choices=("explicit", "compact"), default="explicit")
    parser.add_argument("--tests", default=TESTS)
    parser.add_argument("--leave-out", default="")
    parser.add_argument("--file-attrs", default="path,loc")
    parser.add_argument("--threads", type=int)
    argv = sys.argv[1:]
    split = argv.index("--") if "--" in argv else len(argv)
    options, command = parser.parse_args(argv[:split]), argv[split + 1:]
    if not command:
        parser.error("no server command: name one after --")
    return options, command


def main():
    options, command = arguments()
    with open(options.file, encoding="utf-8") as handle:
        file = json.load(handle)
    asked = [each.partition("=") for each in options.sets]
    for name, _, root in asked:
        if name not in file or not root:
            sys.exit(f"harness search questions: {name}={root} names no set and its root: the file holds "
                     f"{', '.join(file)}")
        if not file[name]["questions"]:
            sys.exit(f"harness search questions: the set {name} holds no questions")
    command = [os.path.abspath(shutil.which(command[0]) or command[0]), *command[1:]]
    print(f"asked {options.tool} {options.args}")
    for name, _, root in asked:
        ask(name, file[name], os.path.abspath(root), command, options)
    return 0


if __name__ == "__main__":
    sys.exit(main())
