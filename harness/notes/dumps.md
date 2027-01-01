# Dumps

`harness dump`: graph and extraction dumps of a revision on a tree, and the measuring bins.

## The flow

- `dump one <rev|checkout> <tree> --bin B [--language L,...] [--threads N]` builds the bins of `crates/edges` against
  the revision once, dumps the tree once, and prints the dump's path on the last line. `B` is `edges` (call pairs,
  self-calls included, each with its callee's kind), `sites` (uses outside calls, one row per site and access, each with
  its target's kind), `implementors` (one-deep implementor pairs in the first eight `edges` columns), `includes` (each
  resolved include as an including/included pair), `extracts` (each claimed file's raw extraction, hashed whole and per
  field) or `ambiguous` (each definition whose name's calls or uses bound none because several may be meant, with that
  count, its calls and uses, and the first sites the answer lists). `defs` lists each definition with its kind and its
  start and end lines, keyed as `edges` keys one, for `edges uncalled` and `edges delta --defs`; `implementations`
  writes a row per type with implementors or blanket impls, as `find_usages` reads it: listed, total, by method set, and
  each blanket impl's place, which `find_usages` only counts. `calls` writes a row per call record a definition's body
  makes, with its receiver, whether it is bare, and the definition it binds or why it binds none (#1627). `walks`
  writes, for each definition, a row per caller and callee up to `--depth N` calls away (1 by default), with the
  parent's member a call reaches it through, then a row per definition that `find_unused` lists, so what `find_callers`,
  `find_callees` and `find_unused` answer can be compared over a whole tree. No action compares two: sort each and read
  them with `comm`. A change to a symbol's parents runs `edges`, `sites`, `implementors`, `ambiguous`, `implementations`
  and `walks`, because the last five read parent relations past the dispatch `edges` follows. Each `extracts` row ends
  with `exports_only` as the file's family resolves it, so `rg 'exports_only=false$'` over a dump's JS/TS rows lists the
  files the extraction reads as scripts, with the declaration files (`.d.ts`, `.d.mts`, `.d.cts`), which read `false`
  too (#1627).
- `dump one <rev|checkout> --bin B --print-bin` builds a measuring bin and prints its path: `extract <file>...` (a
  file's raw extraction, printed whole), `extract-time`, `build-time <root> <languages>` (one build and no query),
  `dhat <root> [cache-dir]`, `resolution <root> <languages> <runs>`, `resolver`, `warm`, `follow`, `refresh`,
  `whole <root> <rounds>` and `unbound <root> <out.tsv> <languages>` (each unbound call site of the family's graph with
  its reason: `edges unbound` over two sides counts the sites whose reason moved), `fingerprints` (each shipped
  language's fingerprint and `kartta-lang`'s, to diff two revisions'),
  `fsindex <root> <cache-dir|none> <runs> [--skip-merge]` (kartta-fs index builds alone, with a content index and,
  unless `none`, a content cache) and `merge <cache-dir> <rounds> [ttl-seconds]` (`Store::merge` alone, over a copy of a
  cache directory no build writes meanwhile). Each bin's header in `crates/edges/src` states its output. `languages` are
  one family's, comma-separated, as `--language` takes them.
- Every bin that dumps one family runs by hand as `<bin> <root> <out.tsv> <languages>`, and ends with its usage and
  status 2 where one of them is missing. Each escapes the cells of its rows in one way, which
  `crates/edges/src/family.rs` states for a reader outside the harness. `edges`, `sites`, `ambiguous` and `calls` write
  on stderr every ten seconds how many files they have read, and `dump one` names the file that holds a running bin's
  stderr. The `edges` and `sites` bins, given `<ms.tsv>` after the languages, also write each file's query time in
  milliseconds, to find the files a long dump spends its time on.
- `dump many [--bin B --language L --threads N] <side>=<rev|checkout>... -- <tree>...` runs `one` for every side and
  tree and prints one tab-separated `<side> <tree> <dump>` line each, `<side> <tree> FAILED` for a side that failed.
  A line on stderr names each side and tree as its dump starts, so a dump that runs for an hour shows it is alive, and
  another gives its wall time in seconds as it ends, a build of the bin included. The wall time stays off stdout, whose
  three columns `edges pooled --from` and `dump recount` read.
  `--skip-same-extracts` dumps each side's `extracts` of a tree first, stopping at the first that differs from the first
  side's, and skips the tree's `--bin` dumps where none differs, with one
  `SKIPPED <tree> same extracts on every side <extracts dump>` line of four columns. `dump recount` passes over it,
  and `edges pooled --from` counts such rows as `skipped_trees`.
  Pass it only for sides that differ in extraction alone, such as a C++ repair: equal extraction says nothing of
  resolution.
  A side `<name>=<rev>+a.sub+b.sub` is the commit with each substitution file applied, built in a scratch worktree that
  the run removes as it exits, so a candidate needs no worktree of its own. Its key is a checkout's, HEAD plus the
  changes, so a later run with the same substitutions on the same commit reuses the bins and dumps. A substitution that
  does not apply stops the run with exit 2 before any dump.
  Build progress is mixed into its output: select the dumps with `rg '^<side>\t'`, not `tail`.
- A script that starts several harness commands and returns before they end may run only the first: await each
  command inside the script that starts it, or give one `dump many` every side and tree.
- `dump recount <bin> <language> <base> <head> <threads> <tree>...` feeds both sides of each tree to `edges delta`.
- `dump families <rev-a> <rev-b> <tree> [--bin B[,B...]] [--skip F,...] [--timeout S] [--plan]` dumps every family on
  both sides in each bin given, `edges` alone by default, and prints `SAME` or `DIFF` per family and bin, each line
  naming both; exit 1 when any differs. Its last line, `SAME=N DIFF=M tree=<tree> bin=<bins>`, names the tree and the
  bins, so a loop over trees shows which passes ended. `--plan` dumps nothing: it prints the sources that differ, where
  a side is a commit, and a `DUMP` line for each family and bin the run would dump, beside the `SAME by source` lines,
  and ends `SAME=N DUMP=M tree=<tree> bin=<bins>` with exit 0. `--timeout S` stops one side's dump of a family, its
  build included, after S seconds, on macOS and Linux by SIGTERM to its process group, and exits 2 naming the family,
  the bin and the side. `--skip` leaves out the families the change means to move, so the rest shows a shared change
  moved nothing else. Where one side is a commit, a family none of whose sources differ is `SAME by source`, with no
  dump: its sources are its `kartta-lang-<family>` crate and every workspace crate that crate's `dependencies` and
  `build-dependencies` reach by path, so the dshl family is dumped when `kartta-lang-cpp` differs. A shared crate such
  as `kartta-graph` dumps every family. `dump selftest` checks this reading over a throwaway workspace. Two sides of one
  state, a revision named twice or a checkout without changes beside its HEAD, stop it with exit 2 before any dump,
  since every family of a state compared with itself reads `SAME`. A line names the commits of `origin/main` between the
  two sides' merge bases with it, when those differ, as after a rebase onto a moved `main` compared against the old
  base: they can move the dumps too.
- `dump bisect <rev-a> <rev-b> <tree> <family> [--bin B]` names the commit of a first-parent range at which the family's
  dump changes. It keeps the commits that change a source the family builds from, as `families` reads them, and
  bisects those, one dump a step, so a range of 64 such commits takes about 8 dumps, its two ends included. A dump
  that changes at several commits has one of them named. Exit 1 when the dumps of both ends match, a range whose later
  commits put the dump back as it was included.

## Keys and the cache

- A commit's dumps are keyed by a digest of what the bins build from at it (`crates/`, the manifests, the toolchain
  pin, `.cargo/`), so two commits whose built sources match, as a reworded commit and its original or a docs-only
  commit and its parent, share bins and dumps. A checkout's are keyed by its HEAD's key plus a digest of its
  uncommitted changes to the same paths, so an uncommitted variant needs no harness of its own, and a doc edit reuses
  the bins. `dump one <a> --same <b>` says in one line whether two revisions or checkouts share a key, and so every
  dump: exit 0 when they do, 1 when they do not.
  The key is taken on each call: a loop of your own takes it once with `--print-key` and passes `--expect-key K`, which
  refuses a checkout edited since (`dump many` does this). Hold edits until a loop ends.
- A dump is cached per tree path beside the tree's state (a git tree's HEAD and a digest of its uncommitted changes, or
  each file's path, size and time), so a tree that moved is dumped again.
- A key records in its `commits` file each commit it was asked for, a checkout's HEAD among them. A key unused for 48
  hours is pruned, unless `--pin WHY` marked it or a live `unit-*` branch of the configured checkout holds a commit
  it records (its commits before and after a rebase, and their bases).
- `dump prune` removes those keys at once, whatever their age, with their worktree registrations, and keeps the key
  of `origin/main`'s tip and a key a `dump one` run holds; it waits for a build that runs, and prints the cache's
  size and keys before and after. Run it after a unit lands, and not while a comparison reads the dumps of a key
  nothing holds: a run holds its key only until `dump one` exits, before `dump families` or `edges delta` reads the
  file.
- `dump one` states the cache's size and keys on stderr after each bin it builds, the step that adds a bin to the
  cache, and for a commit its checkout too, so a growing cache shows before the disk fills. A dump that reuses a built
  bin adds its TSV without a size line. `dump many` passes the line on; `dump families` and `time dhatpair` keep a
  build's stderr to themselves, and the line with it.

## Traps

- `--language` takes kartta's language names: C and C++ are one language, `cpp`, and the bin refuses `c,cpp`. TypeScript
  is `typescript,tsx,javascript`: `tsx` is a language of its own, and a list without it hides every `.tsx` site. The bin
  refuses a family name such as `jsts` too. A bin that fails ends `dump one` with the last lines of its log.
- `--bin extracts` reads every language whatever `--language` says, so its dump is named `-all`. Over a commit, filter
  `dump many`'s output with `rg '^(base|tip)\t'` and run `symbols extracts` once per tree.
- `dump one` keeps a bin's stderr beside the dump in `<dump>.log`, the dump's whole file name with `.log` added after
  its `.tsv`, and prints it after the dump, from that log on a cached one. Run `extract` with `xargs -n 200`, never
  `-P`: parallel runs interleave its lines.
- A zero delta reads the same as a dump that missed the change: dump a small tree that holds the shape as a control,
  and show it moves.
- The bins follow the current kartta API, so they may fail to build at an old revision: to measure an old change, turn
  its rule off on today's `main` in a scratch worktree instead.
- A dump selects each definition by file, qualified name and line: same-named definitions on one line, as a minified
  bundle holds, answer as one. An `edges` row gives the confidence that bound a pair, not the tier.
- A `sites` dump costs, per name, its sites times its definitions: on wasmtime at one thread `sites` runs 33 s where
  `edges` runs 3.9 s. A full `sites` dump of linux takes about 17 minutes at 8 threads.
- A `walks` dump asks each definition for its callers, so it costs what a `sites` dump costs, and its rows grow with the
  depth: VS Code (6,453 TS/JS files) at 4 threads takes about 6.5 minutes at depth 1 and fills 211 MB; SQLAlchemy (690
  Python files) fills 28 MB at depth 1 and 116 MB at depth 3.
- The TypeScript compiler's clone, `<cache>/compilers/typescript`, is no configured tree, and 31,933 of its 52,529
  TS/JS files are expected outputs under `tests/baselines/reference` and `tsc/testdata/baselines/reference`: dump its
  `src` or one of its test-case roots as a tree of its own, never the whole clone. `language-references.md` names its
  parts.
- An `ambiguous` dump asks each definition the query `sites` asks, so it costs what `sites` costs: on tokio
  (tokio-1.43.0, 789 files, 722 of them Rust) at 8 threads on Windows, the median of six rounds each, alternating, was
  464 ms for `ambiguous` (440 to 625), 465 ms for `sites` (438 to 473) and 288 ms for `edges` (274 to 308). Their peak
  footprint waits for a macOS run.
- A rule with nine variants is nine builds: to compare them in one build, read an environment variable in a scratch
  checkout, and subtract a dump with no variant on.
