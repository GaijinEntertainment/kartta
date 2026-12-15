"""usage: harness time qtally <runs-dir> <tag>
Per side, the median over the rounds of: the timed index_repo's ms, which answers the index already built, the ms of
every other call, the slowest tools' ms, the session's peak footprint (MiB) and instructions retired (G), each with
its min-max range over the rounds (a round whose .time holds no instructions line is left out of the instructions
and counted), from <tag>-<side>-<round>.jsonl and .time; and the slowest single call other than
index_repo over every round, with its tool, for the 500 ms bar. With two sides, a last line says whether their peak
ranges overlap: a median gap whose ranges overlap is the rounds' spread."""
import collections
import json
import pathlib
import re
import statistics
import sys

runs = pathlib.Path(sys.argv[1])
tag = sys.argv[2]
sides = collections.defaultdict(list)
for path in sorted(runs.glob(f"{tag}-*.jsonl")):
    side = path.stem[len(tag) + 1 :].rsplit("-", 1)[0]
    per_tool = collections.Counter()
    slowest = (0, "")
    for line in path.open():
        row = json.loads(line)
        if "tool" in row and "ms" in row:
            per_tool[row["tool"]] += row["ms"]
            if row["tool"] != "index_repo":
                slowest = max(slowest, (row["ms"], row["tool"]))
    usage = path.with_suffix(".time").read_text()
    peak = int(re.search(r"(\d+)\s+peak memory footprint", usage).group(1)) / 2**20
    retired = re.search(r"(\d+)\s+instructions retired", usage)
    sides[side].append((per_tool, peak, int(retired.group(1)) / 1e9 if retired else float("nan"), slowest))

peaks = {}
for side, rounds in sides.items():
    peaks[side] = [r[1] for r in rounds]
    instr = [r[2] for r in rounds if r[2] == r[2]]
    instr_text = f"{statistics.median(instr):.2f} ({min(instr):.2f}-{max(instr):.2f})" if instr else "nan"
    if len(instr) < len(rounds):
        instr_text += f" rounds_without_instr={len(rounds) - len(instr)}"
    held = [r[0]["index_repo"] for r in rounds]
    query = [sum(ms for tool, ms in r[0].items() if tool != "index_repo") for r in rounds]
    print(
        f"{side}: rounds={len(rounds)} held_index_ms={statistics.median(held):.0f} ({min(held):.0f}-{max(held):.0f})"
        f" query_ms={statistics.median(query):.0f} ({min(query):.0f}-{max(query):.0f})"
        f" peak_mib={statistics.median(peaks[side]):.0f} ({min(peaks[side]):.0f}-{max(peaks[side]):.0f})"
        f" instr_g={instr_text}"
        f" slowest_call_ms={max(r[3][0] for r in rounds):.0f} ({max(rounds, key=lambda r: r[3][0])[3][1]})"
    )
    tools = rounds[0][0].keys()
    medians = {tool: statistics.median(r[0][tool] for r in rounds) for tool in tools if tool != "index_repo"}
    top = sorted(medians.items(), key=lambda item: -item[1])[:6]
    print("  " + " ".join(f"{tool}={ms:.0f}" for tool, ms in top))

if len(peaks) == 2:
    (a, pa), (b, pb) = peaks.items()
    spread = "ranges overlap" if min(pa) <= max(pb) and min(pb) <= max(pa) else "ranges apart"
    print(f"peak_mib {a} {min(pa):.0f}-{max(pa):.0f}, {b} {min(pb):.0f}-{max(pb):.0f}: {spread}")
