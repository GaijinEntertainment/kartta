<h1 align="center">kartta</h1>

<p align="center"><b>The last code intelligence tool your agents will need.</b></p>

<p align="center">
  <a href="https://github.com/GaijinEntertainment/kartta/actions/workflows/ci.yml"><img src="https://github.com/GaijinEntertainment/kartta/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://crates.io/crates/kartta-mcp"><img src="https://img.shields.io/crates/v/kartta-mcp.svg" alt="crates.io"></a>
  <a href="https://www.npmjs.com/package/@gaijin/kartta"><img src="https://img.shields.io/npm/v/@gaijin/kartta.svg" alt="npm"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-MIT-blue.svg" alt="MIT licence"></a>
</p>

An agent that wants to know who calls a function searches for its name. Then it reads every file that matched and
sorts the calls from the comments, the strings and the namesakes by itself. It pays with a context full of source for
an answer that a code graph holds as one edge. The problem is old and was solved long ago, only not for agents.

kartta indexes a repository in one walk. It builds one graph for each [family of supported languages](#languages)
in the repository. The agent uses the same tools for all of them. It can ask where a symbol is defined and used, who
calls it and what it calls, what implements a type, which files include a given file, and what an edit reaches. Path
and content search use the same index.

It answers LLM agents first, through an MCP server. Rust, Go, Node and C programs use it as a library.

## What it saves

We gave the agent the name of a function or type that a change would affect. We asked which files contained functions
that reached it within three levels of callers. We left out tests and generated files.

We ran the same agent 12 times with kartta and 12 times without it in three private repositories. With kartta, the
agent used the default tools and the [standing instructions](crates/kartta-mcp/README.md#standing-instructions).

| Over the 12 runs | With kartta | Without | Difference |
| --- | --- | --- | --- |
| Tokens, in total | 0.96M | 2.47M | 61% fewer |
| Seconds, mean a run | 12.8 | 31.6 | 60% fewer |
| Tool calls, mean a run | 3.3 | 9.7 | 66% fewer |

With kartta the agent named more of the affected files on some questions and the same number on the rest. In each row
of the table, the difference exceeded the spread between two runs of the same question.

That kind of question suits kartta, because the agent starts from a place in the code and explores outward. On other
work in the same repositories kartta did not save tokens:

- Reviewing an incomplete change took 30% fewer seconds, with token use inside the spread between runs.
- Planning a change from its description took 27% fewer seconds, with token use inside that spread too.
- On the coding tasks, the agent started at the repository root and named the files to change. It made no edits.
  With kartta it named more of those files on some tasks and the same number on the rest. The differences in file
  count, token use and time were all within the spread between runs.

In all of this work the agent reads the code it is judging or changing, and kartta does not replace that reading. A
harness that makes the agent read a file in full before it edits adds to the reading. kartta still helps there: it
shows the agent what a change touches, where the agent would otherwise find out file by file.

We ran one model at one effort, so these figures say nothing about other models or other repositories
([the setup](crates/kartta-mcp/README.md#measured)).

## Quick start

To build the MCP server, you need Rust 1.92 or later and a C compiler for the grammars.

```sh
cargo install --locked kartta-mcp
```

For Claude Code, add the server to all your projects:

```sh
claude mcp add --scope user kartta -- kartta-mcp
```

For other MCP clients, use `{ "command": "kartta-mcp", "args": [] }`.

To have the agent use kartta before its built-in search, give it the
[standing instructions](crates/kartta-mcp/README.md#standing-instructions). For Claude Code, put the two instructions
in `CLAUDE.md`.

Ask the agent who calls a function in your repository. The first such query builds the index.

For the library and bindings, see [Install](#install).

## What an agent gets

Of the seven default tools, six answer questions about the code:

| The agent asks | Tool |
| --- | --- |
| Who calls, references, implements or imports this, and who calls them? | `find_usages` |
| What does an edit of these lines reach? | `find_usages` |
| Does this reach that through calls, and by which chain? | `find_call_path` |
| Show me the source of these three functions, or what this file defines. | `read_definitions` |
| Which lines match this regular expression? | `grep` |
| Which file has this name or matches this glob, and what is in this directory? | `glob` |
| Does the repository already have code for this, before I write it? | `find_existing` |

One server can index several repositories. The seventh tool, `index_stats`, lists them and shows what each index holds
and whether it is still building. It does not start a build or wait for one.

Unless the agent names another repository, the six query tools use the repository where the server started. The
first query for a repository builds its index. If a build is under way, the query waits for it.

The agent can give a bare or qualified symbol name without a file, line or column. If the index has no definition for
that name, kartta suggests similar names when it finds them.

The answers are small: a caller or a use is one line with its file and line number. Where the graph bound a call
through the module layout or by its name alone, the answer marks it.

By default kartta updates the index when the operating system reports a change. An answer can miss a recent edit until
the index updates. On Kubernetes, the delay before a caller in a new file appeared in the answer ranged from 56 ms to
1.4 s over five writes.

Structure and text come from one index, so the agent needs no second tool for the lines a graph does not hold. A
dependency committed to the tree is in the graph too. It ranks after the repository's own code.

A client that builds its own functions on the server sets `KARTTA_TOOLS=explicit`. That gives 21 tools, one per engine
question, with tagged-record answers, `find_symbols`, `find_callees`, `impact_of_change` and `find_unused` among them
([the server's README](crates/kartta-mcp/README.md)).

## What kartta is after

- One call answers the agent's question, in as few tokens as the answer needs.
- Every language of a repository answers through the same tools. A language is a plug-in.
- It needs the files and nothing else: no build, no fetched dependencies, no toolchain.
- It reads syntax, so its graph is an approximation, and it says so. An answer marks what it bound loosely and counts
  what it left out. It prefers a false edge, which costs the agent one read, to a missing edge, which leaves the agent
  blind.
- It stays fast and small on very large trees, and follows the tree as it changes.
- It has two surfaces: the MCP server for agents, and the engine for a program that embeds it.

## What it is not

- Not a compiler or a language server. It reads the types the source spells and infers no others, so it checks no types
  and cannot tell what a compiler would deduce. For the exact type under a position, use a language server; the two
  work together.
- Not an editor. It answers questions about code and changes none of it: no edit, no rename, no refactoring.
- Not a semantic search. It answers from structure and text, so the same question gets the same answer.
- Not a framework model. It follows no HTTP route to its handler, no event emitter and no dependency injection
  container.
- Not a cross-language linker. Some languages, such as Java and Kotlin, share a graph. kartta cannot follow a call
  from one graph into another, for example through FFI. So far, following such calls well has taken a model's
  inference. No method cheap enough for kartta has proved useful yet.
- Not a database. The index lives in memory, and a new server rebuilds it over a cache.

## Languages

Go, C and C++, Objective-C and Objective-C++, TypeScript, TSX, JavaScript, the script of a Vue component, Rust,
Python, PHP, Ruby, Lua, Bash, Puppet, daslang, Quirrel, BLK, DSHL, HLSL, Java, Kotlin, C#, Jam and Protocol Buffers.

Some of them share a graph ([`kartta-languages`](crates/kartta-languages/README.md#families)). A file of a language
kartta does not ship is still found by path and by `grep`.

A language is a crate that implements one trait. It reads a file's bytes and hands the graph the definitions, calls
and imports it finds there; how it parses them is its own business. Most of the shipped languages parse with
tree-sitter grammars, Jam and Protocol Buffers with readers of their own. A language kartta does not ship is one more
such crate, with any parser ([`kartta-lang`](crates/kartta-lang/README.md)).

## On real repositories

Figures of the 0.6.0 server on Kubernetes at `ce9710e5` and Linux at `7cd8495c0`, on an Apple M5 Max at 8 threads:

| | Kubernetes | Linux |
| --- | --- | --- |
| Files | 32,100 | 97,373 |
| Symbols | 540,732 | 2,183,727 |
| Calls | 1,218,816 | 4,648,492 |
| First build | 3.2-3.9 s | 23.7-26.0 s |
| Build over a warm cache | 0.9 s | 3.8 s |
| Peak memory of the first build | 625-640 MB | 1,753-1,784 MB |
| Resident memory of the idle server | 422-427 MB | 1,587-1,603 MB |

Queries through the explicit tool set, each the median of three:

- The uses of `PodSpec` in Kubernetes, counted at 3,387 in 615 files with the first 100 listed: 3.4-4.0 ms.
- The call chain from `Kubelet.Run` to `Kubelet.SyncPod`, 5 hops: 0.7-0.9 ms.
- What an edit of `pkg/kubelet/kubelet.go` reaches, 326 symbols: 98-102 ms.
- The files that include `include/linux/sched.h` within three hops, 33,469 with the first 200 listed: 2.6-2.9 ms.
- The callers of `kfree` in Linux at two hops, which a node cap stops at 499 direct callers with 27,906 turned
  away: 114 ms.
- A `grep` of the whole Linux tree for `spin_lock_irqsave`, 15,892 lines in 3,439 files: 34-35 ms.

## Install

To install the MCP server, see [Quick start](#quick-start). For its build requirements, tools and settings, see
[the server's README](crates/kartta-mcp/README.md).

The engine in a Rust program, with every language kartta ships:

```sh
cargo add kartta kartta-languages
```

The C library, for any other language, is one `kartta-ffi-<version>-<target>.tar.gz` per target on the GitHub
release, holding the static library, `kartta.h` and the wire's description
([`kartta-ffi`](crates/kartta-ffi/README.md)).

For Go, get `libkartta_ffi.a` from the GitHub release that matches the module version. In `CGO_LDFLAGS`, use `-L`
with the directory that contains the library, as shown in the [package documentation](bindings/go/doc.go). To install
the module:

```sh
go get dev.gaijin.team/go/kartta
```

The npm package, for Node 24 or later, which installs the addon of its host's target
([README](bindings/node/README.md)):

```sh
npm install @gaijin/kartta
```

## Support

A release ships every channel for the same targets, and no artifact for a target outside them
([ADR 4.46](design-docs/adr/4.46-release-scope.md)):

- macOS on arm64.
- Linux on x64 and arm64, each with glibc from 2.28 and with musl.
- Windows on x64, with MSVC. The Go module links a `x86_64-pc-windows-gnu` archive instead, because cgo's linker
  refuses the MSVC one.

## Status

A release is one cut of every artifact at one version. No surface is frozen, so a later release
may change the MCP server's tools, the C ABI and every crate's API. Notes for each release are on its GitHub release.

## Documentation

- The engine: [`kartta`](crates/kartta/README.md), and its MCP server [`kartta-mcp`](crates/kartta-mcp/README.md).
- The bindings: the C ABI [`kartta-ffi`](crates/kartta-ffi/README.md), [Go](bindings/go/doc.go) and
  [Node](bindings/node/README.md).
- The building blocks: [`kartta-walk`](crates/kartta-walk/README.md), [`kartta-fs`](crates/kartta-fs/README.md),
  [`kartta-fuzz`](crates/kartta-fuzz/README.md), [`kartta-cache`](crates/kartta-cache/README.md),
  [`kartta-graph`](crates/kartta-graph/README.md), [`kartta-legend`](crates/kartta-legend/README.md) and
  [`kartta-lang`](crates/kartta-lang/README.md).
- The languages: [`kartta-languages`](crates/kartta-languages/README.md), and one crate each:
  [Go](crates/kartta-lang-go/README.md), [C, C++, Objective-C and Objective-C++](crates/kartta-lang-cpp/README.md),
  [TypeScript, TSX, JavaScript and Vue](crates/kartta-lang-jsts/README.md), [Rust](crates/kartta-lang-rust/README.md),
  [Python](crates/kartta-lang-python/README.md), [PHP](crates/kartta-lang-php/README.md),
  [Ruby](crates/kartta-lang-ruby/README.md), [Lua](crates/kartta-lang-lua/README.md),
  [Bash](crates/kartta-lang-bash/README.md), [Puppet](crates/kartta-lang-puppet/README.md),
  [daslang](crates/kartta-lang-daslang/README.md), [Quirrel](crates/kartta-lang-quirrel/README.md),
  [BLK](crates/kartta-lang-blk/README.md), [DSHL and HLSL](crates/kartta-lang-dshl/README.md),
  [Java and Kotlin](crates/kartta-lang-jvm/README.md), [C#](crates/kartta-lang-csharp/README.md),
  [Jam](crates/kartta-lang-jam/README.md) and [Protocol Buffers](crates/kartta-lang-proto/README.md).
- The decisions in force: [design-docs/ADR.md](design-docs/ADR.md).
- [Contributing](CONTRIBUTING.md), [releasing](RELEASING.md), [security](SECURITY.md), and the
  [MIT licence](LICENSE).
