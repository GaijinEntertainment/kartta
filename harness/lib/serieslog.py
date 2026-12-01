"""The checks of a series log: where each sits in the plan, its counts, and the DIFFERS blocks it printed."""
import re

BATCH = re.compile(r"^round=(\d+) batch=(\d+) base=(\d+)")
CHECK = re.compile(r"^check compared=(\d+) differing=(\d+)")
# The run's closing total: under `end` checking, the one check the log holds; under `none` it compares nothing.
CHECKED = re.compile(r"^checked compared=(\d+) differing=(\d+)")
OPENS = ("(", "{", "[")
MARKS = ("DIFFERS ", "--- refreshed", "CONFIG_STEP", "unexpected_reconfigured=")


def marked(line):
    """Whether the log wrote `line` itself: an outline entry can start like a check line, never match one."""
    return line.startswith(MARKS) or any(pattern.match(line) for pattern in (BATCH, CHECK, CHECKED))


def dump(lines, at):
    """One half of a DIFFERS block from lines[at], and the index after it: a {:#?} dump up to its first unindented
    closer, or plain text, as an outline answer is, up to the next line the log marks."""
    end = at + 1
    if lines[at].rstrip().endswith(OPENS):
        while end < len(lines) and lines[end][:1] not in (")", "}", "]"):
            end += 1
        return lines[at:end + 1], end + 1
    while end < len(lines) and not marked(lines[end]):
        end += 1
    return lines[at:end], end


def blocks(path):
    """Each check of a series log as (round, batch, base, compared, differing, [(key, fresh, refreshed)])."""
    lines = open(path, encoding="utf-8", errors="replace").read().split("\n")
    checks, pending, where, at = [], [], (None, None, None), 0
    while at < len(lines):
        line = lines[at]
        batch = BATCH.match(line)
        if batch:
            where = tuple(int(group) for group in batch.groups())
        if line.startswith("DIFFERS ") and at + 1 < len(lines) and lines[at + 1] == "--- fresh":
            fresh, at = dump(lines, at + 2)
            if at < len(lines) and lines[at] == "--- refreshed":
                refreshed, at = dump(lines, at + 1)
            else:
                refreshed = []
            pending.append((line[len("DIFFERS "):], fresh, refreshed))
            continue
        check = CHECK.match(line)
        total = CHECKED.match(line)
        if check or (total and not checks and int(total[1]) > 0):
            counts = check or total
            checks.append((*where, int(counts[1]), int(counts[2]), pending))
            pending = []
        at += 1
    return checks
