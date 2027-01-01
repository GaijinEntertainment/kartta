# Language references and probes

`harness setup compilers` and `harness probe`.

## Compiler and specification sources

- `compilers/manifest.tsv` lists the references, one or more per language (name, repository, ref, and the sparse paths,
  space-separated, or `-`), and `compilers/pins.tsv` the commit each was fetched at. `harness setup compilers [name...]`
  fetches each under `<cache>/compilers/<name>` at its pinned commit, shallow; a row with no pin is cloned at its ref
  and pinned. They are read and never built. `compilers/git` answers how git lays out a repository, a worktree or a
  gitfile.
- `compilers/archives.tsv` pins the tools a probe runs, one row per archive and host (name, platform as
  `<system>-<machine>` in lower case, version, sha256, the directory inside the archive that becomes the tool's
  home, and the URL). The same `setup compilers` downloads the row for this host, refuses an archive whose sha256
  differs before it unpacks anything, and moves that directory to `<cache>/compilers/<name>`, with the checksum in its
  `.sha256`. A name with no row for this host is skipped with a line that says so. `jdk` is Temurin, for `darwin-arm64`
  alone: `<cache>/compilers/jdk/bin/java`. `kotlinc` is the Kotlin compiler's release archive, beside the JDK, at the
  release `kotlin` is cloned at: raise both together. `node`, `typescript-npm` and `dotnet`, the .NET SDK with its
  Roslyn and reference assemblies, run what `edges judge` asks; `typescript-npm` stays at 6.0.3, whose package holds
  the compiler API in JavaScript, which that of 7.0 and later does not. Nothing is installed outside the cache.
- `typescript` at `v7.0.2` holds two compilers: the one written in TypeScript under `src` (`src/compiler`) and
  TypeScript 7's Go port under `tsc` (`tsc/internal`, `tsc/README.md`). Its test cases lie under two roots,
  `tests/cases` and `tsc/testdata/tests/cases`, their expected outputs under `tests/baselines/reference` and
  `tsc/testdata/baselines/reference`. Vendored: `tsc/_packages/native-preview/vendor/vscode-jsonrpc`, and React's type
  definitions in `tests/lib`; the `node_modules` directories under `tests/cases/projects` are test inputs, and the
  submodule `tsc/_submodules/TypeScript` stays empty, since the fetch takes no submodule.
- A claim about a language cites one of these, read or run: a `path:line` or a section. A source that does not settle
  the claim is stated as unsettled.

## Probes

`harness probe list` names each probe with how it builds and runs; `harness probe build <name>` copies a crate or Go
probe to `<cache>/probes/<name>` and builds it there, a crate probe with its paths into `../../../crates` pointed at the
configured checkout, and one with no committed `Cargo.lock` against a copy of the checkout's. A probe on kartta's crates
commits none, since each of their bumps would leave it behind.

- Parse trees: `tstree <language> <file> [word,...]` prints a file's tree-sitter parse one node per line with its
  field, kind, span and leaf text, under the grammar of the kartta language it names at the version the checkout's
  `Cargo.lock` pins, after it blanks each listed word to spaces; its build stops on a grammar that lock does not pin.
- Syntax census: `census <root> <language>`, beside `tstree`, parses the files of a tree that kartta's walk keeps and
  the language claims, and counts each named node kind by its parent's kind and its field. `--kind` and `--parent`
  count the nodes of one kind under one parent instead, `ERROR` and anonymous tokens included, and `--query` the
  matches of a tree-sitter query, for a shape of more than one level; both print a sample of the sites (`--sample N`,
  20 by default) that does not depend on the walk's order. `--threads N` caps the walk and the parses, which
  otherwise take every core.
- Censuses against a language's own toolchain: `rangecensus` (go/types, run with `GOPROXY=off`), `phpfieldcensus` (PHP
  on the pinned `php:8.5.12-cli` image: `docker run --rm --cpus N -v <dir>:/p:ro php:8.5.12-cli php /p/<file>`), `rust`
  (impl census, impl sites and crate manifests) and `kotlin` (`run.sh kotlinc` compiles a fixture with the pinned
  compiler on the pinned JDK, `run.sh kotlin` runs it; it runs on `darwin-arm64` alone, the one host `archives.tsv` pins
  a JDK for, and refuses a tool at no pin).
- `typescript`, `csharp` and `python` judge the rows of two dumps for `harness edges judge`, which starts them
  (`notes/dump-comparisons.md`).
- Scratch-worktree probes, which no dump bin holds: `through` (callers a walk adds through a parent method),
  `filescope` (file-scope listings), `outside` (`find_implementations` of parents outside the graph) and
  `refreshprobe`. Each is a source file to place in a scratch worktree of kartta, with a `.sub` that adds the census
  hook where it needs one, as its line in `probe list` says.
- Cost probes: `filetimes` (per-file extraction time of a real build, with `onefile` and `langcomments`, where
  `onefile`'s `walk_ms` is the best of each round's extraction minus the parse timed in that round; its output holds
  real paths, so keep it out of anything public), `resolveheap` (heap per resolve under a counting allocator),
  `argbench` (argument read cost) and `wireprobe` (asks through the C ABI wire on a real tree; `at.sh` builds it
  against another checkout).
- Kept as examples, which no harness command runs: `release` (packaging, link, musl, glibc-floor and Windows link
  audits) and `abi` (the C ABI audit).
