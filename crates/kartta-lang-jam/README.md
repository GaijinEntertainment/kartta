# kartta-lang-jam

Jam for the kartta code graph: the rules, actions and global variables of a Jam build file.

`Jam` implements the `kartta_lang::Language` contract over a reader of its own, which follows the scanner and the
grammar of Jam 2.5. It claims every file named `jamfile` and every file whose extension is `jam`, in any case.

## What a file extracts to

Every `rule` and `actions` definition is a function symbol spanning its body, signed by its head.

Every variable a file assigns outside every rule's body, with `=`, `+=`, `?=` or `default =`, is a variable symbol at
its first such assignment in the file. An assignment is no symbol when it stands inside a rule's body, assigns a name
the file declared `local`, assigns on targets or assigns a computed name.

Jam has no namespaces, so the qualified name of a symbol is its name.

## Calls and uses

A statement that starts with a word no assignment follows invokes the rule it spells, and so does the first word inside
brackets. Each is a call from the rule around it, or from file scope. A call binds a rule of its own file, else of the
files its includes reach, else the one rule of its name.

Every `$(name)` in an argument, a condition or an action's body reads the global `name`. A rule's arguments, its named
parameters, a `local` and a `for` loop's variable are no globals. A read binds the variable its file assigns, else the
one the files it includes assign. Failing both, a name that few files assign binds the variable that the files those
reach assign.

## Resolution

An `include` names the first file of its list. A path that starts with expansions, as `$(TOP)/rules.jam` does, names
its literal tail from the root of the repository, or else the only file whose path ends in it at a segment. A literal
path names a file beside the including one, or else one from the root. An expansion after the literal part names
nothing.

A word of a list that the public Dagor Engine's build rules include a jamfile for is an include of that jamfile,
wherever a file assigns the list:

- A word of `UseProgLibs` or `ImportProgLibs`, `engine/kernel`, names what
  `include $(Root)/prog/engine/kernel/jamfile` names.
- A word of `UseRootLibs` names what `include $(Root)/<word>/jamfile` names.
- A word of `Dependencies` names what an `include` of the path it spells names.

A word of `Sources`, or of `Sources(<target>)`, is an include of the file the target builds, as the public Dagor
Engine's build rules compile it. That is the file below the directory the last `Location` assigned before it names.
Where no `Location` the extraction can spell holds, it is the file beside the build file. A word that holds an expansion
names nothing.

Such a file belongs to another language, which the Jam graph does not hold, so the include binds no call and no read.

## Fingerprint

The fingerprint covers the crate's version and source, which holds the reader, so a cache keeps the extractions of each
build of this crate apart.
