# kartta evaluation harness

Every tool that measures, compares or gates a change to kartta, behind one entry point: `harness/harness`. It builds
two revisions of the engine, runs them over trees you choose, and tells you what moved: MCP answers, call-graph edges,
extractions, time, memory, and whether the tests pin the behaviour. The verifier brief (`verify.md`) says which of
these proofs a change owes; this manual says how to run each one and how to read what it prints.

## Setup on a new machine

1. Tools on `PATH`: Python 3.11 or newer as `python3` (the harness reads TOML with the standard library), or `uv`,
   through which `harness/harness` runs such a Python where `python3` is missing, as on Windows; git, cargo with rustup,
   `rg`, `jq`, `zsh` and `bash`, `gh` for landing, `actionlint`, `shellcheck` and `rumdl` for the lint gates, Go for the
   Go gates and probes, Node through `vp` for the Node gates, Docker for the Linux gates and the PHP probes.
   `harness time` `query`, `cargo`, `resolve`, `samplediff` and `switches` read what macOS alone gives, so they run on
   macOS only. `gates rust` also needs the toolchain of the root `Cargo.toml`'s `rust-version` installed through rustup,
   by its full version.
2. Copy `harness/config.example.toml` to `harness/config.toml`, then replace the placeholders under `[kartta]` and
   `[paths]` and add a `[[trees]]` entry for each tree of your own. The file is ignored by git: it is the only
   place a machine's paths, private trees and cache directory appear. `harness config check` parses it and lists the
   trees with their state.
3. `harness setup all`: the cache layout, each missing public tree and language reference fetched at its pin
   (`compilers/pins.tsv` for the references, `compilers/archives.tsv` for the JDK and other archives, pinned by
   sha256), and the probe crates. A tree or reference already there is reported
   against its pin and left as it is. Each step also runs alone (`harness setup trees tokio`).

`harness help` lists the groups, `harness help <group>` a group's actions, and `harness <group> <action> --help` one
action's usage. A command that needs the configuration reads `harness/config.toml`, or the file
`HARNESS_CONFIG` names, and stops on a missing file or key with a message that names the key.
The harness of a unit's worktree, which holds no `config.toml`, reads the main checkout's.

On Windows, from Git Bash, these run as on macOS, and CI runs their selftests there: `harness parity` `rev`, `answers`,
`compare`, `call`, `diffcall`, `pair` and `perf`, `harness dump` `one`, `many`, `families`, `bisect` and `prune`,
`harness edges`, `harness time ab`, `harness gates rust`, `harness proof mutate` and `harness probe build`.
`harness time` `extract`, `cacheshare` and `roots` and `harness audit defaults` run there too, without a selftest in CI.
Git Bash rewrites an argument that looks like a path, as `/etc/hosts`, unless `MSYS_NO_PATHCONV=1` is set; with it set,
write each path as `C:/trees/tokio`, since `/c/trees/tokio` then reaches the harness as it stands.

## Flows

Each section names the notes file that holds the details, the traps and the figures; read it before you rely on a
flow.

### MCP answers: `harness parity` (`notes/mcp-answers.md`)

Whether a change moves any answer the MCP server gives. `rev` builds a revision's `kartta-mcp` once into the cache,
`answers` runs a fixed, deterministic query plan derived from the tree's own answers and writes one JSON line per call,
and `compare` lines two answers files up call by call: exit 0 and `IDENTICAL`, or exit 1 with a per-tool table and the
first differences. `pair` does all three for a base and a tip over several trees.

```sh
A=$(harness/harness parity rev <base> --jobs 4 | tail -1)
B=$(harness/harness parity rev <tip> --jobs 4 | tail -1)
harness/harness parity answers "$A" "$(harness/harness config tree tokio)" /tmp/base.jsonl --threads 4
harness/harness parity answers "$B" "$(harness/harness config tree tokio)" /tmp/tip.jsonl --threads 4
harness/harness parity compare /tmp/base.jsonl /tmp/tip.jsonl --show 3
harness/harness parity pair --threads 4 <base> <tip> /tmp/pair <tree-path>...
harness/harness parity pair --tools compact --threads 4 <base> <tip> /tmp/pair-compact <tree-path>...
```

`--tools compact` on `answers`, `pair`, `call` and `diffcall` asks the tool set a server serves by default, with a plan
of its own; without it they ask the explicit set.

`call` and `diffcall` chase one call by hand, `tools` lists each tool's parameters, `perf` times index builds of two
binaries, `raw` compares the raw `initialize` and `tools/list` replies, and `building` times one build to the ready
index. `stats` builds once with a content cache and prints `index_stats` with coverage and the cache's bytes, and
`replay` times one tool's calls from an answers file per pass, on an index of some languages or all.
`harness answers <reader>` explains a difference: `classify`, `capcheck`, `importercut`, `cutcount`, `notemask`,
`sizes`, `attrmove`, `madehits`, `sample` and `get`.

### Graph and extraction dumps: `harness dump` (`notes/dumps.md`)

What a change does to the call graph, the uses outside calls, the implementor pairs, the resolved includes and the raw
extraction, which the query plan only samples. `one` builds the dump bins at a revision or a checkout as it stands and
caches one dump per tree; `many` dumps several sides over several trees and prints one tab-separated
`<side> <tree> <dump>` line each; `families` checks every language family's dump is unchanged, and, where one side is a
commit, reads a family as unchanged with no dump when no crate its crate builds from differs, through the workspace
manifests' path dependencies; `bisect` names the commit of a range at which one family's dump changes, dumping its
ends and, between them, only the commits that change a source the family builds from; `selftest` checks that reading
over a throwaway workspace; `one --print-bin` builds a measuring bin.

```sh
harness/harness dump many --bin edges --language rust --threads 4 base=<base> tip=<tip> -- <tree-path>...
```

### Comparing dumps: `harness edges`, `harness symbols`, `harness unused` (`notes/dump-comparisons.md`)

`edges delta` counts the pairs added, removed and moved between two dumps and samples each side with its source line;
`edges calls` does so call by call, for the calls that gained a binding, lost one or moved to another definition;
`edges pooled` draws one seeded sample over several trees, weighed by what each tree moves, which is the sample a
precision figure is judged on. `edges judge` asks the TypeScript checker, Roslyn for C#, or for Python the lookup rules
of its import system and scopes, whether each row that two `calls` or `sites` dumps hold apart is right, and prints the
share of each side and the wrong rows drawn by a seed. The other `edges` actions split or key a delta for a change that
moves symbols or owners. `symbols` compares `extracts` dumps and extraction bins; `unused` lists and samples
`find_unused`.

```sh
harness/harness edges delta <base.tsv> <tip.tsv> --sample 30 --root <tree-path>
harness/harness edges pooled <base.tsv>=<tip.tsv>@<tree-path>... --show added --sample 30 --seed 1
harness/harness edges judge typescript <tree-path> <base.tsv> <tip.tsv>
```

### Time and memory: `harness time`, `harness parity perf` (`notes/timing.md`)

Whether a change costs time or memory, measured as runs alternating under the same thread cap: `parity perf`
for the server's index build, `time ab` for 2 to 26 measuring bins (`dump one --bin build-time --print-bin`), `time
extract` for extraction alone, `time dhat` and `dhatpair` for the heap, `time roots` for several roots, `time query`
for a whole query session. Report every figure with its thread cap and the `uptime` load; past a load of about 8,
read the instructions retired, not the wall time. `notes/timing.md` says what each system gives: macOS alone the
instructions, and each system a peak memory of its own.

```sh
harness/harness time ab 6 "$(harness/harness dump one <base> --bin build-time --print-bin | tail -1)" \
  "$(harness/harness dump one <tip> --bin build-time --print-bin | tail -1)" -- <tree-path> rust
```

### Gates and mutation: `harness gates`, `harness proof` (`notes/gates-mutation.md`)

`gates rust` runs the gates that `.claude/rules/rust.md` lists on each commit alone in a scratch worktree with one warm
target; `gates lint`, `go` and `node` do the same for the other planes, `gates ci-step` runs one
CI step locally. `proof mutate` applies each change that disables a behaviour and reports whether a test fails,
`proof tests-on-base` runs a tip's tests on the base's code, `proof layouts` builds ten git repository layouts, and
`proof reduce` deletes the lines of a fixture that a command passing on it does not need.

```sh
git -C <checkout> worktree add --detach /tmp/gate-wt
harness/harness gates rust /tmp/gate-wt <cache>/scratch/<branch>/gate-target 4 <commit>...
```

### Refresh: `harness refresh` (`notes/refresh-watch.md`)

Whether refreshed answers equal a fresh build's: `build` makes the series bin per side, `run` replays a tree's history
in batches and checks each against a fresh build, `differs` and `compare` read the logs. `through` checks one refresh
on a six-file fixture; `calls` reads a follow log's per-call refresh and resolver times, and `gomod` and `jsts` classify
a history's configuration changes, to pick the commits to replay. `gates flake` and `gates fresh` measure a flaky
test's rate and a fresh dependency resolve.

`revisions` commits K synthetic revisions of a repository's HEAD in a local clone, each changing M files, for a cache or
refresh measurement on a tree with no history to replay; `selftest` checks it over a throwaway repository.

### MCP audits: `harness audit` (`notes/mcp-audit.md`)

What one server does with a scripted session the plan never asks: `client` drives a server through a JSON script of
calls, raw requests, sleeps and file edits (the sessions and fixtures live in `audit/`), and the other actions measure
`tools/list`, answer sizes, caps, cancellation and the handshake. `agent` asks an agent questions through `claude -p`
with the server, of either tool set, as its only tool, and grades the tool it picked, its arguments and its answer;
`selftest` checks that grading with a stand-in agent.

### Agent evaluation: `harness eval` (`notes/agent-eval.md`)

What an agent reaches when it prepares a real change, with an MCP server and without one. A suite holds tasks, each a
commit of a repository's history; `run` gives the agent a checkout of the commit's parent and the intent of the change
in each configured arm, and scores the files it says it would modify against the files the task requires. `mine`
drafts a suite from a history, `score` reads the transcripts again, and `selftest` runs the flow with a stand-in agent.
An arm is an `[[arms]]` entry of the configuration, so the flow compares any MCP servers on any repository.

A task that names `expected` code instead of required files is a reuse task: the agent writes the change, and the score
says whether a line it added names code the tree already holds for the need. It does not say that the change works. For
each arm the report also counts the calls of every tool of its servers, and for each reuse run it lists those the agent
called before its first edit.

It differs from `audit agent`, which gives the agent the kartta server as its only tool and grades the tool it picked.
`eval` leaves the agent its built-in tools in every arm, so it shows whether what an arm adds changes the outcome.

```sh
harness/harness eval mine <repo> --since 2026-06-01 > suite.json
harness/harness eval run suite.json <out-dir> --arms base,kartta --runs 3
```

### Search measured on commit subjects: `harness search` (`notes/search-subjects.md`)

How near a search answer comes to the files a change touched. `subjects` picks commits from a configured tree's
history, asks each one's subject, without its scope, of a tool call on the tree at the commit's parent, and counts the
changed files among the first 10 distinct non-test files of each answer: the changed files hit and the commits with a
hit. The tool and its arguments are options, so a new search entry is measured by the same command. `selftest` runs it
over throwaway repositories with a stand-in server.

```sh
harness/harness search subjects <tree> --range <base>^..<tip> --path crates/ --threads 4 -- <kartta-mcp>
```

### Search measured on questions: `harness search questions` (`notes/search-questions.md`)

Whether a search finds the package or the file that already solves a stated problem. `questions` asks each question of a
JSON file, with its phrasings, of a tool call on a tree, and counts the questions whose expected place is the first,
among the first 5 and among the first 10 distinct places of the answer. `questions-selftest` runs it with a stand-in
server.

```sh
harness/harness search questions <questions.json> <set>=<root> --threads 4 -- <kartta-mcp> {root}
```

### Private trees, the leak check and landing: `harness leak`, `harness land` (`notes/leaks-landing.md`)

A tree the configuration marks `private` is measured like any other, and outside the machine is named only by its
`public_name`.
`leak check` flags each line of a file, or of a git range's messages and added lines, that names one: a configured
word, the tree's directory name or configured `name` (unless it is its `public_name` or a public source holds it
as a word),
a path its closed part holds (where the tree names its `public_copy`, a path under a published prefix that the
copy does not hold is closed), a source file name longer than eight characters only that part holds, an identifier
only it declares (a Go top-level `func` or `type`, or a TypeScript `export` declaration); a closing line on stderr
counts the lines read and the private trees checked, and a private tree whose `path` is not a directory stops the check
before it reads any text. `leak lexicon` rebuilds the lexicon from the private trees, `leak diff` prints the hit lines
two revisions of the check disagree on over the same text, `leak selftest` runs the check over throwaway trees
and checks what it reports, and `leak scratch` runs it over a throwaway tree built from a file list. `land pr`
merges a pull request only when the configured
checkout is on `main`, CI's `ci-ok` passed and the leak check found nothing in the PR's text, messages and added lines,
then removes the branch and its worktree.

### Language references and probes: `harness probe`, `harness setup compilers` (`notes/language-references.md`)

What a language means comes from its compiler or specification: `setup compilers` fetches each reference in
`compilers/manifest.tsv` at its pinned commit, to read and never build. `probe list` names the example probes, which
show how to check a delta against a language's own toolchain, how to build a scratch crate against a checkout, and how
to count what no dump holds; `probe build <name>` builds one into the cache.

## The development process

- `process.md` is what the session that manages units follows: shaping a unit, the prompts for its two agents, the
  review and the landing.
- `brief.md` is the coder's brief: the reproduction, the change, the commits, the gates and the report, with the machine
  budget and the hard rules that hold for every agent.
- `verify.md` is the verifier's brief: how to measure, and the proof each kind of change owes.
- `.claude/agents/kartta-explorer.md` defines the agent that answers a question before a unit starts.
- `feedback.md` says how an agent writes down where the harness fell short, so the gap is fixed once.
- `linux-gates.Dockerfile` builds the image the coder brief's Linux gate runs in.

## MCP commands in detail

- `rev` keys a binary by commit, so an ADR-only commit builds again: `git diff --stat <a> <b>` shows when an earlier
  target serves. A variant read from an environment variable needs its own `KARTTA_CACHE_DIR`, because the content cache
  is keyed by the source digest.
- `rev` resolves the revision in `--repo` (default the configured checkout) to a 12-digit SHA, adds
  `kartta-parity-<sha>` in the system's temporary directory, runs `cargo build --release --locked -p kartta-mcp` there
  into the shared target under a lock, copies the binary to `targets/<sha>/release/kartta-mcp` (`kartta-mcp.exe` on
  Windows), and removes the worktree. A SHA's binary is built once: about 10 s on warm dependencies, 27 s cold. It
  builds with every core unless `CARGO_BUILD_JOBS` caps it. A binary no `rev` asked for in 48 hours is pruned. A
  worktree of a unit branch shares the repository's objects, so pass its commit:
  `harness parity rev $(git -C <worktree> rev-parse HEAD)`. Uncommitted work: pass the checkout's path,
  `harness parity rev <worktree>`, which builds it as it stands into the shared target, keyed
  `targets/<head12>-<digest8>/`. A build made by hand, outside `rev` and `dump one`, takes a `CARGO_TARGET_DIR` of its
  own per revision: two revisions built by hand into one target reused each other's path-crate artifacts and failed to
  compile (#1627).
- `answers` starts the server with every `KARTTA_*` variable removed, `KARTTA_TOOLS=explicit` unless `--tools` names
  the compact set, `KARTTA_WATCH=off`
  and `KARTTA_UPDATE_CHECK=off`, the default of every server the harness starts, which `audit client --env`,
  `audit agent`'s question file or `--tools`, and an eval arm's `env` can change,
  runs `index_repo` on the tree, then runs the plan below. A server that lists `index_root` (kartta #170 on) gets it as
  `index_root` and the tree's root on every later call, through the `Dialect` `notes/mcp-answers.md` describes; the
  answers file keeps the plan's words either way. An index call that fails stops the run with exit 1. It writes a `meta`
  line, one line per call (`seq`, `key`, `tool`, `args`, `parents`, `error`, `ms`, `text`, and `unkeyed`
  where the plan sent arguments it keeps out of the key) and a `summary` line. stderr
  shows per-language sampling and per-tool call counts and seconds.
- `compare` lines calls up by `tool` plus canonical arguments, ignores `ms`, and prints a per-tool table: calls,
  differ, only-a, only-b. A call is one-sided when one run never asked it, because its inputs came from an answer that
  differed. compare follows its `parents` to the nearest answer both runs hold that differs, and counts it under that
  answer's tool. It already counts there as a difference, so the one-sided call is not noise. A one-sided call with no
  differing ancestor is listed as UNTRACED: that is a plan bug. Two files of different tool sets are refused with exit
  2. Then for each tool it prints a unified diff of the
  first `--show` differences. It warns when the two runs differ in plan version, stride, sample, tree or grep index.
  `--timing` adds per tool the ms each run's calls took, summed over the calls both runs asked, and lists each such
  call of 1 s or more on either side, slowest first; the verdict ignores `ms` either way.
- `perf` alternates a and b each round (a, b, b, a, ...). Each run starts `kartta-mcp` with `KARTTA_TOOLS=explicit`,
  `KARTTA_WATCH=off` and `KARTTA_UPDATE_CHECK=off` and times `index_repo` from the client. It waits `--settle` seconds,
  then reads the server's RSS and quits. It prints each run, and per side the min, max and median of the milliseconds
  from launch to the `initialize` answer (`init_ms`), the process's CPU seconds, the instructions retired on macOS,
  build seconds, peak memory, RSS after the build and max RSS, memory in MB of 10^6 bytes. The peak goes by the name of
  what the system gives, as `notes/timing.md` lists them. A run's last lines hold each field's two medians and b's
  change against a's, in that order, so `tail -4` keeps time and memory, and `tail -5` adds the instructions on macOS,
  the figure that holds past a load of about 8, and the CPU seconds elsewhere; `tail -23` on macOS and `tail -20`
  elsewhere also keep each side's min and max; `uptime` before and after. `--warm` gives each side its own
  `<cache>/perf-cache/<pid>/<side>` as `KARTTA_CACHE_DIR`, filled by one run per side that is not counted. It takes
  several trees and `--modes cold,warm` (default `cold`; `--warm` is `--modes warm`), and runs each tree in each mode in
  turn, each a run of its own with its own lines. It refuses a whole volume, the home directory and a directory above
  it, which grow between runs, with exit 2, before any tree's build. Before the first build it prints the tree's
  entries, counted for at most 10 s; it prints a line as each build starts, and after the first build its seconds and
  the run's projected minutes. A build past `--limit` seconds (default 1800, 0 for none) is killed, and the run stops
  with exit 1 and names the side and round, or the fill, it stopped at. Each run's line, a fill's included, gives
  `init_ms` after the build seconds and ends with the 1, 5 and 15-minute load averages as its build ended (`load=`).
  `init_ms` ends at the `initialize` answer and the build seconds start at the index call, so neither holds the client's
  work between them, the `tools/list` round trip among it. `parity selftest`, which CI runs, checks these over stand-in
  builds.
- `call` is for chasing a difference by hand. It indexes once per restart, waits out a building index, logs the server's
  PID, asks each call `--repeat` times, and reports how many distinct answers each call got with their ms (min, median,
  max), with a diff between them. `--cost` prints each server's instructions and user ms per pass of the calls, read
  through macOS libproc's `proc_pid_rusage` before and after the asks of that session, so the index build is left out
  of the figure; it runs on macOS alone. `diffcall` waits out a building index too, and exits 2 when either answer is an
  error. `compare --drop-lines REGEX` deletes matching lines on both sides, for a record or note a change adds. Like
  `answers`, it removes every `KARTTA_*` variable, so cap the threads with `--threads`, not with the environment.

## The query plan

Every name and path the plan asks about comes from the tree's own earlier answers, so the harness keeps no list of a
tree's names or paths; the only fixed inputs are `FOREIGN_PATHS`, the paths outside any tree that each path-taking
tool is asked to refuse, and the name `main`. The plan is
deterministic, and robust to small changes: each sample is ordered by a SHA-1 rank of (file, qualified name, kind,
line), not by position. One symbol more or less in one outline therefore moves the sample by one symbol, not all of
it. The variant of a tool a symbol gets is picked by a rank of that symbol's name as well (plan 3), so a shifted sample
does not move the variants of the symbols after it. Each derived call records the keys of the answers its inputs came
from.

1. `index_repo {root}`, `index_stats {}`, `index_stats {coverage: true}`. The families listed there drive the rest.
2. Whole-tree calls: `glob_files ["**"]` capped at 50, `glob_files` of md/txt files with an exclude, capped at 100,
   `list_dir` of the root at depth 1, and at depth 2 capped at 200.
3. Per family, sorted:
   - `glob_files` of the family's files, the full list, as `lib/languages.py` lists the files each language of the
     family claims. A family missing from it is reported on stderr and skipped, and `harness config languages`, which
     CI runs, fails while `crates/kartta-languages` ships a language the table lacks.
   - `file_outline` of every Kth file of that sorted list (`--stride`, default 20).
   - From those outlines, the `--sample` lowest-ranked callables (function, method, macro; default 120), plus half as
     many types and half as many data symbols (field, variable, constant, enum-variant). Each is unique by the name
     queried, which is `qn` when the outline gives one.
   - Callables:
     - `find_symbols`, with the bare name, and with `qn`, the family and limit 5 on every other symbol.
     - `find_callers` twice: the default, and one variant in rotation (hops 1 + certain, consumer role + likely,
       unfiltered hops 2, bare name + test role).
     - `find_callees` twice: the default, and one variant (hops 2, certain, bare unfiltered name).
     - `find_references`, plus `min_confidence: likely` on every third.
     - `find_implementations` on every fourth (plan 5): the miss of a name held as a kind no root takes.
     - `impact_of_edit` over the definition's span, plus a one-line span on every third.
     - `find_call_path` from the farthest caller in the `find_callers` answer to the symbol. This yields real chains.
     - `find_call_path` between consecutive sampled pairs, mostly `found=false`, some at `likely`.
   - Types: `find_implementations` for class, struct, interface and trait, by `qn`, and by bare name + language on
     every other one. `find_references` without access, with `access: read` and with `access: type` (plan 5).
   - Data: `find_references` without access, with `read` and with `write`, plus `find_callers` hops 1 (the
     field/variable "no callers" notes).
   - Body-local functions: `find_callers` of the `sample/10` lowest-ranked callables (at least one) outside the
     callables above whose outline's `in=` names a function, method or macro as their holder (plan 9).
   - `read_definitions` in batches of 10 mixed names: `qn` + `from`, or every third batch bare names + languages + limit
     5.
   - `impact_of_change` per group of 5 callables: a synthetic unified diff of one line in the middle of each symbol,
     alternating rewrite hunks and delete-only hunks; and the same group as `regions` with limit 5. One more diff spans
     the first callable of every family.
   - `find_importers` on `sample/2` outlined files.
   - `find_unused`: the family unscoped with limit 30, two sampled directories as `path_prefix`, and one file prefix
     with limit 5.
   - `find_files`: stems of sampled files capped at 20; "dir stem" with the extension includes; a 4-character prefix
     with a test-dir exclude.
   - `grep` of `\bName\b` for identifier names: scoped to the symbol's directory with 1 context line; unscoped with cap
     20 for two names per family; one two-name case-insensitive union over the family's extensions.
   - `list_dir` of three sampled directories, varying depth, excludes `[]`, dotfiles and `max_entries`.
   - `file_outline` of the first outlined file with a leading `./` (plan 5).
4. Last, each path tool on each of `FOREIGN_PATHS` (absolute, drive, backslash, `..`, and a well-formed path no tree
   holds since plan 5), and from plan 5 `find_callers`, `find_callees`, `find_references` and `find_implementations`
   of `main` with that `path_prefix`, and `find_call_path` with it as `from_path_prefix`; `refresh` comes last.

### The compact plan

`--tools compact` picks the same files and symbols by the same code. The picks come from a second server of the same
binary that serves the explicit set, because a compact answer cuts its lists; its answers stay out of the file, and the
run holds two indexes. Each answer picked from has a compact call in its place, which the calls derived from it name as
their parent: `glob` for the family's listing, the outline of `read_definitions` for `file_outline`, `find_usages` for
`find_callers`. A call one side alone asks reads UNTRACED when the listing it was picked from moved past the cut of the
compact `glob`: it comes from a change of the explicit answers, which the explicit plan shows.

1. `index_stats`, and `glob` of the root, of `**`, of the Markdown files and of the top directories.
2. Per family:
   - `read_definitions` of every outlined file, and `find_usages` of `sample/2` of them.
   - Every sampled symbol: `find_usages` of its name with the family, and of `Name@path:line` with one variant in
     rotation: `exact`, depth 2, or depth 3 with `exact`.
   - Callables and types: `find_usages` of the definition's span.
   - Callables: `find_call_path` from the farthest caller, and between consecutive sampled pairs.
   - Batches of 10 mixed names: `find_usages` and `read_definitions` of the whole batch, past the 8 subjects the first
     answers, and `read_definitions` of its first symbol alone.
   - `sample/4` callables with an identifier name: `grep` of `\bName\b` in the symbol's directory with 1 context line,
     unscoped for the first two, and `glob` of the file's name and its directory. One `grep` of two names lists files
     alone.
3. Last, `find_usages`, `read_definitions`, `find_call_path`, `grep` and `glob` of a name no tree holds.

## Layout

```text
harness/
  harness               the router: every command goes through it
  config.example.toml   every configuration key, documented; config.toml beside it is the machine's own, ignored
  lib/                  the Python implementation of each command, and harnesscfg.py, the configuration reader
  sh/                   the shell implementations; they refuse to run outside the router
  crates/edges/         the dump and measuring bins `dump one` builds against a checkout
  crates/series/, crates/refresh/, crates/through/   the refresh bins
  audit/                MCP audit scripts, session scripts and fixtures
  probes/               example probes
  compilers/            the language references' manifest and pins
  selftest/             tiny answers files that exercise compare's one-sided tracing, timing mask and line drops
  notes/                the details, traps and figures of each flow
<cache>/
  targets/<sha12>/      a revision's kartta-mcp; targets/shared/ is the one CARGO_TARGET_DIR they build in
  dumps/<key>/          dump bins and dumps per source the bins build from, pruned after 48 h unused or by `dump prune`
  trees/, compilers/    what `setup` fetches
  runs/, scratch/, series/, probes/, perf-cache/, grep-index/
```

## Shell pitfalls

- zsh splits no unquoted variable into words: `P="python3 x.py"; $P ...` runs a command named with the whole string.
  Call the router by its path.
- zsh expands a word that starts with `=` as a command path: `echo ==== done` fails. Quote it.
- macOS has no `timeout` and no `fd`: give the caller its own timeout, and use `rg --files` or `find`.
- zsh applies a history modifier after a variable: `"$SHA:refs/..."` takes `:r`, so write `"${SHA}:refs/..."`.
- A long command piped to `tail` or `rg` holds its lines until it ends, and `mutate` and `gates` print nothing on
  stdout until then. `dump many` writes each row as its dump ends, and `parity pair` a line as it has each tree's
  answers; `dump many` also names each dump on stderr as it starts. Use `rg --line-buffered`, or read the file a
  command writes.
- `cc -x c - archive.a` compiles the archive as C, because `-x` holds for every later input: put `-x none` first.
- A wait of `[ $(rg -c ...) -ge N ]` fails on zero matches, because `rg -c` prints nothing then: write
  `n=$(rg -c ...); [[ ${n:-0} -ge N ]]`.
- Give every `rg` a path, `.` included: with none it reads stdin and can wait forever.
- `rumdl check` run from a subdirectory takes no line-length config: run it from the repository root.
