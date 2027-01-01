# kartta-lang-dshl

DSHL and HLSL for the kartta code graph: the shaders, blocks, macros and variables of Dagor Engine shader source, the
functions, structures and globals of the HLSL it holds, the calls between them and the files they include.

`Dshl` implements the `kartta_lang::Language` contract over the `tree-sitter-dshl` grammar. It claims every file whose
extension is `dshl`, in any case. `Hlsl` claims every `.hlsl`, `.hlsli` and `.glsl` file, in any case, into the same
graph, the family `dshl`, since a DSHL file includes HLSL files and its HLSL calls and reads what they declare. A
`.glsl` file is read as HLSL: an `hlsl { }` block that includes one compiles its text as the block's own.

## What a file extracts to

Each name of a `shader` is a class. A `block` is an interface and a `macro` is a macro. A render pass, a render pass
group and a framebuffer layout are each a class.

At file scope, a variable or a sampler is a variable. Inside a shader, a block or a macro it is a field of that
declaration, and a `local` variable is no symbol. A preshader binding is a field, a `bool` is a constant, and an
`interval` is an enum whose ranges are its variants.

DSHL has one namespace per compilation, so a declaration at file scope is qualified by its own name: `frame_tex`, and
`water.foam_tex` for a field of `water`.

A `define_macro_if_not_defined` is a macro flagged as a fallback. The build skips it where a game defines the macro
first, so a call bound to it may run the game's own.

A `supports` statement makes each block it names a parent of the shader or block around it, of every name of a shader
with several.

The text of an `hlsl { }` block is HLSL, read as an HLSL file is, and its `#include` lines are includes. The block of a
preshader binding, which declares the HLSL side of the variable the binding reads, is left out.

HLSL is read through the C++ extraction of `kartta-lang-cpp`. That extraction reads a copy of the text in which what
HLSL writes and C++ does not is blanked and every byte keeps its offset. The copy blanks:

- A qualifier such as `out` or `groupshared` before a name.
- A semantic, a `register` or a `packoffset`.
- An attribute such as `[numthreads(8, 8, 1)]`.
- The head and braces of a `cbuffer` or a `tbuffer`.

In HLSL, a function, a structure and its fields and a global are symbols, as C++ names them. A `#define` with a
parameter list is a macro that a call of its name binds, whatever count of arguments it passes, unless HLSL itself
defines a function or a method of its name. Where the file defines such a name more than once, a call binds the nearest
definition above it that no `#undef` ends and that stands in no other branch of a conditional around the call. Where
there is none, the call binds what the file includes. In the text of a DSHL `macro`, a call reads the definitions of
that text alone, and resolves by its name where only the rest of the file defines it.

Each name that the text of a `#define` passes arguments to is a call. The macro makes it, or file scope where the
`#define` is no macro. It binds as a call in a function of the file does, and a definition below the text answers it
where none above it is in force. A parameter of the `#define`, a name that `##` builds and a member call are not
recorded. A `#define` without parameters whose text is one name, `#define BlurPixels Blur9`, gives that name to each
call of its own where it is in force.

A `cbuffer` is a namespace symbol whose members stay globals. Every declaration outside a body is exported, since an
include pastes its file's text in.

## Calls and uses

A macro invocation is a call of the macro, made by the declaration around it, or from file scope outside every
declaration.

A name that a condition, an `assume`, a `##if`, `##bool` or `##declare` directive, a preshader value or an initial value
reads is a use. Keyword-like values, intrinsics and hardware features are not.

In HLSL, a call spelled by a scalar, vector or matrix type, `float4(...)`, or by an intrinsic function,
`saturate(...)`, is not recorded. Nor is a member call on a parameter or a local declared as an HLSL object type,
`Texture2D t` and then `t.SampleLevel(...)`. Nor is a call of an object's method, `SampleLevel` or `Load`, on a value
whose type the file does not name, as a global's. A call written from the root, `::f(x)`, binds only a function
that no namespace and no structure holds.

## Resolution

The shader compiler looks an include up in the directories its build configuration states, then beside the including
file. The resolver matches a spelling against the files whose path ends in it, and the only such file is the answer.

Of several such files, the nearest shares the most directories with the including file. The resolver asks each
configuration that compiles the including file which of them it finds. Where no configuration compiles that file, it
asks each one that searches a directory above it:

- Where one of them finds the nearest, or none finds a file, the nearest is the answer.
- Otherwise the answer is the one file that all those that find one find. The include is kept as an import where they
  find different files, or where two files are equally near and no configuration finds one.

A configuration is a `.blk` file in a directory above a `.dshl` file that states an `incDir`, or an `includePath` in its
`source` block. It searches its own directory and then each directory it states, first below its own directory and then
below each `mountPoint` it states. It compiles each `file` that its `source` block lists, and what such a file includes,
directly or in turn. The files it includes count as its own text.

A spelling that climbs, `../common.dshl`, is relative to the including file. An HLSL `#include`, of an HLSL file or of
an `hlsl { }` block, takes the file of its spelling beside the including file first, where the compiler looks first.
Where there is none, it resolves as any other include does.

A use binds what its own file declares, else what the one file it includes directly declares, else what the one file
those include in turn declares. A name two files of one such step declare binds neither.

What a file reaches through an include that another file writes of a file outside its own directory is the copy beside
the first file, where there is one. A game's configuration lists the game's own directory first, so a shared file's
include takes the game's copy.

## Fingerprint

The fingerprint covers the crate's version and source and the grammar's version, node types and table sizes, so a cache
keeps the extractions of each build of this crate apart.
