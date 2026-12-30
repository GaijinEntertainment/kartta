# kartta-legend

A map's legend explains its symbols, and this crate is the legend of kartta's code graph: it holds the description of
each symbol, and finds by it the code that already serves a need.

The author of a new function knows what it has to do, and not the name an existing one goes by. `find_existing` takes
the need in a few phrasings and answers the definitions other code can use, grouped by Go package or by file, each with
its signature and the first line of its documentation, where it has them. It counts what its limit left out, and the
count can be too low on a C or C++ tree.

`kartta-mcp` serves it as the tool `find_existing` of its explicit set.

## What it searches

A definition is scored by the words the phrasings share with these texts:

- its qualified name;
- the last three segments of its file's path;
- the first 30 words of its documentation: its Python docstring, or the comment directly above it without Rust's `//!`;
- the first 30 words that document its directory: the README there, then the comment above a Go `package` clause;
- the words of its signature that its name does not hold, each at half the weight;
- the first 30 words of the summary its file opens with, each at half the weight: the first paragraph that describes
  something in a Python module docstring, or in the comments above the file's code and its imports.

In the comments a file opens with, these paragraphs describe nothing: a license, a copyright, the names of authors, an
order to an editor, the file's own name, and a title without a full stop on the first line, directly above a copyright,
which most often names the project.

A definition that more files name goes before its equals. For a method, the files that name its type count. The
files that use a name are shared out among its definitions, so the `logger` that every module defines for itself does
not count as widely used.

## How it ranks

- A word counts more the fewer definitions have it. For the phrasings that hold it, it counts `1 + ln n` times for `n`
  of them, so a rare word of one phrasing holds its own beside a common word of several.
- The words of all sources add up before they saturate, as in BM25F, with the values `task_files` ranks under.
- Two words meet when their stems share their first six letters. Two words of a phrasing that are neighbors once the
  common words are out also ask for the name that writes them as one: `wait for the group` asks for `waitgroup` too.
- A phrasing that is a name, such as `parse_url` or `Url.parse`, puts a definition of that name before all others,
  whichever separator the language writes, though code vendored into the tree still comes last. Where several have the
  name, it is the one that ranks best for all the phrasings together, and the others keep their rank, since a guessed
  name can belong to something else. A generic type that the graph names with its count of type parameters goes by its
  name alone too.
- A package or a file ranks by its best three definitions, each counted half as much as the one before.
- Generated code, test code, fields, enum variants, namespaces, what a module keeps to itself and what a function holds
  in its body never answer, nor does a Go `main` package. The graph flags the files that are generated. What a directory
  named `test`, `tests` or `__tests__` holds is test code.
- A C or C++ definition in a file that no other includes answers at its declaration in a header that the file reaches
  through its includes, and not at all without one. Where the declaration has no documentation, the answer shows the
  first line of the definition's. The graph does not hold the access of a C++ member, so a private one in a header
  answers too.
- Vendored code goes after the tree's own, and so does what is in a Unity project's `Assets/Plugins` and in the
  `Packages` beside its `Assets`.

No model, no embedding and no network take part, and the same phrasings over the same tree give the same answer.

## Where the documentation comes from

A `Documentation` is the `reader` of the engine that it is built with. The walk hands it each file once, with the
definitions extracted from it, and it keeps one record for each definition that has documentation, fields and enum
variants included, for each file that opens with a summary, and for each directory with a README or a package comment.
Text that documents none of these is not kept, and neither is what a generated file says, of itself or of its package.

A record holds the position of its definition among those of the file, which the graph's `Definition::position` gives
too, and the words as 32-bit hashes. The records of one file stand together, since an edit replaces them all. An answer
reads the line it shows from the file itself, and shows none of a file whose size changed since it was indexed.

The records are in temporary files that go when the process does, and memory holds none of them. A search reads them and
every name and signature of the graph once, so it takes time in proportion to the tree. A refresh adds the records of
the files it read again. Once a temporary file holds more than twice its size at the last rewrite and 1 MiB, it is
rewritten in place without the records that were replaced, so it does not grow with the number of edits.
