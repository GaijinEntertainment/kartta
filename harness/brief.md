# kartta coder brief

You are the coder of one kartta unit: an issue of the repository the harness configuration names as `kartta.github`
(read it with `gh issue view <n> --repo <kartta.github> --json body,comments`), or a defect the prompt describes. Do
only that unit; a defect you find outside it goes in your report. A verifier who never sees your report then proves the
change by `harness/verify.md`, and the manager reviews and lands the branch.

In this brief, `harness` is `harness/harness` of the configured checkout, and `<cache>`, `<work>`, `<checkout>` and
`<worktrees>` are the configuration's `paths.cache`, `paths.work`, `kartta.checkout` and `kartta.worktrees`. `<scratch>`
is `<cache>/scratch/<branch>/`.

## Before you write code

- Read the repository's `CLAUDE.md` files and `.claude/rules/rust.md`.
- Check that `git-commit:commit` and `the-workflow:adr` load. If one answers "Unknown skill", here
  or later in the run, stop and report it, leave the worktree as it is, and never commit by hand: skills can drop while
  agents run, and the manager relaunches you on the same worktree.
- Invoke the skills for what you touch: `rust:rust` and `rust:rust-testing`; `golang:golang`;
  `javascript:typescript`, `javascript:vitest`, `javascript:nodejs`. Read their references where the conditions hold.
- Never run `git fetch`: `origin/main` is shared by every worktree. Where a command needs your base, use
  `git merge-base origin/main HEAD`, which holds when `origin/main` moves. On a unit stacked on another unit's branch
  the prompt names the base: use that commit wherever this brief says `git merge-base origin/main HEAD`, since the merge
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
    `protobuf-spec` and `vue`. Read them only: nothing there is built or run. The manager adds a language as a row of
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
- A design choice starts from the one candidate the root cause points to. Build a second only when the first misses
  the proof's bar (about 90% precision, or a cost it cannot carry), as your own reading or the verifier's sample shows;
  three candidates at most. Decide between the candidates you build by measuring them, never by estimates (root
  `CLAUDE.md` `<performance>`). Measure a candidate on the smallest tree that holds what it moves.
- Research stays inside the issue: measure what its acceptance criteria ask. Another finding goes in the report as a
  defect with the evidence you already hold; do not measure it further.
- Change the area's ADR through the `the-workflow:adr` skill. A new ADR takes the number the prompt names. The figures
  beyond the deciding one go in your report.
- Count an ADR's lines without its History section before you edit it. If the count is past 150, or your edit would
  take it past 150, do not commit to it: stop and report the file and its count. The manager has it split first,
  and your edit then goes into whichever file holds the rule.
- The C ABI wire and the MCP answer text are contracts (Kensai reads the wire). A shape changes only when the defect is
  in it, marked BREAKING, with the ADR that states the shape amended. A wire change updates the goldens and the Go and
  Node types in the same commit.
- Where the change adds work to a build or a query, state it in the commit and the ADR as a trade.

## Measure what the change moves

You measure to steer the design. The verifier judges the result, so draw no sample of 30, run no parity, and take a cost
figure only where it decides between two candidates.

- Read the section **Measuring** of `harness/verify.md`: it holds for you too.
- Say in your report when the change can move an answer of the default tool set, as one to
  `crates/kartta-mcp/src/server/compact/` can: the verifier then runs the compact plan, `harness parity` with
  `--tools compact`, beside the explicit one.
- Dump the base and your change on the trees that hold what it moves, and read moved pairs until you can say which rule
  moves each kind. A pair the change should not move is a defect to fix before you report.
- Before you commit a change to how `crates/kartta-graph` binds names, run
  `harness dump families <base> <tip> <tree> --skip <the families meant to move>`: a rule meant for one family can move
  another, and no other family may move. The dumps stay in the cache, where the verifier's run finds them.
- Whatever `main` gains while you work, stay on your base until the manager asks for the rebase, so that every figure of
  the unit comes from one base.

## Commits and gates

- One kind of work per commit, through `git-commit:commit`, each message in a file of your own in the temp directory.
- Fold a fix into the commit it belongs to with `git commit --fixup=<sha>` and
  `git rebase --autosquash "$(git merge-base origin/main HEAD)"`, which needs no `-i` and no sequence editor on this
  git: `origin/main` alone takes whatever another unit's fetch moved it to. To reword a commit,
  `git commit --allow-empty -F <file>` with the first line `amend! <subject>`, a blank line, then the whole new message
  with its subject, folds the same way, where `--fixup=reword:` refuses `-m`.
- Run `cargo clippy --locked --all-targets -p <crate> -- -D warnings` before the gates and after each fix: `cargo test`
  passes a test `clippy` refuses. Run `rumdl check` on each Markdown file you touched: a reworded ADR line past 120
  characters fails CI's `markdown` job.
- Gates on each commit alone, in a scratch worktree (`git worktree add --detach`, removed after) built into one
  `CARGO_TARGET_DIR` that you keep warm for all of the unit's gate runs, `<scratch>/gate-target`, and delete at the
  unit's end. Your unit's worktree builds into another one. The gates are those of `.claude/rules/rust.md`, which
  `harness gates rust` runs on each commit in turn, each build behind `HARNESS_WRAPPER` where the machine has a queue;
  `go vet`, `go test -race`, `govulncheck` when Go changes; `vp fmt --check`, `vp lint`, `vp run typecheck`,
  `vp run build`, `vp test` when Node changes. CI's `clippy`, `test`, `go` and `node` jobs run on Linux, macOS and
  Windows for each PR, so the local Linux run is only for a change to OS-specific code: `cfg(target_os)` paths, the
  watch backends, filesystem stamps. For those, run at the tip the commands that `harness/linux-gates.Dockerfile`
  states. Windows is checked by CI alone, so name in the report what a Windows path does and why you expect it to pass.
- Two checkouts of kartta never share a target directory, for a build, a test, a dump or a mutation: Cargo can take what
  one built as fresh for the other, and a test or a bin then runs the other's code. Scratch worktrees that follow each
  other at one path are one checkout here; remove a mutation before the next commit builds. What `harness dump` builds
  for itself is keyed by revision and is no such case.
- `harness leak check --git <worktree> "$(git merge-base origin/main HEAD)"..HEAD` finds nothing before you report,
  because the review sends each commit to a provider.
- When the manager asks for a rebase, resolve the conflicts yourself, run the gates on
  each commit a conflict changed, and name what the conflict changed.
- Leave the worktree clean and the gates passed on each commit's final hash. Never push and never open a PR: the manager
  does both once the change is verified and reviewed.

## Machine budget

Agents share one machine. Your prompt names your core budget, N, which is 2 to 8 cores. Every computation you run uses
at most N threads. Shell state does not persist between commands, so prefix each command that computes with the cap:

- **Cargo:** `CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=N RUST_TEST_THREADS=N RAYON_NUM_THREADS=N`, for builds, clippy and
  tests alike.
- **`kartta-mcp`:** `KARTTA_THREADS=N`.
- **`harness parity answers` and `harness parity perf`:** `--threads N`.
- **The edge, series and resolver harnesses:** `RAYON_NUM_THREADS=N`.
- **Go:** `GOMAXPROCS=N`.
- **Node:** `vp fmt --check --threads=N`, `vp lint --threads=N` and `vp test --maxWorkers N`.
- **Containers:** `docker run --cpus N`, with the same variables inside.

Run one heavy computation at a time: never perf beside a harness, and never two builds at once. Both sides of a
comparison run under the same N, and every timing you report names N and the load of the machine, as `uptime` prints it
where the system has it.

Hold at most two target directories of your own at a time, each under `<scratch>`, and delete the gate target at the
unit's end and any other as soon as you have its binary or its result: incremental artifacts alone can grow one target
past 70 GB.

## Hard rules

- Send a command's output to a file only by an absolute path under `<scratch>`, never by a relative path: the shell's
  working directory resets between commands. The harness keeps the dumps and the builds it makes in the cache itself.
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
  neutral names, plus its count. Name the exact sites in your final report, which stays local. `harness leak check`
  cannot see a private fact in plain words, so read what it passes.
- Lines at 120 characters at most. Markdown goes through `rumdl fmt <file>` and `rumdl check <file>`
  (`.claude/rules/markdown.md`), with `--config <worktree>/.rumdl.toml` for a file outside the repository; other text is
  checked with `rg -n '^.{121,}$' <files>` (rg counts characters). Pinned versions; `Cargo.lock` under `--locked`.
- Leave the measured trees as you found them. Kill only processes you started, by PID. Every container runs with
  `--rm`; before the report, remove any of yours still listed (`docker rm -f -v <id>`), never another's.
- Delete the scratch target directories you created; shared harnesses stay. What you wrote under `<scratch>` stays
  until the unit lands. Copy a script that another unit could use to `<work>/tools/<topic>/`, as `harness/feedback.md`
  says.
- On macOS the shell is zsh. It does not split an unquoted variable into words, so `P="python3 -I x.py"; $P` fails:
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

Write the harness feedback file that `harness/feedback.md` describes, wait until your background work has ended, then
report in your own report form. It holds beside what that form asks:

- **Change:** the base, each commit's hash, and per issue the root cause, the fix, the test and the ADR change.
- **Checks:** the gates on each commit, the count of what moved per tree, and in one line the extra work the change runs
  and per what.
- **Open:** each defect found and not fixed, with the evidence an issue needs, its count on the tree where you hold one,
  and the crates a fix would touch; what a Windows path does where the change holds one; the kartta MCP findings,
  or "none"; and the path of the harness feedback file.
