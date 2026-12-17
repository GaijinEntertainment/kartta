#!/usr/bin/env python3
"""usage: harness search subjects <tree> [--range REVS] [--path PATHSPEC]... [--language L,...] [--files MIN-MAX]
                                 [--count N] [--skip-scopes S,...] [--tests REGEX]

Picks, newest first, the commits of a configured tree's history whose subjects the commit-subject measurement asks: a
commit outside merges whose scope is none of --skip-scopes and that changes between MIN and MAX source files (1-6)
outside tests, up to --count commits (30). It prints each commit with its question and its changed files, then a line
that counts the commits scanned and why each one left out was left out.

  <tree>         a configured tree's name; its repository needs the history of --range, where a shallow fetch holds
                 one commit
  --range        the revisions git log walks (HEAD), as 5144f613..1499ec02
  --path         a pathspec the changed files fall under, as crates/; repeat it for several
  --language     the kartta languages whose files are source (the tree's languages); lib/languages.py gives each
                 language its files
  --skip-scopes  the scopes whose commits are left out (adr,workspace,ci,release,tooling); a commit is left out when a
                 word of its scope is one of them
  --tests        the regular expression of test paths, searched in each path

A changed file is one the commit adds, modifies or deletes. The question is the subject without its scope: the
scope is a leading [scope], or a leading word with no space that ends in a colon, as net/http: or fix(parser):.
"""
import argparse
import re
import subprocess
import sys

import harnesscfg
import languages

RECORD = "\x1e"
FIELD = "\x1f"
SCOPED = re.compile(r"\[(?P<bracket>[^\]]+)\]\s*(?P<rest>.*)|(?P<word>[^\s:\[]+):\s+(?P<after>.*)", re.S)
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
    return parser.parse_args()


def main():
    options = arguments()
    tree = harnesscfg.tree(options.tree)
    names = options.language.split(",") if options.language else tree["languages"]
    fewest, most = map(int, options.files.split("-"))
    picked, tally = select(tree["path"], options.range, options.path, source_claims(names),
                           re.compile(options.tests), fewest, most, options.count,
                           set(options.skip_scopes.split(",")) - {""})
    for commit, _, asked, changed in picked:
        print(f"{commit[:12]} {asked}")
        for path in changed:
            print(f"  {path}")
    print(f"{len(picked)} commits picked of {tally['scanned']} scanned in {options.range}: {tally['scope']} by scope, "
          f"{tally['files']} outside {fewest}-{most} source files and {tally['root']} with no parent left out")
    return 0


if __name__ == "__main__":
    sys.exit(main())
