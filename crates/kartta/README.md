# kartta

Multi-language code graph engine: repository file index, tree-sitter extraction, graph queries.

kartta walks a repository once and extracts symbols and references per language, on tree-sitter grammars for all but Jam
and Protocol Buffers, which have readers of their own. It answers queries over the resulting code graph: symbol lookup,
call and reference edges, path and content search.

This crate is the entry point. It owns the engine and re-exports the types that cross its API boundary, so ordinary use
needs no direct dependency on the `kartta-*` building blocks. An MCP server over the same engine ships separately as
`kartta-mcp`. The Go and Node bindings call the engine through `kartta-ffi`: Go over its C ABI, Node through the addon
crate `kartta-node`.

The engine names no language of its own. It is handed the languages to build with, each a value implementing
[`kartta-lang`](https://crates.io/crates/kartta-lang)'s `Language` trait, so a language kartta does not ship plugs in as
one more crate. [`kartta-languages`](https://crates.io/crates/kartta-languages) gives every language kartta ships, or
the ones a list of names selects.

Status: the engine builds the file index and each language family's graph of definitions, calls and uses from one walk.
The walk reads each claimed text file once. It reads a file twice only in two cases: the shared cache holds the file's
extraction in a form the build cannot read, or a language's resolver asks for the file again, as configuration it reads.

Each graph answers callers, callees, references and call paths, resolving calls when a query asks. It also answers the
files that include a file, the implementors of a type and what a change to a range of a file's lines reaches, and it
searches definitions by the words of their names and paths.

The engine answers what a change to regions across families reaches. It counts how many files each language claimed, and
how many of them the walk read, the cache held and the graph holds. It answers how every call site of each family binds,
resolved on the index's threads. It also answers the text of definitions with the doc comments above them, read from
their files when asked.
