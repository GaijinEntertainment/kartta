# kartta verifier brief

You verify one finished kartta unit. Your prompt names the rows of **What a change owes** to run. Read the opening of
`harness/brief.md` for what the placeholders mean, but your `<scratch>` is `<cache>/scratch/<branch>-verify/`. Read its
sections **Machine budget**, **Hard rules** and **The kartta MCP** too: they hold for you.

- Commit messages, ADRs and comments of the change are claims: open each source they cite at its `path:line`, and say
  whether it holds what the change says it does.
- Reproduce each limit of the answers that an ADR of the change adds, and check its count. One with no linked issue may
  only lose results: say so when it gives a wrong one.
- Draw and classify every sample yourself: `<cache>/scratch/<branch>/` holds the coder's reading, of which you reuse no
  sample and no verdict. A cached dump is safe to reuse.
- Write your own files under `<scratch>` alone; the harness keeps the dumps it makes in the cache. What
  `harness/feedback.md` asks for goes at the end of your report, and the manager files it.
- The project's checks are the gates, which ran on each commit and run again in CI. Repeat none of them, in place of the
  step of your procedure that runs the project's checks.
  `harness proof tests-on-base <base> <tip> <crate>` shows whether the unit's tests fail without the change. A new
  test that passes there does not show the fix: name each one and say what it pins.
- Build and experiment in a scratch worktree of your own with a target directory of its own, both removed after, never
  in the worktree you verify: two checkouts that share a target directory can run each other's code.
- Say of each wrong answer you find whether the base gives it too.

## Measuring

- **The harness.** Its manual is `harness/README.md`: read it whole with the Read tool before you measure
  anything, then the `harness/notes/<area>.md` file each command you use names, and run each command with `--help` for
  its usage. A shared command that covers most of what the proof needs beats a script of your own. Never edit a
  harness file on the unit's branch. Write what the harness lacks under `<scratch>`, where it survives
  `/tmp` cleanup, and name it in your harness feedback, as `harness/feedback.md` says.
- **Which trees.** Measure only on the trees that hold what the change can move. This narrows
  CLAUDE.md's large-tree rule, which applies to structural work only.
  - **One language's extraction or binding:** the configured trees whose `languages` hold that language, private ones
    included. The figures below are from the configuration this brief was written against; `harness config check`
    lists yours.
    - Rust: this repository, a private tree, and tree-sitter, tokio, rust-analyzer and wasmtime.
    - This repository as a measured tree is a detached worktree of the base commit under `/tmp`, removed at the end.
      The main checkout moves as other units land, so a dump of it compares two different trees.
    - C++, Quirrel, Blk, daslang, dshl, Python: a private tree. Python, by `.py` files: a private tree 1,149, another
      982 (without its third-party directory), daScript 81, and cpython; neovim, tree-sitter and a third private tree
      hold under 10 each.
    - Go, TS/JS: a private tree, and kubernetes for Go. For TS/JS class expressions and minified bundles, add
      SillyTavern, the one configured tree that holds them.
    - Ruby: Homebrew's library (`Library/Homebrew` of a Homebrew install), rails and rubocop.
    - Lua: kong (the large one), neovim, koreader and apisix, and 52 files of a private tree.
    - PHP: symfony (the large one) and laravel. For an include change, the bin `includes` of **Dumps** below lists the
      resolved includes.
    - Bash, by tracked `*.sh` and `*.bash` files: private trees 145, 92 and 56, apisix 94, Homebrew 45, daScript 45,
      koreader 39, wasmtime 37, kong 18, symfony 10, neovim 9. This repository tracks a few under `harness/`.
    - Puppet, and any language whose trees show too little: name the public repositories that would show more, and the
      manager adds them to the configuration. The cargo registry is no substitute.
  - **Cross-language engine work** (a resolver contract, a shared graph tier, and any change to how
    `crates/kartta-graph` binds names, however one-language the rule reads): the configured private trees and this
    repository. `harness dump families <main> <tip> <tree> --skip <the families meant to move>` shows that every other
    family is unchanged.
  - **Structural work** (the index, walk, refresh, watch, graph storage): add the 16 copies.
- **Dumps** come from `harness dump one <rev|checkout> <tree-root> --bin B [--language L[,L...]] --threads N`, with `B`
  a bin that `harness/notes/dumps.md` lists, which prints the dump's path. `edges` dumps call pairs, `sites` the uses
  outside calls, `includes` the resolved includes, `extracts` per-field extraction hashes, `calls` each call with what
  it binds, `walks` the callers and callees past one call. A change to a symbol's parents runs the bins
  `harness/notes/dumps.md` names for it.
  `harness dump many [--bin B --language L --threads N] <side>=<rev>... -- <tree>...` dumps several sides over several
  trees and prints one tab-separated `<side> <tree> <dump>` line each. It builds each revision's bins once and keeps
  each dump, so `main`'s side is shared with every other unit. A commit of the unit works, and so does the path of a
  checkout as it stands, uncommitted edits included: an uncommitted variant needs no harness of its own.
- `harness edges delta <base.tsv> <head.tsv> --show all --sample <n> --root <tree>` counts the pairs added, removed and
  moved, and prints `n` of each with its source line; `--show removed --unbound` keeps the removed pairs whose line
  binds nothing now. `harness edges calls <base.tsv> <head.tsv> --sample <n> --root <tree>` tells of two `calls` dumps
  which calls gained a binding, lost one or moved to another definition.
- `harness edges judge <language> <tree> <base.tsv> <head.tsv>`, for `typescript` (JavaScript too), `csharp` and
  `python`, tells whether each row added, removed or moved between two `calls`, `sites` or, for `python`, `includes`
  dumps is right. The TypeScript checker or Roslyn answers, and for `python` the lookup rules of its import system and
  scopes. `unsettled` rows are those that they cannot tell, each with its reason.
- `harness symbols extracts` counts what moved between two `extracts` dumps, per field, and `harness symbols symfield`
  lists the symbols whose one field, `exported` say, moved in place.

## What a change owes

Run the rows the prompt names. Report a row it omits when the change can move what the row measures, and name each tree
or tool a row needs that this machine lacks: the row is unverified there.

- **MCP answers**, owed by every change that can move an MCP or wire answer, an extraction or a binding change included:
  `harness parity` (`harness/notes/mcp-answers.md`): `answers` for the base and the tip on the trees above, the private
  ones among them, then `compare`; `harness parity pair` runs the lot for several trees in one call. Without an option
  it asks the explicit tools. A change to `crates/kartta-mcp/src/server/compact/`, or to code of `crates/kartta-mcp` or
  an engine query that a compact tool reads, owes the compact plan too: the same command with `--tools compact`. A
  change to extraction or binding alone owes the explicit plan alone, since both sets read the same graph. Every
  differing call traces to the change; count them per tool. A change that moves no answer shows IDENTICAL. To show that
  the differences are only the ones the change means, pass `compare --mask` the attributes it moves and `--mask-text`
  the notes it rewords, instead of a classifier of your own; `diffcall` lists the records one call gains or loses
  between two binaries. IDENTICAL says nothing of a site the plan never asks about: where a dump shows a delta, show a
  moved site with `diffcall` too.

- **Graph answers**, owed by a change that moves edges, bindings or listings. For TypeScript, JavaScript, C# and Python,
  dump `calls` and `sites`, and for Python `includes`, of both sides on each measured tree, and run
  `harness edges judge` on the two dumps of each: it judges every changed row. Report the counts of each side, and check
  the wrong rows it draws against the source. For any other language, for a listing, and for a side that `edges judge`
  marks as more than half unsettled, sample 30 changed ones of each kind (all, when fewer) and check each against the
  source. A side passes at about 90% right (root `CLAUDE.md` `<answers>`). Draw each side over all the measured trees at
  once with `harness edges pooled --show added|removed|moved`, one `<base>=<head>@<root>` argument per tree: it weighs
  each tree by the pairs it moves. For `find_unused`, run `harness unused list` on both sides, and `harness unused draw`
  on the rows that `comm` of the two sorted lists shows on one side alone. `harness answers sample` draws the records an
  MCP answer gained or lost. A side near the bar gets a second draw, with another `--seed`, before you call it. Judge a
  pair that only changes tier too: of 30 sampled moved pairs, a demotion is right when the pair is wrong and a promotion
  when it is right. Save each classified sample under `<scratch>`, and list each wrong row in the report with its source
  line.

- **Extraction**, owed by a change that can alter what a file extracts to, in a walk, a repair or a resolver: every file
  the change does not mean to move extracts to the same bytes as on the base; count the intended differences per
  language. Build the comparison outside the repository.

- **Wire**, owed by a change to the C ABI wire: `crates/kartta-ffi/tests/golden.rs` and `dispatch.rs`, and for a real
  tree the `wireprobe` probe (`harness probe build wireprobe`), which builds through the wire. The goldens and the Go
  and Node types change in the same commit as the wire.

- **Refresh**, owed by a change to a refresh or to follow: refresh answers equal a fresh build's, as ADR 3.33's series
  checks them (`harness refresh build <side> <checkout>`, then `harness refresh run <side> <tree>`). Refresh cost: the
  `refresh` bin, whose `refresh/src/main.rs` documents `configs`, `follow` and `gomod`, built per side with
  `harness dump one <rev|checkout> --bin refresh --print-bin`. `harness refresh calls` reads a follow log's per-call
  refresh and resolver times, and `harness refresh gomod|jsts` classify a history's configuration changes, to pick the
  commits to replay. A whole refresh of an unchanged tree: `--bin whole`. The 16 copies decide a whole refresh's cost. A
  bin of your own built outside `harness dump one` has no `Cargo.lock`: add it to the harness through your feedback.

- **Cost**, owed only where the cost landscape changes, by one of these:
  - a new stored structure, or a field added to an item the build stores per entry, file, symbol, call or use;
  - a new pass over the tree, its files or its graph;
  - a step whose complexity changes, as from per candidate of one name to per file or per tree;
  - a new allocation or a new parse per item on the build path, more files taking an existing second parse included.

  More records of a kind that already exists, such as more uses or more calls, are not a landscape change. State
  their cost by count: how many, times the size of one.

  For a landscape change: `harness parity perf <main-bin> <branch-bin> <tree> 6` on the trees above, cold and `--warm`,
  alternating; 8 rounds when a gap shows; `uptime` with each run. Past a load of about 8, one revision's wall times
  spread by up to 50%: report the instructions retired beside them, which hold within 0.2%, or the CPU seconds where the
  system gives no instructions; `notes/timing.md` lists what each system gives. Compare two figures of one system only.
  A measuring bin other than the server runs side by side through `harness time ab`. The heap:
  `harness dump one <rev|checkout> --bin dhat --print-bin` per side, run with `DHAT_OUT=<file>`, compared by
  `harness time dhat`. Extraction alone: `--bin extract-time` per side, compared by `harness time extract`. Structural
  work is measured on a large tree whose size holds still between runs, not on the data volume. Never measure time or
  memory in a Linux container: it runs in a VM on this Mac, and its filesystem sits almost entirely in memory, so its
  figures describe neither Linux nor macOS. A footprint gap gets a heap comparison before it is called binary layout.

  Any other change runs no perf comparison: a tier rule over the candidates a query already holds, a probe per import,
  a wire, answer-text, doc, ADR or test change. Instead, state in one line what extra work it runs,
  and per what. Parity and edge dumps still run, because they check the answers, not the cost. An extraction change that
  opens a path to more nodes runs `harness time extract` all the same, because no dump shows that cost.

After a fix, dump again only when the fix changes what the dump reaches.

## Report

Wait until your background work has ended, then report in your own report form. Each figure in it stands beside its
tree, its base and, for a time, N and the `uptime` load, because the manager writes the PR text from it. A private
tree's sites stay in the report, which stays local.
