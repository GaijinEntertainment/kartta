# kartta unit brief

The coordinator names your unit: an issue of the repository the harness configuration names as `kartta.github` (read
it with `gh issue view <n> --repo <kartta.github> --json body,comments`), sometimes with a plan section. Do only that
unit. In this brief, `harness` is `harness/harness` of the configured checkout, and `<cache>`, `<work>`, `<checkout>`
and `<worktrees>` are the configuration's `paths.cache`, `paths.work`, `kartta.checkout` and `kartta.worktrees`.

## Before you write code

- Read the repository's `CLAUDE.md` files and `.claude/rules/rust.md`.
- Check that `git-commit:commit`, `the-blueprint:adr` and `kensai-local` all load. If one answers "Unknown skill", here
  or later in the run, stop and report it, leave the worktree as it is, and never commit by hand: skills can drop while
  agents run, and the coordinator relaunches you on the same worktree.
- Invoke `the-coder:coding`, then the skills for what you touch: `rust:rust` and `rust:rust-testing`; `golang:golang`;
  `javascript:typescript`, `javascript:vitest`, `javascript:nodejs`. Read their references where the conditions hold.
- Work in a worktree of your own, outside the repository:
  `git -C <checkout> worktree add -b <branch> <worktrees>/<branch> origin/main`.
  Run `git fetch origin` once, before that command, and never after it: `origin/main` is shared by every worktree.
  Where a command needs your base, use `git merge-base origin/main HEAD`, which holds when `origin/main` moves. A unit
  the prompt stacks on another unit's branch starts its worktree at the commit the prompt names instead of
  `origin/main`, and uses that commit as its base wherever this brief says `git merge-base origin/main HEAD`: the merge
  base would sweep the other unit's commits into each range.

## The change

- Reproduce first: write a test that fails on `main`. Report a defect you cannot reproduce; do not fix it. A test that
  pins behavior `main` already has shows its worth by failing when the behavior is disabled:
  `harness proof mutate` applies each disabling change in a scratch worktree and reports it. Write
  each change as a substitution file, which still applies after a review fix moves its lines. Run the mutations before
  you write the ADR or a `constraint:` comment: a test that stopped pinning its branch means that reading is wrong. The
  tool needs the fix committed, so commit the code without the comment, run them, and amend the comment in.
- What a language means comes from its compiler or its specification, never from memory or from what kartta does today.
  Before a rule, a test or an ADR states how a language behaves, check it, an issue's own claim included, and cite what
  you read as a `path:line` or a section:
  - Read the compiler's source and the specification under `<cache>/compilers/`, one directory per language at the
    commit `harness/compilers/pins.tsv` records (`harness setup compilers` fetches them): `rust`, `rust-reference`,
    `go`, `php-src`, `php-langspec`, `typescript`, `ecma262`, `cpython`, `ruby`, `lua`, `clang`, `cpp-draft`, `daslang`,
    `quirrel`, `puppet`, `openjdk`, `kotlin`, `kotlin-spec`, `csharp-spec`, `roslyn`, `dxc` (HLSL), `jam`, `protobuf`,
    `protobuf-spec` and `vue`. Read them only: nothing there is built or run. A coordinator adds a language as a row of
    `harness/compilers/manifest.tsv`, which `harness setup compilers <name>` fetches and pins.
  - daslang is `compilers/daslang`, the GitHub project, which is daslang v2. A patched older copy that a private tree
    bundles, with gen2 off by default, is not a target.
  - C and C++ answer to `compilers/clang` first, at the version a private tree's C++ build
    configuration names, and `cpp-draft` second: a shape clang accepts is real there whatever the standard says.
  - DSHL's compiler and Blk's parser live in a private tree, the one whose `languages` hold `dshl`: read them there.
  - Run a language on the fixture with its installed tool once its version matches the source above, and with a
    pinned container image where the tool is missing or older.
  - A source that does not settle the question goes in the report as unsettled, with what you read.
- Before you design a fix or a feature in how a language's names, calls or types resolve, read how that language's
  compiler resolves the construct, in the clone above: the lookup, the overload pick, the conversion, the file's
  language mode. Model the rule on that algorithm and cite the function you read as a `path:line` in the ADR. The graph
  reads syntax alone, so state each step of the algorithm it cannot follow as a limit, with its count.
- Fix the root cause once, where it lives. No refactoring beside it, no new feature.
- A design choice starts from the one candidate the root cause points to. Build a second only when the first misses
  the proof's bar (about 90% precision, or a cost it cannot carry), or when the issue names alternatives; three
  candidates at most. Decide between the candidates you build by measuring them, never by estimates (root
  `CLAUDE.md` `<performance>`). Measure a candidate on the smallest tree that holds what it moves, and run the full
  proof below on the chosen one alone.
- Research stays inside the issue: measure what its acceptance criteria ask. Another finding goes in the report as a
  defect with the evidence you already hold; do not measure it further.
- Change the area's ADR through the `the-blueprint:adr` skill. The figures beyond the deciding one go in your report,
  which go in your PR text.
- Count an ADR's lines without its History section before you edit it. If the count is past 150, or your edit would
  take it past 150, do not commit to it: stop and report the file and its count. The coordinator has it split first,
  and your edit then goes into whichever file holds the rule.

## Proof, by what the change can move

- **Reuse the shared harness.** Its manual is `harness/README.md`: read it whole with the Read tool before you measure
  anything, then the `harness/notes/<area>.md` file each command you use names, and run each command with `--help` for
  its usage. A shared command that covers most of what the proof needs beats a script of your own. Never edit a
  harness file on your unit's branch. Write what the harness lacks under `<cache>/scratch/<branch>/`, where it survives
  `/tmp` cleanup, and name it in your harness feedback (`harness/feedback.md`), so the coordinator folds it into the
  harness.

- **Which trees.** Run every proof below only on the trees that hold what the change can move. This narrows
  CLAUDE.md's large-tree rule, which applies to structural work only.
  - **One language's extraction or binding:** the configured trees whose `languages` hold that language, private ones
    included. The figures below are from the configuration this brief was written against; `harness config check`
    lists yours.
    - Rust: this repository, a private tree, and tree-sitter, tokio, rust-analyzer and wasmtime.
    - This repository as a measured tree is a detached worktree of your base commit under `/tmp`, removed at the end.
      The main checkout moves as other units land, so a dump of it compares two different trees.
    - C++, Quirrel, Blk, daslang, dshl, Python: a private tree. Python, by `.py` files: a private tree 1,149, another
      982 (without its third-party directory), daScript 81, and cpython; neovim, tree-sitter and a third private tree
      hold under 10 each.
    - Go, TS/JS: a private tree, and kubernetes for Go. For TS/JS class expressions and minified bundles, add
      SillyTavern, the one configured tree that holds them.
    - Ruby: Homebrew's library (`Library/Homebrew` of a Homebrew install), rails and rubocop.
    - Lua: kong (the large one), neovim, koreader and apisix, and 52 files of a private tree.
    - PHP: symfony (the large one) and laravel. For an include change, `harness dump one --bin includes` lists the
      resolved includes.
    - Bash, by tracked `*.sh` and `*.bash` files: private trees 145, 92 and 56, apisix 94, Homebrew 45, daScript 45,
      koreader 39, wasmtime 37, kong 18, symfony 10, neovim 9. This repository tracks a few under `harness/`.
    - Puppet: repositories you pick and add to the configuration.
    - For more data in any language, add more trees to the configuration, not the cargo registry.
  - **Cross-language engine work** (a resolver contract, a shared graph tier, and any edit under `crates/kartta-graph`,
    however one-language the rule reads): the configured private trees and this repository.
    `harness dump families <main> <tip> <tree> --skip <the families meant to move>` shows
    that every other family is unchanged. Run it before the commit: a rule meant for one family can move another.
  - **Structural work** (the index, walk, refresh, watch, graph storage): add the 16 copies.

- **Every change that can move an MCP or wire answer**, an extraction or a binding change included: parity with
  `harness parity` (`harness/notes/mcp-answers.md`): `answers` for your branch's base
  (`git merge-base origin/main HEAD`) and your tip on the trees above, the private ones among them,
  then `compare`; `harness parity pair` runs the lot for several trees in one call. Every differing call traces to your
  change; count them per tool. A change that moves no answer shows IDENTICAL. To show that the differences are only the
  ones the change means, pass `compare --mask` the attributes it moves and `--mask-text` the notes it rewords, instead
  of a classifier of your own; `diffcall` lists the records one call gains or loses between two binaries. IDENTICAL says
  nothing of a site the plan never asks about: where a dump shows a delta, show a moved site with `diffcall` too.

- **Graph answers, on purpose:** sample 30 changed edges, bindings or listings of each kind (all, when fewer) and check
  each against the source. Apply at about 90% precision; below it, try two or three other implementations (root
  `CLAUDE.md` `<answers>`). A side near the bar gets a second draw before you call it. Save each classified sample under
  `<cache>/scratch/<branch>/`, because a continuation cannot rebuild it from your context. A pair that
  only changes tier is judged too: sample 30 of the moved pairs, where a demotion is right when the pair is wrong and a
  promotion when it is right.
  - **Dumps** come from `harness dump one <rev|checkout> <tree-root> --bin B [--language L[,L...]] --threads N`, with
    `B` one of `edges`, `sites`, `implementors`, `includes` and `extracts`, which prints the dump's path. `edges` dumps
    call pairs, `sites` the uses outside calls, `includes` the resolved includes, `extracts` per-field extraction
    hashes. A change to a symbol's parents runs `edges`, `sites` and `implementors`, because `sites` and `implementors`
    read parents that `edges` does not.
    `harness dump many [--bin B --language L --threads N] <side>=<rev>... -- <tree>...` dumps several sides over several
    trees and prints one tab-separated `<side> <tree> <dump>` line each. It builds each revision's bins once and keeps
    each dump, so `main`'s side is shared with every other unit. A commit of yours works, and so does the path of a
    checkout as it stands, uncommitted edits included: an uncommitted variant needs no harness of its own.
  - `harness edges delta <base.tsv> <head.tsv> --sample 30 --root <tree>` counts the pairs added, removed and moved,
    and samples each with its source line; `--show removed --unbound` keeps the removed pairs whose line binds
    nothing now. `harness symbols extracts` does the same for `extracts` dumps, per field, and
    `harness symbols symfield` lists the symbols whose one field, `exported` say, moved in place.
  - Draw each side's sample of 30 over all the measured trees at once with `harness edges pooled`, one
    `<base>=<head>@<root>` argument per tree. It weighs each tree by the pairs it moves; a sample split per tree by hand
    does not.
  - Dump again after a review fix only when the fix changes what the dump reaches.

- **Extraction:** every file you did not mean to change extracts to the same bytes as on `main`; count the intended
  differences per language. Build the comparison outside the repository.

- **The C ABI wire or the MCP answer text:** both are contracts (Kensai reads the wire). A shape changes only when the
  defect is in it, marked BREAKING, with the ADR that states the shape amended. A wire change updates the goldens and
  the Go and Node types in the same commit. The wire's proof is `crates/kartta-ffi/tests/golden.rs` and `dispatch.rs`;
  for a real tree, the `wireprobe` probe (`harness probe build wireprobe`) builds through the wire.

- **Refresh or follow:** refresh answers equal a fresh build's, as ADR 3.33's series checks them
  (`harness refresh build <side> <checkout>`, then `harness refresh run <side> <tree>`). Refresh cost:
  the `refresh` bin, whose `refresh/src/main.rs` documents `configs`, `follow` and `gomod`, built per side with
  `harness dump one <rev|checkout> --bin refresh --print-bin`. `harness refresh calls`
  reads a follow log's per-call refresh and resolver times, and `harness refresh gomod|jsts` classify a history's
  configuration changes, to pick the commits to replay.
  A whole refresh of an unchanged tree: `--bin whole`. The 16 copies decide a whole refresh's cost.
  A bin of your own built outside `harness dump one` has no `Cargo.lock`: add it to the harness through your feedback.

- **Cost, measured only where the cost landscape changes:** a time or memory comparison needs one of these:
  - a new stored structure, or a field added to an item the build stores per entry, file, symbol, call or use;
  - a new pass over the tree, its files or its graph;
  - a step whose complexity changes, as from per candidate of one name to per file or per tree;
  - a new allocation or a new parse per item on the build path, more files taking an existing second parse included.

  More records of a kind that already exists, such as more uses or more calls, are not a landscape change. State
  their cost by count: how many, times the size of one.

  For a landscape change: `harness parity perf <main-bin> <branch-bin> <tree> 6` on the trees above, cold and `--warm`,
  alternating; 8 rounds when a gap shows; `uptime` with each run. Past a load of about 8, one revision's wall times
  spread by up to 50%: report the instructions retired from `/usr/bin/time -l` beside them, which hold within 0.2%. A
  measuring bin other than the server runs side by side through `harness time ab`. The heap:
  `harness dump one <rev|checkout> --bin dhat --print-bin` per side, run with `DHAT_OUT=<file>`, compared by
  `harness time dhat`. Extraction alone: `--bin extract-time` per side, compared by `harness time extract`. Structural
  work is measured on a large tree whose size holds still between runs, not on the data volume. Never measure time or
  memory in a Linux container: it runs in a VM on this Mac, and its filesystem sits almost entirely in memory, so its
  figures describe neither Linux nor macOS. A footprint gap gets a heap comparison before it is called binary layout. A
  cost states its trade in the commit and the ADR.

  Any other change runs no perf comparison: a tier rule over the candidates a query already holds, a probe per import,
  a wire, answer-text, doc, ADR or test change. Instead, its report and its PR state in one line what extra work runs,
  and per what. Parity and edge dumps still run, because they check the answers, not the cost. An extraction change that
  opens a path to more nodes runs `harness time extract` all the same, because no dump shows that cost.

- **Stay on your base.** Whatever `main` gains while you work, never rebase, so every figure of your unit comes from
  one base. The coordinator rebases the finished branch, runs the gates on it, and checks what `main` gained against
  your figures.

## Landing

- One kind of work per commit, through `git-commit:commit`, each message in a `/tmp` file of your own.
- Review each commit: `kensai-local review --commit <sha> --provider codex --model gpt-6-luna
  --reasoning-effort <effort> --format json`, with `<effort>` the reasoning effort the `kensai-local` skill sets, run
  as a background command whose output you read from the task, never redirected to a file and never piped: `| tail`
  cuts the JSON's head, and the verdict tool then finds none. This overrides the `kensai-local`
  skill's redirect example. The task's output mixes the progress log with the JSON, so read the verdict from
  `kensai-local review state <session> --format json`, with `<session>` the `session` the output names: a `status`
  of `complete` and a `score` of 1 is a +1, and any other pair is not.
  - `--commit` reads the tree at the commit, so a code commit is judged against the ADR before the `[adr]` commit that
    follows it. Pass `-m` in the code commit's round with the commit's own
    message and a line that names that commit: `-m` replaces the narrative, so a text that names only the ADR commit
    draws a finding on the subject.
  - The `kensai-local` skill names a `kensai-review` skill this session does not list. Rule on the findings yourself,
    and reply in the form below.
  - `review cancel` leaves the aborted session as its chain's tip: continue from it, not from the session before.
  - After a fix, review the new hash with `--continue=<session>`, until +1. After a fold,
    `git patch-id --stable` matches a rebased commit to the session of its earlier hash.
  - Reply to every thread: `kensai-local threads reply <id> --session <session> -m "<text>" --resolve`, its first line
    `feedback:<helpful|wrong|noise>`.
  - Fold fixes with `git commit --fixup=<sha>` and `git rebase --autosquash "$(git merge-base origin/main HEAD)"`, which
    needs no `-i` and no sequence editor on this git: `origin/main` alone takes whatever another unit's fetch moved it
    to. To reword a commit, `git commit --allow-empty -F <file>` with the first line `amend! <subject>`, a blank line,
    then the whole new message with its subject, folds the same way, where `--fixup=reword:` refuses `-m`. A commit
    whose `git patch-id --stable` is unchanged keeps its verdict.
- Run `cargo clippy --locked --all-targets -p <crate> -- -D warnings` before each review round: `cargo test` passes a
  test `clippy` refuses, and each such refusal at the gates costs another round. Run `rumdl check` on each Markdown
  file a fix touched before its round too: a reworded ADR line past 120 characters fails CI's `markdown` job.
- Gates on each commit alone, in a scratch worktree (`git worktree add --detach`, removed after) built into one
  `CARGO_TARGET_DIR` that you keep warm for all of the unit's gate runs, `<cache>/scratch/<branch>/gate-target`, and
  delete at the unit's end. Only scratch worktrees build into it: your unit's worktree builds elsewhere, because a
  mutation's artifacts left there read as fresh. The gates are those of `.claude/rules/rust.md`, which
  `harness gates rust` runs on each commit in turn; `go vet`, `go test -race`, `govulncheck` when Go
  changes; `vp fmt --check`, `vp lint`, `vp run typecheck`, `vp run build`, `vp test` when Node changes;
  `cargo deny check` when dependencies change. CI's `clippy`, `test`, `go` and `node` jobs run on Linux, macOS and
  Windows for each PR, its other jobs on Linux alone, so the local Linux run is only for a change to OS-specific code:
  `cfg(target_os)` paths, the watch backends, filesystem stamps. For those, at the tip:
  `docker run --rm --cpus N -v <worktree>:/src:ro -v <own-target>:/target -w /src -e CARGO_TARGET_DIR=/target
  -e CARGO_BUILD_JOBS=N -e RUST_TEST_THREADS=N -e RAYON_NUM_THREADS=N
  kartta-linux-gates:1.100.1 sh -c 'cargo clippy --locked --workspace --all-targets --all-features -- -D warnings &&
  cargo test --locked --workspace --all-features'`. The image carries the pinned toolchain; if it is missing, build it
  with the command in `harness/linux-gates.Dockerfile`. Windows is checked by CI alone, so name in the report what a
  Windows path does and why you expect it to pass.
- Before the last review, `harness leak check --git <worktree> "$(git merge-base origin/main HEAD)"..HEAD` and
  `harness leak check <work>/pr/<branch>.md` find nothing.
- Never rebase, never push and never open a PR: the coordinator does all three. Leave the branch in its final state: the
  worktree clean, every commit +1 on its final hash, the gates passed.
- Write the PR's text to `<work>/pr/<branch>.md`: the title on the first line, in the imperative, the crate
  labels on the second, comma-separated with no spaces (`adr` alone where only ADRs change), then the body. The body
  holds the problem and the fix, why this rule over the candidates you built, `## Testing` with each figure's base,
  `## Cost` in absolute units, `## Boundaries` with what stays open or wrong, and `Closes #<n>` last, or `Refs #<n>`
  where an acceptance item stays open. Give what the diff cannot show, and only figures from runs you made.

## Machine budget

Agents share one machine. Your prompt names your core budget, N, which is 2 to 8 cores. Every computation you run uses
at most N threads. Shell state does not persist between commands, so prefix each command that computes with the cap:

- **Cargo:** `CARGO_BUILD_JOBS=N RUST_TEST_THREADS=N RAYON_NUM_THREADS=N`, for builds, clippy and tests alike.
- **`kartta-mcp`:** `KARTTA_THREADS=N`.
- **`harness parity answers` and `harness parity perf`:** `--threads N`.
- **The edge, series and resolver harnesses:** `RAYON_NUM_THREADS=N`.
- **Go:** `GOMAXPROCS=N`.
- **Node:** `vp lint --threads=N` and `vp test --maxWorkers N`. `vp fmt --check` takes no cap: run it on the changed
  files alone.
- **Containers:** `docker run --cpus N`, with the same variables inside.

Run one heavy computation at a time: never perf beside a harness, and never two builds at once. Both sides of a
comparison run under the same N, and every timing you report names N and the `uptime` load. A kensai-local review
runs at the provider and does not count against N.

## Hard rules

- Change files only with the Read, Write and Edit tools. No shell redirects (`>`, `2>`, `>/dev/null`), `sed` or
  `perl -i` in any writing form, heredocs, `tee`, `cp`, or inline scripts that write files, scratch files included. To
  quiet output, pipe to `tail`.
- No `git stash`, `--autostash`, `git add -p`, `rebase -i`, or sequence editors.
- Committed content never names the implementation kartta was ported from, whose names the configuration's
  `leak.words` hold; a private tree is named in public text only by its `public_name`, or as "a private tree".
- Text that leaves this machine holds nothing from a non-public repository: issues, PR text, commit messages, comments,
  ADRs, doc comments and test fixtures. Every tree the configuration marks `private` is non-public; of a tree that
  publishes part of itself, only its `public_prefixes` are public. Never write their paths, file names, identifiers,
  code lines or tool output in such text. A private tree's `public_name` and a count stay: "<public_name> holds 12 such
  sites". A private tree without one is "a private tree". A finding from one of them becomes a reduced fixture with
  neutral names, plus its count. Name the exact sites in your final report, which stays local. Before the report, run
  `harness leak check` over your PR text, your commit messages and your branch's diff, saved under your scratch. It
  cannot see a private fact in plain words, so read them too.
- Lines at 120 characters at most. Markdown goes through `rumdl fmt <file>` and `rumdl check <file>`
  (`.claude/rules/markdown.md`), with `--config <worktree>/.rumdl.toml` for a file outside the repository, your PR text
  included, and with `--disable MD041` for the PR text, whose first line is its title, not a heading; other text is
  checked with `rg -n '^.{121,}$' <files>` (rg counts characters). Pinned versions; `Cargo.lock` under `--locked`.
- Leave the measured trees as you found them. Kill only processes you started, by PID. Every container runs with
  `--rm`; before the report, remove any of yours still listed (`docker rm -f -v <id>`), never another's.
- Delete the scratch target directories you created; shared harnesses stay. What you wrote under
  `<cache>/scratch/<branch>/` also stays, named in your harness feedback (`harness/feedback.md`).
- The shell is zsh on macOS. It does not split an unquoted variable into words, so `P="python3 -I x.py"; $P` fails:
  call a tool by its path. It expands a word that starts with `=`, so `echo ====` fails: quote it. There is no
  `timeout` and no `fd`.
- Never end your turn while your own background work runs. Wait for it with the Monitor tool, or with a foreground
  Bash call whose `timeout` parameter covers the wait. A foreground wait over 180 s moves to the background, whatever
  that parameter says: loop under 170 s per call. A background command piped to `tail` writes nothing to its task
  file until it ends, which is no sign it died: never start a second run into the same scratch worktree or target while
  the first can live.
- Wait on your own work's task notification, its PID (`kill -0 <pid>`) or a file it writes. Never wait on
  `pgrep -f <pattern>`: the waiting shell's own command line holds the pattern, so the wait matches itself and never
  ends. A pattern also matches every other agent's runs of the same tool.
- In the REPL, await every command a script starts, inside that script, with `.timeout(ms)` past its run time: a
  command still unstarted when the script returns never runs.
- Read a large command output with `.text()` or from its spill file (`file`), never from `.stdout`, which holds only
  the start.
- Give every `rg` a path, `.` included. With none it searches stdin, which is a socket in a Bash call, so it never ends
  and it holds your turn: #494 sat 110 minutes on one such call inside a loop. After a pipe, write `rg <pattern> -`:
  `rg <pattern> . -` searches the current directory too.

## The kartta MCP

Use `mcp__kartta__*` for navigation. Every agent shares one server, and the server holds one index per root.

- Pass `root` on every call, as an absolute path: your worktree for the code you are changing, the main checkout for
  the code as it is on `main`. A call that names no `root` and no absolute path answers for the server's launch root,
  else for the git repository the server started in.
- A call of any tool but `index_stats` on a root the server holds no index of starts the build of the index and waits
  for it, 15 minutes at most. The server holds 4 roots and drops the one asked least recently, so a call on a root you
  used before can wait for a build again. While all 4 roots are building, a call on another root answers `not indexed`
  instead: repeat the call once one is built.
- Report every wrong, missing, or partial-without-saying-so answer: the tool and its arguments, what it answered, what
  was true, and how you checked.

## Final report

- kartta MCP findings, or "none", and how much you used it.
- Your base. Each commit: its final hash, its verdict, the hash the verdict was given on, and the session.
- Per issue: the root cause, the fix, the test, the ADR change.
- The proof that applies, with its numbers and `uptime`; the gates.
- Defects found and not fixed, each with the evidence an issue needs, its count on the tree where you hold one, and the
  crates a fix would touch. The coordinator weighs each one from these.
- Your issue's Severity and Complexity on the board, where what you measured changes them. A lower weight never ends the
  unit: you finish the issue you took.
- The paths of your PR text and your harness feedback file.
