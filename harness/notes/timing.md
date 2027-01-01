# Timing and memory

`harness time` and `harness parity perf`: whether a change costs time or memory. Run both sides under the same thread
cap, one heavy run at a time, and report each figure in absolute units with `uptime`.

## What each system gives

`lib/measure.py` starts each measured program and reads what it cost. The wall seconds are the same
everywhere, and the rest is not:

| | macOS | Linux | Windows |
| --- | --- | --- | --- |
| CPU seconds | `wait4` | `wait4` | `GetProcessTimes` |
| Peak memory | `footprint_mb`, the peak memory footprint | `peak_rss_mb`, the peak resident set | `peak_private_mb`, the peak of the private bytes |
| Instructions retired | `/usr/bin/time -l` | none | none |
| Load | `uptime` | `uptime` | none, and the output says so |

- Never compare a figure of one system with one of another: the three peaks count different memory, so each goes by its
  own name. Memory is in MB of 10^6 bytes.
- The CPU seconds hold every thread. On Windows they and the peak memory are those of the program alone, without its
  children; on macOS and Linux the CPU seconds hold those of the children it waited for too.
- On Linux a program's peak starts at the harness's own resident set, which the kernel carries over an exec
  (`exec_mm_put_old` in `fs/exec.c`), so a program smaller than the harness reads as the harness.

## The flow

- `parity perf <bin-a> <bin-b> <tree>... <rounds> [--modes cold,warm] [--warm] [--settle S] [--threads T]`
  alternates the two servers on each tree in each mode in turn, each a run of its own, the first side flipping each
  round, each under `/usr/bin/time -l` with the watch off, and times `index_repo` to the ready index from the client.
  Per side it prints the min, max and median of the milliseconds from launch to the `initialize` answer (`init_ms`),
  build seconds, peak footprint, RSS after the build and max RSS; its last six lines hold each field's two medians and
  b's change, `init_ms` first and the instructions retired next, so `tail -4` keeps time and memory, `tail -5` adds
  the instructions and `tail -6` `init_ms`, of the last run. `--warm`, which is `--modes warm`, gives each side its
  own content cache, filled by one uncounted run. The `b vs a median` lines say whether the two ranges overlap: a
  median gap whose ranges overlap is the run's spread, so rerun with more rounds before calling it a cost.
  Each build's line ends with the 1, 5 and 15-minute load averages as the build ended (`load=`).
  Its first lines give the tree's entry count and, after the first build, the run's projected length; a build past
  `--limit` (default 1800 s) stops the run, and a whole volume or a home directory is refused before any build.
- `time ab <rounds> [<name>=]<bin-a> [<name>=]<bin-b> [...] [--env K=V] [--out FILE] [--before CMD] -- <args...>` runs
  2 to 26 measuring bins on the same arguments, each round rotating their order, so that over a multiple of the side
  count of rounds each side takes each place equally often, and prints what each run cost, then the medians
  (`tail -4` on macOS, `tail -3` elsewhere). A side goes by the name before its `=`, a revision or a label, or
  else by its letter; `--out` keeps every run's figures as JSON, written again after each run, so a run stopped halfway
  keeps what it measured; `--before` runs a shell command ahead of each run, outside its measurement, with
  `TIMEAB_SIDE` set to the side's name. For a build's cost time `dump one --bin build-time --print-bin` with the
  languages named; for the walk or the index give it the two probe bins `parity rev --example kartta-fs:probe` builds,
  one per revision, since a whole engine build of a large tree takes many minutes and gigabytes.
- `time extract <bin-a> <bin-b> <root> [--rounds N --language L --threads N]`: extraction alone on two
  `extract-time` bins, per language. `time samplediff <bin-a> <bin-b> <root>` runs each bin once on the root, in turn,
  under macOS `sample` and prints the frames whose share of the busy samples moved most, for what a gap spends; its
  `--keep DIR` keeps the two reports. Run it before trying blind candidates against a gap.
- `time switches <rev|checkout|bin> <root> <name>=<VAR>=<V>[,...]... [--language L --rounds N --threads N --out FILE]`
  splits a gap by the work behind it when `samplediff` spreads it thin over inlined frames: add to a checkout one
  environment variable per new piece of work that skips it, and the action builds the checkout's `extract-time` bin
  once and runs it with each switch and with none, and prints per switch the instructions retired that the work it turns
  off costs; it stops where the system gives no instructions.
- `time dhat <base.json> <head.json>`: two dhat profiles by bytes live at the peak, per kartta frame; the profiles come
  from `dump one --bin dhat --print-bin` run with `DHAT_OUT=<file>`. `time dhatpair <base> <tip> <tree> <threads>`
  runs a cold and a warm dhat build per side, each bin built and run at `<threads>`, and diffs each pair, in a directory
  of its own per pair, tree and thread count under `<cache>/scratch/dhatpair/`, which it prints first with the count.
- `time cacheshare <wirecall> <cache-dir> <root>... [--processes N --threads T --build JSON --merger K]` starts N
  wire builds at once over one content cache directory, and prints each one's cost and `content_cache` counts,
  the batch's wall time and the directory's packs and bytes before and after; `--merger`
  leaves the merge to one process. `refresh revisions` tags revisions in one clone; each process builds a clone of its
  own checked out at one tag.
- `time roots [--at-once] <kartta-mcp> <threads> <root>...`: one server's memory as it indexes each root in turn, or all
  at once. `$(harness/harness config tree build-ab)` gives it the example configuration's preset of pinned public trees,
  whose entries hold still between runs while each checkout stays at its pin, for a build-setting A/B; a configuration
  copied before the preset existed needs the example's `[presets]` table added first.
- `time query <rounds> <threads> <tree> <tag> <side>=<kartta-mcp>...` runs a whole query session per binary under a
  timing wrapper, after removing the tag's earlier rounds, and prints `time qtally`'s table: the held-index
  `index_repo` ms, query ms, the slowest tools and the slowest call, for the 1 s bar, and the peak footprint and
  instructions retired, each with its min-max range over the rounds (the instructions over the rounds whose `.time`
  holds them, the others counted); with two sides a last line says whether their peak
  ranges overlap, which `parity perf` reads the same way. `time cargo` builds a checkout
  cold under several cargo profiles, each step's instructions and peak footprint read over its rustc runs, not cargo's
  own (a failed step prints `FAILED exit N` and the command exits 1), `time symsize`
  compares two bins' text per function, `time linkmap <checkout> <target-dir>` links a bin with an ld64 link map and
  prints its bytes per section, crate and object, a grammar's parse tables among them, which no function symbol
  holds (`time linkmap <map>` reads a map again), `time resolve` alternates two `resolution` bins on the family it is
  given, at the caller's `RAYON_NUM_THREADS`, the first flipping each round; a run that fails, prints no resolve line or
  resolves no call site reads `FAILED` and the command exits 1.
- `unused ms <bin-a> <bin-b> <tree> <rounds> <repeats> <threads>`: `find_unused` time on two binaries, once each index
  is built; an index or a call that fails stops it.

## Traps

- Past a load of about 8, one revision's wall times spread by up to 50%: report the instructions retired beside them,
  which hold within 0.2%, or the CPU seconds where the system gives no instructions. On wasmtime's one-thread Rust
  extraction one binary's runs spread by up to 0.9% in instructions, and two builds of the same logic differ by up to
  0.15%: a smaller difference is code layout.
- `parity perf --warm` reads link layout as a footprint gap: a doc-comment-only control build shows the size of that
  noise. A footprint gap gets a heap comparison before it is called layout.
- `parity perf` reads 0% on a change whose cost lands at the first graph resolve: `index_repo` resolves no call. The
  `resolution` bin shows it.
- `parity perf` without `--warm` or `--grep-index` runs the server with the content cache, the grep index and the watch
  off; its `index_repo` then runs the `Engine::build` that `build-time` times when given every language, plus the stamps
  it keeps per file read, its own start, the index answer and, past 30 s, the client's `index_stats` polls. `--warm`
  gives the server a content cache and `--grep-index` a content index, neither of which `build-time` takes. Server
  against `build-time` at 3 threads, both peaks in MiB: wasmtime (8,807 entries, 12 runs a side, load 3.7 to 4.2)
  59.4-60.0 G against 59.8-60.2 G instructions, 1.15-1.42 s against 1.18-1.24 s, 208-211 against 207-210 MiB; kubernetes
  (38,327 entries, 12 runs, load 3.4 to 4.0) 325.0-326.5 G against 325.9-328.9 G, 5.81-6.18 s against 5.85-6.73 s,
  320-366 against 315-376 MiB; linux (103,755 entries, 8 runs, load 3.8 to 9.0) 2,386-2,387 G against 2,406-2,414 G,
  43.6-46.7 s against 44.1-48.4 s, 1,342-1,522 against 1,297-1,387 MiB. The server's extra steps show in none of them,
  and its 0.4 to 0.8% fewer instructions are unexplained; its start counts in its instructions and peak, not in
  `parity perf`'s seconds. `parity perf` times the build from the client and prints MiB; `time ab` times the whole
  process and prints MB (10^6 bytes). `build-time` builds the languages that it is given: name all 24 to compare it
  with the server.
- The first call of a server session runs slower than the next: time a call with `parity call --repeat 3` and read the
  later ones.
- Watch a long run for sleep: a machine can sleep through a run, and a wall time across a sleep means nothing. Killing
  the server flushes the finished rounds; `parity call` under an alarm leaves its server running, so kill it by PID.
- A `sample` frame can read the caller where the loop is an inlined helper: `dsymutil` the bin and `atos -i` the
  address for every inlined frame. In a `sample` report a plain `rg` of a frame also counts the "Total number in
  stack" section.
- Never take a time or memory figure inside a Linux container on a macOS host: its filesystem sits in the VM's memory.
