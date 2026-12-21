#!/usr/bin/env -S python3 -I
"""Run an agent check of a kartta-mcp server: each question headless through claude -p with the server as the only MCP
server and no built-in tools, then record the first kartta tool the agent called, whether a call of the expected tool
carried the expected arguments and was accepted, and whether the final answer holds the expected facts.

usage: harness audit agent <kartta-mcp> <questions.json> <out-dir> [--root ROOT] [--threads N] [--parallel N] [--only id,id]
                     [--model sonnet] [--tools explicit|compact]

questions.json: {"root": "<abs root>" or "{kartta}" for the configured checkout, "questions": [{"id", "tool": name | [names], "q": prompt,
  "args": {"key" | "key|key": regex on the argument (strings bare, other values as JSON, absent as undefined)},
  "answer": [regex, ...]}], "tools": "compact" for a file written for the compact set}. --root asks about another
checkout than the file names, as one at a unit's own base. --tools sets the server's KARTTA_TOOLS, by default the
file's "tools" or explicit. harness/audit/questions.json holds 38 questions over the kartta repository, two per
explicit tool, and questions-compact.json 33 over the compact set, both written at 23ced88b; an answer regex that
counts files reads that state, so point --root at a checkout of it to grade answers as written.
The server starts on the root, so a call that names none answers for it. index_root and index_stats calls are
skipped as bookkeeping when finding the first tool, unless the question expects one of them. A call the server refused
only because its root holds no index (`has not indexed`) counts as accepted: the server took its arguments. Each
server runs with --threads (default 2), so a run takes --threads times --parallel (default 4) threads, plus the agents.
Writes <out-dir>/<id>.jsonl (the stream-json transcript) and <out-dir>/summary.json; prints one TSV row per question:
id, expected, first tool, right tool, args accepted, answer holds, kartta calls, tool errors, input tokens, cost, ran,
then the totals. A run that exits non-zero, outlives its 600 s, or whose result is an error, a failed login say, did
not run: its answer does not hold, and the command exits 1 naming each such run.
"""
import json
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

BOOKKEEPING = {"index_root", "index_stats"}


def option(name, default):
    if name in sys.argv:
        at = sys.argv.index(name)
        value = sys.argv[at + 1]
        del sys.argv[at:at + 2]
        return value
    return default


def shown(value):
    if value is None:
        return "null"
    return value if isinstance(value, str) else json.dumps(value, ensure_ascii=False)


def grade(transcript, question):
    """One question's row from its stream-json transcript."""
    calls, results, final, tokens, cost, ran = [], {}, "", 0, 0.0, False
    for line in transcript.splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        message = event.get("message") or {}
        for block in message.get("content") or [] if isinstance(message.get("content"), list) else []:
            if block.get("type") == "tool_use" and block.get("name", "").startswith("mcp__kartta__"):
                calls.append((block["id"], block["name"][len("mcp__kartta__"):], block.get("input") or {}))
            if block.get("type") == "tool_result":
                content = block.get("content")
                text = content if isinstance(content, str) else " ".join(
                    part.get("text", "") for part in content or [] if isinstance(part, dict))
                failed = bool(block.get("is_error")) or text.startswith("failed to deserialize")
                results[block.get("tool_use_id")] = (failed, failed and "has not indexed" not in text)
        if event.get("type") == "result":
            ran = not event.get("is_error")
            final = event.get("result") or ""
            usage = event.get("usage") or {}
            tokens = sum(usage.get(key, 0) for key in
                         ("input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"))
            cost = event.get("total_cost_usd") or 0.0
    expected = question["tool"] if isinstance(question["tool"], list) else [question["tool"]]
    skipped = BOOKKEEPING - set(expected)
    first = next((name for _, name, _ in calls if name not in skipped), "-")

    def fits(arguments):
        for keys, pattern in question.get("args", {}).items():
            values = [shown(arguments[key]) if key in arguments else "undefined" for key in keys.split("|")]
            if not any(re.search(pattern, value, re.S) for value in values):
                return False
        return True

    # a call with no result, or one refused for its arguments, is not accepted; one refused for an unindexed root is
    accepted = any(name in expected and not results.get(ident, (True, True))[1] and fits(arguments)
                   for ident, name, arguments in calls)
    holds = ran and bool(final) and all(re.search(pattern, final, re.I | re.S)
                                        for pattern in question.get("answer", []))
    return {"id": question["id"], "expected": "/".join(expected), "first": first, "right": first in expected,
            "args": accepted, "answer": holds, "calls": len(calls), "errors": sum(r[0] for r in results.values()),
            "tokens": tokens, "cost": round(cost, 4), "sequence": [name for _, name, _ in calls], "final": final,
            "ran": ran}


def run(binary, root, threads, tools, cwd, out_dir, model, question):
    config = json.dumps({"mcpServers": {"kartta": {"command": binary, "args": [root],
                                                    "env": {"KARTTA_TOOLS": tools, "KARTTA_WATCH": "off",
                                                            "KARTTA_UPDATE_CHECK": "off", "KARTTA_THREADS": threads}}}})
    prompt = f"Repository root: {root}\n\n{question['q']}\nAnswer in a few lines."
    try:
        proc = subprocess.run(["claude", "-p", prompt, "--model", model, "--mcp-config", config,
                               "--strict-mcp-config", "--tools", "", "--allowedTools", "mcp__kartta",
                               "--setting-sources", "", "--output-format", "stream-json", "--verbose",
                               "--no-session-persistence"],
                              cwd=cwd, capture_output=True, text=True, encoding="utf-8", timeout=600)
    except subprocess.TimeoutExpired:
        proc = subprocess.CompletedProcess([], "timeout", "")
    with open(os.path.join(out_dir, question["id"] + ".jsonl"), "w", encoding="utf-8") as transcript:
        transcript.write(proc.stdout)
    row = grade(proc.stdout, question)
    ran = row["ran"] and proc.returncode == 0
    return {**row, "ran": ran, "answer": row["answer"] and ran, "exit": proc.returncode}


def main():
    if "--help" in sys.argv or len(sys.argv) < 4:
        sys.exit(__doc__)
    parallel = int(option("--parallel", "4"))
    only = option("--only", "")
    model = option("--model", "sonnet")
    root = option("--root", None)
    threads = option("--threads", "2")
    tools = option("--tools", None)
    binary, questions_path, out_dir = sys.argv[1:4]
    with open(questions_path, encoding="utf-8") as handle:
        spec = json.load(handle)
    tools = tools or spec.get("tools", "explicit")
    root = os.path.abspath(root) if root else spec["root"]
    if root == "{kartta}":
        import harnesscfg

        root = str(harnesscfg.kartta())
    questions = [q for q in spec["questions"] if not only or q["id"] in only.split(",")]
    cwd = os.path.join(out_dir, "cwd")
    os.makedirs(cwd, exist_ok=True)
    with ThreadPoolExecutor(parallel) as pool:
        rows = list(pool.map(lambda q: run(os.path.abspath(binary), root, threads, tools, cwd, out_dir, model, q),
                             questions))
    with open(os.path.join(out_dir, "summary.json"), "w", encoding="utf-8") as handle:
        json.dump(rows, handle, indent=1)
    for row in rows:
        print("\t".join(str(row[key]) for key in
                        ("id", "expected", "first", "right", "args", "answer", "calls", "errors", "tokens", "cost",
                         "ran")))
    failed = [row["id"] for row in rows if not row["ran"]]
    print("right", sum(r["right"] for r in rows), "args", sum(r["args"] for r in rows), "answer",
          sum(r["answer"] for r in rows), "of", len(rows), "tokens", sum(r["tokens"] for r in rows), "cost",
          round(sum(r["cost"] for r in rows), 2), "failed", len(failed))
    if failed:
        sys.exit(f"agentcheck: {len(failed)} runs ended in an error, such as a failed login, and hold no answer to "
                 f"grade: {','.join(failed)}; read their transcripts")


if __name__ == "__main__":
    main()
