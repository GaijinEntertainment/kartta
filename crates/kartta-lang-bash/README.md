# kartta-lang-bash

Bash for the kartta code graph: the functions, aliases, globals and commands of a shell script, and the files it
sources.

`Bash` implements the `kartta_lang::Language` contract over the `tree-sitter-bash` grammar. It claims every file whose
extension is `sh` or `bash`, in any case.

## What a file extracts to

Every function definition is a function symbol, and so is every name that `alias name=value` defines, read without its
quoting. An alias name computed at run time, or one no command can spell, is no symbol.

Every variable assigned outside every function is a variable symbol. The assignment may be bare or behind `export`,
`declare`, `readonly` or `typeset`, and it may stand in an `if` or a loop. An assignment that prefixes a command,
`LANG=C sort`, is no symbol, and neither is one inside a function. Variables on a line that ends in a redirect,
`a=1 b=2 >&2`, are not found.

A zsh script with the extension `sh` is read as Bash. An expansion that only zsh reads, such as `${(k)map}`, is read as
a plain one. Other syntax that only zsh has can leave the function around it without a symbol.

Bash has no namespaces, so the qualified name of a symbol is its name.

## Calls and uses

Every command is a call of its name, read without the quotes around it and the backslashes that quote its characters,
from the function around it. A name computed at run time, `"${DOCKER[@]}" run`, is a call of the expansion as written,
`${DOCKER[@]}`, and binds nothing. A subshell, a loop or a command substitution opens no scope. Outside every function,
a command is a call from file scope, before the script's first definition too. It binds a function or an alias of its
name and never a variable.

The handler of `trap cleanup EXIT` and the completer of `complete -F _tool tool`, named as one word, are uses of them.

## Resolution

A `source` or `.` names a file when its argument is literal, or when a literal tail follows the expansions it starts
with, as in `"$DIR/lib/x.sh"`. An expansion after a literal part names nothing.

A path that starts with `./` or `../` is relative to the sourcing script. Any other path is relative to the root of the
repository, or else matches the only file whose path ends in it at a segment. Each candidate is probed as written, then
with `.sh` and `.bash`. A suffix that two files match under any of those spellings names none.

A `*_test.sh`, `*_test.bash` or `test_*` file, or a file below a `test` or `tests` directory in any case, is test code.
A file whose opening comments say that a tool generated it is generated code. A `main`
function at the top of the script is its entry point.

## Fingerprint

The fingerprint covers the crate's version and source and the grammar's version, node types and table sizes, so a cache
keeps the extractions of each build of this crate apart.
