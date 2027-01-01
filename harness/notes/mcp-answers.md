# MCP answers

`harness parity` and the `harness answers` readers: whether a change moves an answer the MCP server gives, and what a
difference consists of.

## The flow

- `parity rev <commit|checkout> [--jobs N] [--example CRATE:NAME]` builds the release `kartta-mcp` of a revision once
  and prints its path; `--example kartta-fs:probe` builds that crate's example instead, for a change to the walk or
  the index (`notes/timing.md`). A checkout path builds the checkout as it stands, uncommitted edits included.
- `parity answers <binary> <tree> <out.jsonl> [--stride K] [--sample N] [--threads T] [--below REL] [--tools explicit|compact]`
  runs the plan (`README.md`, "The query plan"; "The compact plan" under `--tools compact`). It waits for a ready index
  before it records its first call, `index_repo`, or `glob` in a compact run, and an index call that answers an error
  stops it with exit 1 and the server's message. A run writes `<out.jsonl>.partial` and gives it its name once the plan
  ends, so a tree that does not exist, or a run cut short, cannot read IDENTICAL. `--below REL` ends the plan by
  indexing `<tree>/REL` as a root of its own, for a change to how a root below its repository's top is read.
- `parity compare <a.jsonl> <b.jsonl>` prints `calls: a= b= differ= one-sided=`, a per-tool table and the first `--show`
  differences per tool; the last line is `IDENTICAL` or `DIFFERENT`, exit 0 or 1. It warns when the sides differ in plan
  version, stride, sample, tree or grep index, and compares them all the same. It refuses two files of different tool
  sets with exit 2; a file written before the set was recorded holds the explicit one. It reads a refresh answer without
  its `elapsed_ms`, the time the refresh took, as it ignores each call's `ms`. `--timing` prints the latency of the two
  runs: per tool the ms summed over the calls both asked, and each call of 1 s or more.
- `parity pair [--threads N] [--stride N] [--sample N] [<compare options>] <base> <tip> <out-dir> <tree>...` runs `rev`
  once for each side, then `answers` and `compare` per tree, with every option of these two but `--out`. Each tree's
  whole report goes to `<out-dir>/<tree>-compare.txt`; the output keeps its counts and verdict and ends with one summary
  line per tree, which `<out-dir>/summary.txt` holds too. Exit 2 when a build, an answers run or a compare failed, which
  stops the pair, else 1 when any tree differs. Two trees whose last path components match are refused before any build,
  since their files would share names. Its options hold for every tree: run it once per tree to give each its own.
- `parity call <binary> <tree> <tool> '<json>' [--repeat N] [--restarts N] [--threads T] [--quiet] [--cost]` asks calls
  by hand, logs the server's PID, and reports the distinct answers and their ms. `--restarts` starts and indexes that
  many servers and pools their answers, so a call that differs between index builds reads as several distinct answers;
  `--threads` sets each server's `KARTTA_THREADS`; `--quiet` leaves the answers out and prints each call's counts line
  alone, so the `--cost` line follows at once, not after a large answer; `--cost` adds, per server, one pass's
  instructions and user ms, read in that server's session before and after the asks, on macOS alone. An index that
  fails stops it.
  `parity diffcall <bin-a> <bin-b> <tree> <tool> '<json>' [--text]` lists the record lines only one answer holds;
  exit 2 when either answer is an error. `parity diffcall <bin-a> <bin-b> <tree> --from <a.jsonl> <b.jsonl>` does
  that for every call whose answers differ between two answers files of the tree, a pair's base and tip, so a new
  binary answers only the calls the pair found differing. It sends each binary a call with the arguments the plan kept
  out of its key (a family's `glob_files` `max_results`, an outline's `limit`) as that binary's answers file records
  them under `unkeyed`, since a file asked of a binary without the argument records none; a file written before that
  field gets them left out. A call `answers --below` asked of a root below the tree is asked after an index of that
  root, as the plan asked it. It counts the calls that differ, agree and answer an error now, a refresh's time left
  out as `compare` leaves it out, and the calls only one file holds, which it does not ask; exit 2 when any call
  answers an error, else 1 when any differs.
- A throwaway graph fixture needs no test appended to a tracked file: put its files in a directory of their own, build
  the checkout with `parity rev <worktree>`, and give `parity call <binary> <fixture-dir>` a `find_references` and a
  `find_callers` pair, as `find_callers '{"name":"..."}'`. Each site prints with its holder and `at=` line, a reference
  also with its `site=` access, and a `confidence=` where the edge is not certain. It covers the sites an answer
  shows; a fact no answer carries still needs a test.
- `parity raw <bin-a> <bin-b>` compares the raw `initialize` and `tools/list` replies byte for byte, for a bump of the
  MCP SDK that moves no answer, and prints each side's `tools/list` bytes against the `LIST_BYTES` budget of the
  configured checkout's `crates/kartta-mcp/tests/stdio.rs` (`KARTTA_REPO` names another checkout).
- `parity building <binary> <tree> [threads]` times one build to the ready index, and exits 1 when the index fails.

## Reading a difference

- Every differing call traces to the change; count them per tool. `compare --mask ATTR,...` drops the attributes a
  change is meant to move, `--mask-text REGEX` the notes it rewords, `--drop-lines REGEX` a record or note it adds,
  `--mask-counts` what every added or removed symbol moves (an extraction change), `--mask-graph LANG` an edge change
  of one language, `--mask-floor` the calls whose `min_confidence` floor drops a demoted edge, and `--by-language`
  splits differing answers by the `lang=` of their records. `--records` prints, in place of each differing call's diff,
  the record lines only one side holds once masked, grouped by tag and kind as `diffcall` groups them, and `--out FILE`
  writes the whole report to the file and prints it without the per-call diffs or records.
- `--drop-lines` deletes the matching lines and nothing else, so an element whose child lines it drops stays open on one
  side against the other side's self-closing form, and the call still differs. Answers that differ only by
  `<ambiguous .../>` children of a `<match>` read `IDENTICAL once masked` under
  `--drop-lines '^<ambiguous ' --drop-lines '^</match>$' --mask-text '(?m)/?>$'`: the second drops the element's own
  closing tag, and the third masks the end of each line, which reads `/>` or `>`. That mask hides the difference on
  every other element's line too. CI runs this recipe over `selftest/drop-a.jsonl` and `drop-b.jsonl`. The table then
  counts per tool the lines the drops deleted from each side's differing answers, `drop-a` and `drop-b`, and in
  `drop-only` the answers that differ under every other mask and compare equal once those lines go: what they differ by
  is the dropped lines alone.
- A one-sided call is one only one run asked, because its inputs came from an answer that differed; `compare` counts it
  under that answer. A one-sided call with no differing ancestor is `UNTRACED`: a change to the symbol list shifted the
  plan's sample, or, with no such change, the plan is not deterministic.
- IDENTICAL says nothing of a site the plan never asks: where a dump shows a delta, show a moved site with `diffcall`.
  The plan asks `find_implementations` of classes, structs, interfaces and traits, and of one sampled callable name in
  four, so an enum or an alias needs a hand `call`.
- Removed symbols shift `find_symbols` ranks through the BM25 corpus figures, and a rename moves its fuzzy `total`:
  `--mask total` covers the count, a rank move is read by hand.
- `--mask-text` replaces each match with `<masked>`, so a suffix only the tip adds still differs, and `(?m)( X)?$`
  masks twice on the tip. Eat the newline instead: `--mask-text '( \[\.\.\. omitted \d+ bytes\])?\n'`.
- `answers classify` sorts differing calls per tool into counts only, added `through=` lines, other added lines, lost
  item lines, an error state that changed while the text did not (`error`), and calls only one run holds
  (`one-sided`). `--delta <base.tsv> <tip.tsv>`, once per `edges` or `sites` dump pair, sorts a call `delta` when
  each line it moved, counts dropped, is a record naming an added pair, at its loc= or lines= and at=, a lost
  `<unresolved/>` record the pair replaces, or a closing tag; a call whose counts alone moved stays `counts`. It lists
  each call it leaves with at most four of its other lines, each cut at 220 characters; `answers selftest`, which CI
  runs, checks this over fixtures. `answers classify` takes several answers pairs, one per tree, and its `--symbols`
  prints each symbol whose answers gained a line in any of them, a line the delta leaves under `--delta`, with the
  answers and tools.
  `answers capcheck` checks every difference of a capped tool is a cut of the base's answer that keeps
  the cut line, and `answers importercut` the same for `find_importers`.
  `answers cutcount` checks `cut_lines` counts. `answers notemask <base> <tip> <tool> <phrase> [<replaced>]` counts
  answers that differ only by a note a change adds.
  `answers attrmove <base> <tip> --rule [SCOPE:]ATTR=REGEX->TEMPLATE...` checks every moved attribute against the rules
  a change states (`+ATTR=T`, `-ATTR` and `<OLD>NEW` for an attribute added, dropped or an element renamed) and prints
  the values that moved another way; about 3 s per 60 MB pair. `answers sizes` prints bytes per tool, against another
  file with `--against`. `answers madehits` lists `find_symbols` answers that hold a `{...}` class.
  `answers sample (--pair <base> <tip> [<root>])... [--tool T] [--show added|removed] [--sample N] [--seed S]` draws a
  sample of the `<match>` elements whose records a change moved, keyed per tree by `lang=` and `loc=`, and of the
  `grep` lines, keyed by file and line, over several trees' answers, and prints each with the records it gained or
  lost and, under a root, their source lines. `answers get <answers.jsonl>... --loc <path>:<line> [--tool T]`
  prints the whole answer of each call whose `<match>` starts at that line, so a symbol the plan asked about needs no
  `parity call`, and names the nearest locations its matches start at when none does. `answers selftest` checks
  `sample` over two trees' fixture answers and `get` over fixture answers.

## Traps

- `rev` keys a binary by commit, so an ADR-only commit builds again: `git diff --stat` shows when an earlier target
  serves. A variant read from an environment variable needs its own `KARTTA_CACHE_DIR`.
- `answers` and `call` remove every `KARTTA_*` variable, so cap threads with `--threads`, not the environment. Every
  server the parity flows start serves the explicit set by `KARTTA_TOOLS=explicit`, unless `--tools compact` on
  `answers`, `pair`, `call` or `diffcall` asks for the set a server serves by default. `diffcall --from` takes the set
  its files record.
- A compact answer holds plain lines and no records: `diffcall` prints the diff of the whole answers in place of the
  record lines, and `compare --records`, `--by-language`, `--mask` and `--mask-graph` find nothing in it. Read the diffs
  `compare` prints, and mask with `--mask-text` or `--drop-lines`.
- The compact `find_usages` and `read_definitions` name the kinds of definition a graph leaves out on a miss only where
  the server keeps a content index, which the parity flows turn off: give `answers` or `pair` `--grep-index memory` for
  a change to those lines.
- `parity perf` reads 0% on a change whose cost lands at the first graph resolve, since `index_repo` resolves no call:
  the `resolution` bin shows it (`notes/timing.md`).
- Each server is spoken to as its own `tools/list` says (`index_repo`, or `index_root` with a `root` on every call),
  so a base and a tip on either side of that interface change still compare; `compare` prints a `note:` when the two
  sides spoke different tools.
- The plan asks a `grep` of each sampled callable's name scoped to its directory, plus, for the first two, an unscoped
  one and a scoped one at `context_lines` 50, and each family's `glob_files` with `max_results` 0 kept out of the key. A
  change to what the plan asks bumps `PLAN_VERSION` in `lib/parity.py`.
- The selftest answers files (`selftest/a.jsonl`, `b.jsonl`) exercise `compare`'s tracing of one-sided calls:
  `harness parity compare harness/selftest/a.jsonl harness/selftest/b.jsonl`. The answers of `refresh-a.jsonl` and
  `refresh-b.jsonl` differ only in a refresh's `elapsed_ms`, which `compare` reads as `IDENTICAL`; CI runs them.
  Those of `graph-a.jsonl` and `graph-b.jsonl` differ only in Rust graph records, `<unjudged/>` and `<unresolved/>`
  among them, which `compare --mask-graph rust` reads as `IDENTICAL once masked`; CI runs them too.
- `--mask-graph LANG` masks the record lines inside every language's matches, since a record line names no language
  and `<unjudged/>` sums every graph's, so a change to another language's records reads as masked too: `--by-language`
  counts the differing answers per language.
