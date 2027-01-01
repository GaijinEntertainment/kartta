# Gates and mutation

`harness gates` and `harness proof`: per-commit gates, and proof that a test pins a behaviour.

## Gates

- `gates rust <scratch-worktree> <target-dir> <jobs> <commit>...` checks out each commit in a detached worktree of your
  own (it refuses one on a branch, which it would detach, and one that holds changes) and runs the gates that
  `.claude/rules/rust.md` lists, in one warm target: it reads each gate's name and command from that list. It prints
  `PASS`, `FAIL`, `FLAKY` or `SKIP` with `<gate> <commit>` for each gate, the long lines, the test counts and the failed
  tests under their gate, then `== done fail=<0|1>`, and exits with that value; what the commands print goes to stderr.
  Every gate and every suite runs, whatever failed before it. The failed tests run once more one by one, and a test that
  passes then is a flake: `FLAKY test` says that every failure was one, and the commit passes. A run of no test fails.
  `deny` and `notices` run on a commit that changes the dependencies or the toolchain, and `deny` needs `cargo-deny` on
  `PATH`. `width` reads the lines the commit adds. Give it a target only scratch worktrees build into. A commit that no
  gate fails goes into `<target-dir>/gates-passed`, keyed by its tree, its parent's tree, the program and the rule file,
  and a later run prints `SKIP <commit>` for a commit that matches, a reworded one or an unchanged prefix of a folded
  series; delete the file to run them all again. `gates rust --width <repo> <commit>...` runs the width check alone, in
  any checkout, with no checkout of the commits and no build. `--log <file>`, before the other arguments, appends each
  line of the result to the file as it is printed, so a caller killed or a reader gone in the middle of a series leaves
  the results of the commits gated so far. `gates selftest`, which CI runs on Linux and Windows, checks all this over a
  tiny crate.
- `HARNESS_WRAPPER` names a command that runs each build or test of `gates rust` and each test run of `proof mutate`,
  such as the queue of a shared machine: `HARNESS_WRAPPER="bash /path/to/queue.sh"`. It takes a slot per command; put
  the queue before `harness/harness` itself to hold one slot for the whole run.
- `gates lint <repo> <sha>...`: a non-Rust change's gates per commit, in seconds: `actionlint`, `shellcheck
  scripts/*.sh`, `rumdl check .`, `gates links` on the Markdown the commit changes, and `scripts/version.sh --check`.
- `gates go <repo> <target-dir> <threads> <sha>...`: builds `libkartta_ffi.a`, then `go vet`, `go test -race` and
  `govulncheck` at the version the commit's CI pins (fetched, so it needs the network); exits with the failed count.
- `gates node <repo> <target-dir> <jobs> <sha>...`: the Node binding's gates per commit, with fmt, lint, the build and
  the tests capped at `<jobs>` threads: one line per step with its exit status (`npm ci`'s only when it fails), then
  `== done failed=N`, and exit 1 when any step failed.
- `gates ci-step <workflow.yml> <job> <step-name-regex|#N|--all> <checkout>` runs one `run` step of a workflow under
  the runner's shell flags and the step's `env`, in the step's working directory; a step without its own `shell` or
  `working-directory` takes the job's `defaults.run`, then the workflow's. `#N` picks the job's Nth step as the file
  lists it, a step without a name included; `--all` runs each `run` step of the job in order, carries `$GITHUB_ENV` and
  `$GITHUB_PATH` from each step to the next, stops at the first that fails, and names each `uses` step and each step
  with an `if` it skips. Steps write into `<checkout>` as they do on the runner, so give it a scratch worktree. It
  serves a new CI check on the base and the tip, and refuses a step with `${{ }}`. A dependency or toolchain bump runs
  `--all` on the `package`, `unsupported-watch`, `toolchain-images`, `notices` and `library-methods` jobs.
- `gates deps <repo> <sha>...`: the `deny` job's `cargo deny --locked check` per commit, all four checks, with
  cargo-deny at the version CI's pinned action installs, built once into the cache.
- `gates links [--urls] <checkout> <file.md>...` prints each link that resolves to nothing.
- `gates flake [--vitest <filter>] <checkout> <target-dir> <runs> [cargo test or vitest args]` prints one block per run
  with the load, each failing test and the run's exit status, then `== finished failed_runs=N`, and exits 1 when a run
  failed. `--vitest` runs the Node binding's test files that match `<filter>` instead, after `npm ci` in
  `bindings/node`, on an addon built once with `<target-dir>` as cargo's target directory; the addon lands beside the
  binding's `package.json`, and the run puts back what was there before it. It keeps each failing run's output in the
  directory the last line names as `logs=`.
  `gates flake --binary <test-bin> --image <image> --cpus <cpus> <runs> [test binary args]` runs a Linux test binary in
  a container of `<image>` capped at `<cpus>` instead, and keeps each failing run's output the same way.
  `--disk-bps <rate>` (as docker reads it, `4mb`) throttles reads and writes of every disk the image lists under
  `/sys/block` and names them on the first line; `--memory <size>` caps the container, so that buffered writes reach
  the throttled disk instead of the page cache. Build the
  binary in the Linux gate's image with `cargo test --locked --no-run -p <crate>` into a mounted `CARGO_TARGET_DIR`,
  pass the path its `Executable` line names with the mount point replaced by the host directory mounted there, and pin
  `<image>` by digest.
  `gates fresh <scratch-worktree> <target-dir> <commit>` runs `cargo update` and builds and tests as the `fresh-resolve`
  CI job does, and exits 1 when `cargo update`, the build or the tests fail.

## Mutation

- `proof mutate [--rev <commit>] [--log <file>] <scratch-worktree> <target-dir> <change>... -- <cargo test args>`
  applies each change that disables a behaviour in a clean scratch worktree, runs the tests, writes back what each
  changed file held before, after an interrupt too, and prints `FAILED <change> (pinned) failing=N` with the failing
  tests and their count, `PASSED <change> (the tests do not pin it)`, `BROKEN <change>` with up to three of its error
  lines for a run that fails with no failing test (a Go package that does not build, a vitest run that collects no
  test), or `HUNG` past `MUTATE_TIMEOUT` seconds. A change that does not apply reads `STALE` before the build, and a
  tracked file that is not as it was after a change is put back ends the run with its path. The last line is
  `== done unpinned=N hung=M`. `--log <file>` appends each of those lines to the file as it prints them, so a caller
  killed mid-run keeps the results so far. `--dump <tree> [--bin B] [--language L] [--threads N]` (`edges` and `rust` by
  default) dumps the unchanged worktree and each PASSED mutant through `dump one`, and prints under the PASSED line
  whether the mutant's dump equals the unchanged one, with the bin's delta (`edges delta`, `symbols extracts`,
  `edges ambiguous`, `edges unbound`) when it does not. It runs the tests on the unchanged tree first and stops if they
  fail. `-- vp test run <file>` runs in `bindings/node`, `-- go test ...` in `bindings/go`, `-- sh <script>` a script
  whose exit is the check, which reads `FAILED <change> (pinned: the script exited N)` with its last three lines.
  `proof mutate-selftest`, which CI runs on Linux and Windows, checks the runner over a tiny crate.
- A change is a `git diff --no-renames` patch or a substitution file `*.sub` (`harness proof substitute --help`): a
  path, the lines to find and the lines that replace them, which applies wherever the lines moved and refuses lines that
  occur nowhere or more than once. Join changes with `+` to apply them as one mutation.
  `proof substitute --check <worktree> <file.sub>...` checks several at once, naming each that would not apply;
  `proof selftest` checks it, and CI runs it.
- `proof reduce <file> -- <command>...` cuts a fixture down in place: it deletes runs of lines, from half the file to
  one line, while the command still exits 0 on the file, until no single line can go, and prints
  `reduced <file>: <before> -> <after> lines, <runs> runs`. It exits 2, changing nothing, when the command fails on the
  file as it is. A predicate on the walk's output pipes the `extract` bin's `Debug` form of the file into `rg -q`;
  `proof selftest` checks the reduction too.
- `proof tests-on-base <base> <tip> <crate> [<test-filter>]` takes the tip's tests of one crate onto the base's code in
  a scratch worktree and lists each target's failing tests; `NO TESTS RAN` and exit 1 when the filter matched no test
  name (it matches test names, not file names). `KARTTA_REPO` names a checkout other than the configured one.
- `proof layouts <empty-dir>` builds ten git repository layouts (worktrees, a submodule, a gitfile, a bare container,
  a root below the top) and prints what git answers at each.

## Traps

- Gate a series before its reviews: a commit whose test calls a helper a later commit changes fails only per commit.
- A `.sub`'s `find` block matches whole lines, exactly once: a block ending in part of a line, or copied before
  `cargo fmt` rewrapped its lines, reads `STALE` and counts as unpinned. Write blocks from the committed text.
- `proof mutate` prints PASSED on a mutation no input reaches: read a survivor, or pass `--dump <tree>`, before calling
  it a gap. A mutant that aborts the test binary (a stack overflow) reads BROKEN.
- The graph's candidate lookups change form at 64 symbols of one name (`INDEXED_FROM`,
  `crates/kartta-graph/src/candidates.rs`): below it each lookup scans the name's symbols, and from it they are indexed
  and shared, a call's candidates per name, call form and package (`candidates` in `resolve.rs`), a use's fields per
  name alone (`data_named` in `members.rs`); a call that sees a body-local of the name scans even then. A mutation of
  the shared form, its cache key included, reads PASSED on a fixture with fewer: give the fixture 64 or more symbols of
  the name, and to pin a key, two lookups the key tells apart, the one whose entry the other would reuse resolving
  first.
- `proof mutate` tests the commit its scratch worktree stands on, so after a fold it tests the old hash; the
  `== testing <sha>` line shows which. It passes `--locked -q --no-fail-fast` itself.
- The target directory keeps the last mutation's artifacts, and cargo takes them as fresh in another worktree of the
  same sources: give `mutate` and `gates` a target only their scratch worktrees build into.
- A timing test proves nothing on a balanced repeat: restore the slow path against each timing test before trusting it.
- `mutate`, `gates` and `dump many` piped to `rg` hold their lines to the end: pass `rg --line-buffered`.
