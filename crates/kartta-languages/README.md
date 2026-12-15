# kartta-languages

Every language the kartta code graph ships, as one set to build an engine with, or a selection of them by name.

kartta's engine names no language of its own: `Engine::build` takes the languages to build with, each a value
implementing `kartta_lang::Language`. kartta's own twenty-four live in eighteen language crates, `kartta-lang-jsts`
holding four and `kartta-lang-cpp`, `kartta-lang-dshl` and `kartta-lang-jvm` two each. `all()` gives every one of them.
`select(names)` gives the ones a list names, for a consumer that takes the list from its own caller. A consumer of
either function names none of those crates.

| Name         | Crate                 | Files                                                                    |
|--------------|-----------------------|--------------------------------------------------------------------------|
| `go`         | `kartta-lang-go`      | `.go`                                                                    |
| `cpp`        | `kartta-lang-cpp`     | `.c`, `.cc`, `.cpp`, `.cxx`, `.h`, `.hh`, `.hpp`, `.hxx`, `.inl`, `.inc` |
| `typescript` | `kartta-lang-jsts`    | `.ts`, `.mts`, `.cts`                                                    |
| `tsx`        | `kartta-lang-jsts`    | `.tsx`                                                                   |
| `javascript` | `kartta-lang-jsts`    | `.js`, `.jsx`, `.mjs`, `.cjs`                                            |
| `daslang`    | `kartta-lang-daslang` | `.das`                                                                   |
| `quirrel`    | `kartta-lang-quirrel` | `.nut`                                                                   |
| `blk`        | `kartta-lang-blk`     | `.blk`                                                                   |
| `rust`       | `kartta-lang-rust`    | `.rs`                                                                    |
| `python`     | `kartta-lang-python`  | `.py`, `.pyi`                                                            |
| `bash`       | `kartta-lang-bash`    | `.sh`, `.bash`                                                           |
| `php`        | `kartta-lang-php`     | `.php`, `.phtml`                                                         |
| `ruby`       | `kartta-lang-ruby`    | `.rb`                                                                    |
| `lua`        | `kartta-lang-lua`     | `.lua`                                                                   |
| `puppet`     | `kartta-lang-puppet`  | `.pp`                                                                    |
| `dshl`       | `kartta-lang-dshl`    | `.dshl`                                                                  |
| `objc`       | `kartta-lang-cpp`     | `.m`, `.mm`                                                              |
| `java`       | `kartta-lang-jvm`     | `.java`                                                                  |
| `kotlin`     | `kartta-lang-jvm`     | `.kt`, `.kts`                                                            |
| `hlsl`       | `kartta-lang-dshl`    | `.hlsl`, `.hlsli`, `.glsl`                                               |
| `csharp`     | `kartta-lang-csharp`  | `.cs`                                                                    |
| `jam`        | `kartta-lang-jam`     | `jamfile`, `.jam`                                                        |
| `vue`        | `kartta-lang-jsts`    | `.vue`                                                                   |
| `proto`      | `kartta-lang-proto`   | `.proto`                                                                 |

`NAMES` lists the names in this order, which is the order `all()` gives the languages in.

## Families

The languages of one family share a graph, in which their files resolve against each other. Four families hold more
than one language:

- `jsts`: `typescript`, `tsx`, `javascript` and `vue`.
- `cpp`: `cpp`, which reads C as well, and `objc`, which reads Objective-C and Objective-C++.
- `dshl`: `dshl` and `hlsl`.
- `jvm`: `java` and `kotlin`.

Every other language is a family of its own, with a graph of its own.

## Order

Each language claims its files by extension, and Jam its `jamfile`s by name too, both in any letter case. No two claim
the same file. The engine hands a file to the first language that claims it. So the order decides only the order the
engine lists the graphs and counts of the languages in, and that a consumer's own language put after them gets only the
files none of them claims.

## Selection

`select` takes the names as `NAMES` spells them, exactly, and gives their languages in the order of `NAMES`, each once
however often it is named. A name that is not one of `NAMES` fails the whole selection with `UnknownLanguages`, whose
message names every such name and lists `NAMES`. An empty list of names selects no language, which builds an engine that
indexes the tree and holds no graph.

TypeScript, TSX, JavaScript and Vue are four languages of one family, `jsts`, and each is selected by its own name.
Naming `typescript` without `tsx` builds the `.ts`, `.mts` and `.cts` files into the family's graph and leaves the
`.tsx` files out of every graph. The index still holds them, but nothing they define is in a graph, so a call from a
`.ts` file into a component of one binds to nothing and counts as unresolved. Naming any other part of the family leaves
the rest out the same way.

Java and Kotlin are the two languages of the family `jvm`, selected each by its own name the same way: naming
`kotlin` without `java` builds the `.kt` and `.kts` files into the family's graph and leaves the `.java` files out of
every graph, and naming `java` without `kotlin` leaves the Kotlin files out.

Every language is a value without state, so the set and a selection allocate only the vector that holds them. Every
grammar is compiled into a consumer of this crate whatever it selects; one that wants fewer grammars in its build
depends on the language crates it wants instead.
