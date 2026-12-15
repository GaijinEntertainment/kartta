<h1 align="center">kartta</h1>

<p align="center"><b>The last code intelligence tool your agents will need.</b></p>

<p align="center">
  <a href="https://github.com/GaijinEntertainment/kartta/actions/workflows/ci.yml"><img src="https://github.com/GaijinEntertainment/kartta/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://crates.io/crates/kartta-mcp"><img src="https://img.shields.io/crates/v/kartta-mcp.svg" alt="crates.io"></a>
  <a href="https://www.npmjs.com/package/@gaijin/kartta"><img src="https://img.shields.io/npm/v/@gaijin/kartta.svg" alt="npm"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-MIT-blue.svg" alt="MIT licence"></a>
</p>

Agents read text well and navigate code badly. Text is all they get: to learn who calls a function, an agent searches
for its name, reads every file that matches, and tells the calls from the comments, the strings and the namesakes by
itself. That is inefficient, to say the least: the agent pays with a context full of source for an answer a code graph
holds as one edge. It is all the more so because nothing here is new, and the problem itself was solved long ago.

kartta solves that once, for every language. One walk indexes a repository and builds a code graph for each supported
language in it, so a repository of many languages answers through one set of tools: where a symbol is defined, who calls
it and what it calls, where it is used, what implements a type, which files include a file, and what an edit reaches,
beside path and content search.

Languages plug in. A language is a crate that implements one trait: it reads a file's bytes and hands the graph the
definitions, calls and imports it finds there. How it parses them is its own business. The languages kartta ships parse
with tree-sitter grammars, but Jam and Protocol Buffers with readers of their own, and a language it does not ship is
one more such crate, with any parser and whatever semantics its author brings
([`kartta-lang`](crates/kartta-lang/README.md)).

kartta answers LLM agents first, through an MCP server, and serves Rust, Go, Node and C programs as a library.

Its languages are Go, C and C++, Objective-C and Objective-C++, TypeScript, TSX, JavaScript, the script of a Vue
component, Rust, Python, PHP, Ruby, Lua, Bash, Puppet, daslang, Quirrel, BLK, DSHL, HLSL, Java, Kotlin, C#, Jam and
Protocol Buffers.
TypeScript, TSX, JavaScript and Vue share one graph, and so do C, C++, Objective-C and Objective-C++, DSHL and HLSL,
and Java and Kotlin; every other language has its own, and no answer follows a call from one graph into another, such
as a call through FFI.

## Quick start

```sh
cargo install --locked kartta-mcp
claude mcp add --scope user kartta -- kartta-mcp
```

Then ask the agent a question about the repository: the first call builds its index. Other clients, the library and
the bindings are under [Install](#install).

[The crate's README](crates/kartta-mcp/README.md#standing-instructions) holds lines for the agent's standing
instructions that send its structural questions and repository searches to these tools, and what an agent measured with
them.

## What an agent gets

The MCP server gives an agent six tools by default, and each answers a question the agent would otherwise answer by
reading files:

| The agent asks | Tool |
| --- | --- |
| Who calls, references, implements or imports this, and who calls them? | `find_usages` |
| What does an edit of these lines reach? | `find_usages` |
| Does this reach that through calls, and by which chain? | `find_call_path` |
| Show me the source of these three functions, or what this file defines. | `read_definitions` |
| Which lines match this regular expression? | `grep` |
| Which file has this name or matches this glob, and what is in this directory? | `glob` |

`index_stats` shows what each index holds and whether it is still building. Every other call answers for the
repository the server was launched in unless it names another, builds that repository's index on first use, and waits
for a build under way.

A client that builds its own functions on the server sets `KARTTA_TOOLS=explicit` for the explicit set: 19 tools, one
per engine question, with tagged-record answers, `find_symbols`, `find_callees`, `impact_of_change` and
`find_unused` among them ([the crate's README](crates/kartta-mcp/README.md)).

An agent asks by name. It names a symbol, bare or qualified, and needs no file, line or column; a name that nothing
defines answers what the index holds instead. What comes back is small: a caller or a use is one line with its file and
line number, so a list of sites is all the agent has to read. Where the graph bound a call through the module layout
or by its name alone, the answer marks it.

By default the index takes in each edit as the operating system reports it, so an answer describes the code as it is
and not as it was when the session began. On Kubernetes, a caller in a new file was listed 56 ms to 1.4 s after the
write, over five writes.

Structure and text come from one index: the same server answers path search, globs and regular expressions, so the
agent needs no second tool for the lines a graph does not hold. Vendored code answers too: a dependency committed to
the tree is in the graph with the rest, and ranks after the repository's own code. One server holds several
repositories, and `index_stats` lists them all.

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

Queries, each the median of three:

- The uses of `PodSpec` in Kubernetes, counted at 3,387 in 615 files with the first 100 listed: 3.4-4.0 ms.
- The call chain from `Kubelet.Run` to `Kubelet.SyncPod`, 5 hops: 0.7-0.9 ms.
- What an edit of `pkg/kubelet/kubelet.go` reaches, 326 symbols: 98-102 ms.
- The files that include `include/linux/sched.h` within three hops, 33,469 with the first 200 listed: 2.6-2.9 ms.
- The callers of `kfree` in Linux at two hops, which a node cap stops at 499 direct callers with 27,906 turned
  away: 114 ms.
- A `grep` of the whole Linux tree for `spin_lock_irqsave`, 15,892 lines in 3,439 files: 34-35 ms.

## Beside a language server

A language server is the more precise of the two: a compiler stands behind it, and it knows types, generics and
overloads. kartta reads the source without building it, so its graph is an approximation, and it marks the answers it
is less sure of.

What kartta adds is breadth. A language server answers one language, so a repository of Go, shell, Python and C++
needs four of them, and kartta answers all four through the same tools from one index. It needs the files alone,
with no dependencies fetched, no compilation database and no toolchain of the project's language. Because a language is
a crate with any parser behind it, a language nobody wrote a server for can still have a graph. And where a language
server answers about a position in an open file, as an editor needs, kartta answers about a name, across the
repository.

The two work together: kartta for structure and search, a language server for the exact type under a position.

## What kartta does not do

- It ships no Swift, Scala or Dart, among other languages. A file of such a language is still found by path and by
  `grep`.
- It knows no framework. It follows no HTTP route to its handler and no event emitter, and of dependency injection it
  reads only a C# `AddSingleton`, `AddScoped` or `AddTransient` registration that names its implementation by type, as
  a construction of that class. A registration by factory or by instance records nothing.
- No answer crosses from one graph into another, such as a call through FFI.
- Some calls it cannot bind yet: a Go type that satisfies an interface through a method an embedded field promotes, a
  Go call on a field of function type to a function literal or to a function another package assigns to the field, and
  a C or C++ call inside a body that a function-like macro heads.
- It has no edit, rename or semantic search tools. kartta answers questions about code and changes none of it.
- Its index lives in memory. A new server builds it again over its cache, in the time the table above gives.

## Install

The MCP server builds from its crate, and Claude Code adds it for every project of the user:

```sh
cargo install --locked kartta-mcp
claude mcp add --scope user kartta -- kartta-mcp
```

Any other client launches it from `{ "command": "kartta-mcp", "args": [] }`. For the toolchain the build needs, the
tools and the settings, see [the crate's README](crates/kartta-mcp/README.md).

The engine in a Rust program, with every language kartta ships:

```sh
cargo add kartta kartta-languages
```

The C library, for any other language, is one `kartta-ffi-<version>-<target>.tar.gz` per target on the GitHub
release, holding the static library, `kartta.h` and the wire's description
([`kartta-ffi`](crates/kartta-ffi/README.md)).

The Go module, which links the static library `libkartta_ffi.a` from the GitHub release of the same version, named in
`CGO_LDFLAGS` ([the package documentation](bindings/go/doc.go)):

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
  [`kartta-graph`](crates/kartta-graph/README.md) and [`kartta-lang`](crates/kartta-lang/README.md).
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
