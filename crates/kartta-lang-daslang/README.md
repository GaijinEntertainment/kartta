# kartta-lang-daslang

Daslang for the kartta code graph: the definitions, calls and requires of daslang source.

`Daslang` implements the `kartta_lang::Language` contract over the `tree-sitter-daslang` grammar. It claims every file
whose extension is `das`, in any case.

## What a file extracts to

The grammar reads only the second-generation syntax, which a file opts into with a top-level `options gen2`. Without it,
or with `options gen2 = false`, a file extracts to nothing.

Every `def`, `struct`, `class`, field, `enum`, `bitfield`, `variant`, `tuple`, `typedef` and global `let` or `var` is a
symbol, qualified by the file's `module` clause: `ui.draw`, and `ui.Button.press` for a member of `Button`. The clause
also names the file's package. Inside a type, a `def` is a method, and a `struct` or `class` names its `: Parent` as its
parent. An `[implements(Name)]` annotation on either is recorded as an assertion that the type implements `Name`.

## Calls and uses

A call records its callee and, for a member call, its receiver: the object when it is a bare name, and the empty
receiver otherwise. A module-scoped call `mod::f()` keeps `mod` as its receiver, so it binds the `f` that a file it
requires defines where that file declares `module mod`. A construction `T(...)` or `new T(...)` is a call of `T`.

Applied in place, a block keeps its calls in the enclosing `def`. Stored in a name, it gives its calls to no symbol.

The conventions list `self` as the receiver of a value of the caller's own type, so a member call on another name,
`child.init()` inside an `init`, binds no member of the caller's own class. They list `super` as the receiver of the
caller's base class, so `super.m()` binds the base's `m`.

A function's address, `@@f`, is a use of `f`. It is the one form daslang passes a function as a value in. The use binds
as a call of the name does: the function of the name its own file declares, else the one a file it requires exports,
else the one such a file declares `private`. `@@mod::f` binds the `f` its own file declares where `mod` is its own
module, and as `mod::f()` does otherwise.

A name read as a value is a use of the global constant or variable of its name, written bare or as `mod::x`, unless a
binding the compiler looks up first holds it. Those bindings are:

- An `assume` alias or a `let` or `var` of an enclosing block, from its declaration on.
- An argument of the function or of an enclosing block.
- A variable of an enclosing loop or comprehension.
- In a method that is not `static` or that `[class_method]` or `[explicit_const_class_method]` gives `self`, `self` and
  the fields its class declares.

`=`, `<-` and `:=` write their target. An operator that assigns, `+=` or `<<=`, and `++` or `--` update it. A name a
pipe passes a value to, `x |> f`, is no read: the compiler calls it.

Such a use binds as a function's address does. It never binds a variable, a constant or an enum that only the files
requiring its file reach, since code compiled where it is written reads only a global its own module reaches. Quoted
code records no such read.

Code that a macro takes as data runs where its result is compiled, not where it is written. So a call or a construction
in it is no call of the enclosing `def`: `quote(foo())` calls `quote` and uses `foo`, which the compiled code names.
That code is:

- The argument of `quote`, `qmacro`, `qmacro_block`, `qmacro_block_to_array`, `qmacro_expr` and `qmacro_type`.
- The argument after the name of `qmacro_function` and `qmacro_variable`, or after the name and the class of
  `qmacro_method`.
- The pattern of `qmatch`, `qmatch_block` and `qmatch_function`, whose matched expression runs.

A block after the call is its last argument. The expression of a `qmacro` splice, `$e`, `$i`, `$v`, `$b`, `$a`, `$t`,
`$c` or `$f`, runs, so its calls belong to the enclosing `def`. The arguments of a `$c(name)(...)` splice are data.
`_::f`, the compiler's name for the scope that compiles the code, names what a bare `f` does.

A bare use that its own file and the files it requires leave unbound binds the one definition the files requiring its
file bind it to. Quoted code compiles in the file that expands the macro, which is the one that requires what the code
names.

## Resolution

A `require` or an `include` that names a file is an include of it. One that names no file is an import, kept as written.

The resolver reads the repository's file names as the module index, because a module almost always declares its own file
stem:

- A relative `include`, or a relative `require` that ends in `.das` or `.das_project`, names that path from the
  importer.
- Another relative `require` names the `.das` file of its module name under the importer's directory.
- A dotted or slashed specifier names the first file it reaches under the importer's directories, then the one file
  whose path ends with it, then the one whose path ends with what follows its first component, then the one file named
  for its last component.
- A bare name names the one file named for it.

A specifier two files could satisfy names neither, and every match is case-sensitive.

A file under a `test` or `tests` directory in any case, or named `*_test.das` or `test_*.das`, is test code. A file
named `*.gen.*` or `*_gen.*`, or whose leading comments carry `@generated`, `DO NOT EDIT` or `Code generated`, is
generated code. A `def` that carries an annotation other than a compile hint of the runtime, such as `[unused_argument]`
or `[no_aot]`, is an entry point, because the annotation registers it with what calls it.

## Fingerprint

The fingerprint covers the crate's version and source and the grammar's version, node types and table sizes, so a cache
keeps the extractions of each build of this crate apart.

## Licence

The crate is MIT, and the `tree-sitter-daslang` grammar it links is BSD-3-Clause.
