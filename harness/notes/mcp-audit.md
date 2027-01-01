# MCP audits

`harness audit`: what one server does with a scripted session, and the measures the query plan does not take.

## Scripted sessions

- `audit client <binary> <script.json> [--root R] [--env K=V ...] [--cwd D] [--max-bytes N] [--as-written]` drives one
  server through a script of `["tool", name, args]`, `["raw", method, params]`, `["sleep", s]`, `["write", path, text]`
  and `["rm", path]`, and prints each tool call as sent, `isError`, the byte size and the answer, and each `raw` reply
  whole, with `--- step N <tool> <args> (<seconds>s)`. In a script, `{fx}` stands for `audit/fx`, `{kartta}` for the
  configured checkout and `{tree:<name>}` for the configured tree of that name; a script with `write` or `rm` steps runs
  on its own copy of `audit/fx`, removed when it ends, so two such sessions never edit one fixture. An index step that
  answers `status="building"` is followed by `index_stats` until the index is held. Tool steps go through the same
  dialect as `parity`; `--as-written` sends them as the script holds them. `--root` starts a build the first step does
  not wait for: put `index_repo` first and leave `--root` out.
- The sessions in `audit/`: `s01`-`s07` the tool list, first calls, wrong calls, the index lifecycle, paths and a hot
  symbol on the checkout; `s09`/`s10` follow and watch on `fx` with file edits; `s11`-`s13` and `s15`-`s18` assorted
  shapes, slot states, null and zero arguments; `s20`/`s21` index `{tree:linux}`, the pinned linux tree, with
  `"languages": []` to time the file index's per-call cost without a graph, its size held still between runs; cite the
  `files=` of the index step's answer beside each figure; `filtered-build.json` a one-language build of `fx`. Run a
  session on both binaries and diff their outputs.
- The fixtures: `fx/` (Rust, Go, TS/JS, a build output and a vendored file), `fx-kinds/` (a directory, a file no
  language claims and three symlinks), `fx-graphless/` (one file per shape the go command treats apart),
  `fx-cap300/` (301 functions, past `impact_of_change`'s 300-entry cap). `audit special <dir>` makes a Go module that
  holds fifos, which git keeps none of. A large tree holds no socket, fifo or device node, so a parity run reads
  IDENTICAL by construction for a change to how such entries answer: prove it on a fixture.

## Measures

- `audit schema <binary>`, `audit toolsize <bin-a> <bin-b>` (per tool each side's entry bytes and description
  characters, the measure a client cuts by), `audit initsize <binary>...` (the raw `initialize` line and its
  instructions). `toolsize` measures compact JSON and `schema` Python's spaced `json.dumps`: compare a figure only
  with one of the same form.
- `audit sizes <binary> <tree> <script.json> [--save DIR]` prints answer sizes of a script's calls without the answers;
  `--save` writes each answer whole, and a private tree's answers stay local. `audit/impact-probes/kartta-files.json`
  asks whole-file `impact_of_edit` of this repository's most-called files.
- `audit defaults <binary> <tree> <threads> [--cache DIR] [--index memory|file|mmap] [--index-dir DIR] [--grep P ...]`:
  one build with its seconds, its cost as `notes/timing.md` lists it, RSS, each grep's ms and the cache size, and with
  `--index-dir` the bytes the index directory holds and keeps open, which take `lsof`, so not on Windows. A second run
  on the same `--cache` measures the warm restart, which `parity perf` reports neither of.
- `audit candidates <binary> <tree> <script.json> label:VAR=V,limit=N ...` runs one server per candidate switched by an
  environment variable, and prints each answer's characters and per candidate the answers under 50,000 characters.
- `audit ctxsizes` (grep bytes per `context_lines`, or the compact set's `context`), `audit cutlines` (what each fixed
  cap adds), `audit limitcut` (every list a `limit` cut ends with `LIMIT_CUT`), `audit grepmask` (grep answers that
  differ once `ruled_out` and `unsearched` are stripped), `audit cancel` and `audit handshake`.
- `audit agent <kartta-mcp> <questions.json> <out-dir> [--root R] [--threads N] [--parallel N] [--tools SET]` asks
  each question through `claude -p` with the server as its only tool, started on the root, and grades the first tool,
  the arguments and the answer. `audit/questions.json` holds 38 questions about this repository at 23ced88b for the
  explicit set; `audit/questions-compact.json` holds 33 for the compact set, the default a release ships, which the
  file names in `"tools"` and `--tools` overrides. The compact file leaves out the questions whose fact no compact tool
  answers: the index's coverage (is1), byte sizes (ld1), `index_root`, `refresh` and `find_unused`; it adds one on a
  file's users (uf1) and two on Windows-style paths (wp1, wp2). Point `--root` at a checkout of 23ced88b to grade
  answers as written. It needs the `claude` CLI and its credentials: a run that ends in an error, a failed login say,
  holds no answer, counts under `failed`, and makes the command exit 1. It reads the configuration only to resolve
  `{kartta}` when `--root` is absent, so it runs on a host with no `config.toml`, such as the Windows host that holds
  the agent login. `audit selftest` checks the grading and the server's start with a stand-in agent.

## Traps

- A server told nothing keeps a content cache under the user's cache directory: the harness sets `KARTTA_CACHE_DIR`
  and `KARTTA_GREP_INDEX` empty, so a cold run stays cold. Pass `--env` or `--warm` to ask for one.
- Every script here but `handshake`, which reads the protocol version alone, `agent`, which takes `--tools`, and
  `ctxsizes`, which takes the set its answers file records, starts the server with `KARTTA_TOOLS=explicit`, the set its
  steps and measures speak; `client --env KARTTA_TOOLS=compact` drives the compact set.
- `client` sets `KARTTA_THREADS=2` unless `--env` overrides it; `sizes` fixes 2. Two sessions differ by about 40 ms
  on the same call: compare medians within one session.
- `/usr/bin/time -l` over `audit client` measures the client's footprint, not the server's; only the max RSS covers
  the server.
- `client` stops a call at its first refused argument, so a schema-wide check reads `tools/list` instead.
- `parity diffcall` compares records alone: a note an answer gains reads as `only b: 0 records`; check it by `call`.
- A test that holds an `Arc` of the served index while it rebuilds hangs, because the release waits for the last
  holder: hold a `Weak`.
