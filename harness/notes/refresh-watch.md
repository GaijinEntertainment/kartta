# Refresh and watch

`harness refresh`, `harness gates flake` and `harness gates fresh`: refreshed answers against a fresh build, flaky
tests and a fresh dependency resolve.

## The series

- `refresh build <side> <kartta-checkout>` writes the series crate under `<cache>/series/<side>` against the checkout,
  with its `Cargo.lock`, and builds `kartta-series-<side>` into `<cache>/targets/series`.
- `refresh run <side> <tree> [rounds [every|end|none [base-size...]]]` copies a configured tree, replays its history in
  batches of the base sizes, and checks each batch's refreshed answers against a fresh build. It logs to
  `<cache>/runs/series-<side>-<tree>-<time>.log` and exits 1 when a batch differs. A tree that is a snapshot outside
  git names its repository with the `repo` key and its revision with `rev`. It needs at least 7 base sizes.
  `LANES=go.mod harness refresh run <side> <tree> 1 every 54 107 214` runs the first batches of the default plan in
  minutes, since a batch's edits depend only on the base sizes before it.
- `refresh differs <log> [--show N] [--context N]` pairs the fresh and refreshed halves of each `DIFFERS` block, diffs
  the first ones and tallies every block by query and shape; exit 1 when the log holds one. `refresh compare <log-a>
  <log-b>` pairs two logs' checks by round, batch and base; exit 0 when every check pairs equal. Two runs of one base
  can differ, so read a change against a second run of the base, never one run.
- `refresh through <kartta-checkout> <out-dir>` builds the one-refresh check of `crates/through`: a six-file Go fixture
  whose callers answer goes through a method declared twice, refreshed against two fresh builds, 10 to 20 s per run,
  so a bisect needs no real tree (`crates/through/README.md`).
- `refresh calls` reads a follow log's per-call refresh and resolver times, and `refresh gomod|jsts` classify a
  history's configuration changes, to pick the commits to replay against the `refresh` bin (`dump one <rev> --bin
  refresh --print-bin`, whose header documents `configs`, `follow` and `gomod`).
- Several copies of one tree, for a whole-refresh or multi-root figure, come from the `refresh` bin:
  `COPIES=16 KEEP=1 <refresh-bin> follow <tree> <dir> 1` writes `c00`..`c15` once and reuses them, and `whole <dir>
  <rounds>` refreshes them as one root.
- `refresh revisions <repo> <out> <K> <M> [--seed S] [-- <pathspec>...]` gives a tree with no history to replay, such as
  a one-commit clone, revisions of its own: it clones `<repo>` into `<out>` and commits a chain over HEAD tagged `rev-1`
  to `rev-K` (HEAD is `rev-0`), each revision appending a line feed to M regular files drawn with the seed. Check a tag
  out in `<out>` to refresh to it, or clone `<out>` once per slot for N builds that each need a revision of their own.
  No line moves, so the answers stay the base's while M files' bytes change. `refresh selftest`, which CI runs, checks
  it over a throwaway repository.

## Flakes and races

- `gates flake [--vitest <filter>] <checkout> <target-dir> <runs> [cargo test or vitest args]` prints one block per run
  with the load, each failing test and the run's exit status, and exits 1 when a run failed; `--vitest` repeats the Node
  binding's test files that match `<filter>` and keeps each failing run's output. Hundreds of local runs can miss a race
  CI meets; `--binary <test-bin> --image <image> --cpus <cpus> <runs>` repeats a Linux test binary in a container capped
  at `<cpus>`, where at one CPU such a race can show, and `--disk-bps <rate> --memory <size>` repeats it on a slow disk.
  A test that fails only on a slow disk runs there: on macOS, `taskpolicy -d throttle` changes no figure on the internal
  SSD, a disk image or a RAM disk, even beside a writer at the default policy. Failing that: open the
  window on purpose, with a sleep in the code between the two steps or a busy-wait in the test, and print what each
  delay answers.
- `gates fresh <scratch-worktree> <target-dir> <commit>` runs `cargo update`, lists what moved, and builds and tests;
  it exits 1 when `cargo update`, the build or the tests fail.
