#!/usr/bin/env python3
"""Draft a suite for harness eval from a repository's history.

usage: harness eval mine <repo> [--since DATE] [--max N] [--files MIN-MAX] [--dirs MIN] [--ignore PATTERN]...

Prints a suite of the newest commits, merges aside, that modify or delete between MIN and MAX existing files (4-20)
in at least --dirs directories (3), with the files an --ignore pattern matches left out of the count. Such a commit
changes code that was there, in several places, which is what a task needs.

The draft is a start, and a person finishes each task before it is run:
  statement  is the commit's subject and the first paragraph of its message. Cut it down to the intent of the change:
             a statement that lists the endpoints, fields or files to touch hands the agent the answer.
  required   holds every file the commit modified or deleted. Move to "optional" each file a correct implementation
             may leave alone: an edit of comments or documentation only, and a choice the statement does not
             state.
"""
import argparse
import fnmatch
import json
import os
import subprocess
import sys

RECORD = "\x1e"
FIELD = "\x1f"


def is_trailer(line):
    key, colon, _ = line.partition(": ")
    return bool(colon) and key.replace("-", "").isalpha()


def statement(subject, body):
    """The subject and the first paragraph of a message, without the trailers that end the paragraph."""
    kept = body.strip().split("\n\n")[0].splitlines()
    while kept and is_trailer(kept[-1]):
        kept.pop()
    return "\n\n".join(part for part in (subject, "\n".join(kept)) if part)


def main():
    parser = argparse.ArgumentParser(usage=__doc__)
    parser.add_argument("repo")
    parser.add_argument("--since")
    parser.add_argument("--max", type=int, default=30)
    parser.add_argument("--files", default="4-20")
    parser.add_argument("--dirs", type=int, default=3)
    parser.add_argument("--ignore", action="append", default=[])
    options = parser.parse_args()
    fewest, most = map(int, options.files.split("-"))
    command = ["git", "-C", options.repo, "log", "--no-merges", "--no-renames", "--name-status",
               f"--format={RECORD}%H{FIELD}%s{FIELD}%b{FIELD}"]
    if options.since:
        command.append(f"--since={options.since}")
    log = subprocess.run(command, capture_output=True, text=True)
    if log.returncode:
        sys.exit(f"harness eval mine: git log failed in {options.repo}: {log.stderr.strip()}")
    tasks = []
    for record in log.stdout.split(RECORD)[1:]:
        if len(tasks) >= options.max:
            break
        commit, subject, body, names = record.split(FIELD)
        changed = [path for status, path in (line.split("\t") for line in names.strip().splitlines())
                   if status in "MD" and not any(fnmatch.fnmatch(path, pattern) for pattern in options.ignore)]
        if fewest <= len(changed) <= most and len({os.path.dirname(path) for path in changed}) >= options.dirs:
            tasks.append({"id": commit[:9], "commit": commit, "statement": statement(subject, body),
                          "required": changed, "optional": []})
    json.dump({"repo": os.path.abspath(options.repo), "ignore": options.ignore, "tasks": tasks}, sys.stdout, indent=1)
    print()


if __name__ == "__main__":
    main()
