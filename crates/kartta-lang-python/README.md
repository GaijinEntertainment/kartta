# kartta-lang-python

Python for the kartta code graph: the functions, classes, fields, calls and imports of Python source.

`Python` implements the `kartta_lang::Language` contract over the `tree-sitter-python` grammar. It claims every file
whose extension is `py` or `pyi`, in any case.

## What a file extracts to

Every function, method and class is a symbol, and so is a variable assigned to a bare name at module level.

A bare name assigned in a class body is a field of its class. So is an attribute a method assigns on its first
parameter, `self.size = size`. That field is declared once, where it is first assigned, unless the class body declares a
member of its name. A static method has no such parameter.

A symbol is qualified by the module its path names and by the classes around it: `pkg.service.Service.greet` for a
method of `Service` in `pkg/service.py`, and `pkg.Service` for a class in `pkg/__init__.py`. A decorated definition
starts at its first decorator. A name that starts with `_` is not exported.

The declarations of a name under `@overload` of `typing` or `typing_extensions` join the last `def` of the name after
them in the same scope, past one under `if TYPE_CHECKING:` or in an `except` clause where another stands, and a call
binds that `def`. A later assignment or import of the name is not read. The declarations stay symbols of their own.
Where no `def` follows, as in a stub or a `Protocol`, a call binds a declaration.

## Calls and uses

A call records its callee and, for a member call, its receiver: `self.greet()` records `greet` on `self`. A member call
on anything but a name records the empty receiver. Where a function gives a name what calls of one class return and
nothing else, `srv = web.Server()`, a call on `srv` also records that call, and it binds the member `Server` holds or
inherits. Where `Server` has no such member, the call binds none, or one by its name alone where `Server` may take it
from elsewhere, as from what its own `__new__` returns.

A call belongs to the function around it. A call in a class body outside every method, or in the class's bases, belongs
to the class. A name in the bases is looked up in the scope around the class.

A bare call of a function or class that a function around the call defines is a local call to that definition, unless a
name nearer the call hides it, as Python's scoping decides. A bare call of a value such a function binds, such as a
parameter, is not recorded. Nor is a bare call of a builtin's name, `list()`, that neither a scope around it nor the
module binds, because it reaches the builtin. The walk does not infer the names a wildcard import binds.

The conventions name the methods of the built-in types and of the standard library's values a script holds most, so a
member call of one, `name.strip()` or `path.read_text()`, binds a member of the name and no free function of the
repository. They list `self`, `cls` and `other` as the receivers of a value of the caller's own type, so a member call
on another name, `sock.close()` inside a class with a `close`, binds no member of the caller's own class.

A member call on a value of a class nothing tells, `connection.execute()`, binds the member of the name that an imported
file declares. It is a guess where the name does not tell the class: a method of the runtime's own values has it, as in
`rows.append(1)`, or a callable of another qualified name does. A function outside every class is a guess in the same
way, unless an import binds the receiver's name, as it does a module's.

Each read, write and update of an attribute or a module-level value is a data site. That holds inside a definition, a
class body included, and outside every definition, at file scope. Where the module binds a name is no site of it. A
`del` counts as a write.

What an attribute binds depends on what it is read on:

- On a method's first parameter, it binds the class around the method, or a base found without a guess.
- On a name that neither a function around it nor the class body it is read in binds, or that a `global` declaration
  gives the module, it takes that name as its owner path. That holds where the module binds the name to a class, a `def`
  or an import, or binds it not at all. The attribute then binds only a member of an owner of that name.
- On anything else, the path is empty, and the attribute binds the one field of the name the file declares. Anything
  else is a value the module binds, a name those scopes bind or an expression that is no name.

A name that no function around it binds, or that a `global` declaration gives the module, uses the module's name
wherever the module binds it, by an import, an assignment, a `def` or a `class`. It binds the declaration in the file or
the one imported module that declares it.

A class body's read or update of a name that body binds is a member of the class. The name reaches no method, nested
class, lambda or comprehension past its first iterable.

## Properties

A read of a property calls the method behind it. `self.size` calls the getter, the method that `property`,
`cached_property` or `abstractproperty` decorates. `self.size = 1` calls the setter, which `@size.setter` decorates, or
`@Box.size.setter` in a subclass. `self.size += 1` calls both.

The accessors of a property share one name, so the signature of each opens with its decorator:
`@size.setter def size(self, value):`.

These call no accessor:

- `Box.size`, which takes the property itself from the class.
- An attribute of a value whose class nothing tells, such as `box.size` where `box` is a parameter.
- A property assigned in the class body, `size = property(get_size)`, or made by any other decorator.

A `del self.size` is recorded as a write, so it reads as a call of the setter where the property has one. A deleter has
no caller.

## Resolution

An import that names a module of the repository includes its file, `a/b/__init__.py` or else `a/b.py`, or failing both
its stub, `a/b/__init__.pyi` or `a/b.pyi`. An absolute module is probed from the repository root, then from each
directory around the importing file. A relative one climbs one directory for each leading dot after the first.

An absolute module that this probe does not find is read from the one directory of the tree that holds its top-level
package: `import kit.part` in `test/` reads `lib/kit/part.py`. A directory that is a package itself, or lies below a
`test` or `tests` directory, does not count. A directory with the package's source comes before one with its stub alone.
Where several directories of that kind hold the package, or a module file of its name lies outside every package in
another directory, the import includes no file.

A from-import also includes each imported name that is a submodule of the package, a namespace package without an
`__init__.py` included. A plain module file has no submodules.

An import that includes no file, such as one of the standard library, is recorded as written. An absolute one also binds
the names it writes, `json` for `import json` or `np` for `import numpy as np`, to code outside the repository, so a
call through such a name or of it binds no function of the repository. It binds none where the repository holds the
module's own file, `a/b.py` or `a/b.pyi`, or that of a name it imports as a submodule, at any depth, as one a `sys.path`
entry reaches, or where one of several directories that hold its top-level package holds the module. A module file
with an `__init__.py` or an `__init__.pyi` in its directory or in one above it does not count for a module of one name:
`functions/datetime.py` is no `datetime`.

A `test_*`, `*_test` or `conftest` file, or a file below a `test` or `tests` directory in any case, is test code. A
`*_pb2` or `*_pb2_grpc` file, or one whose opening comments or module docstring say that a tool
generated it, is generated code.

A free `def main` at module level is an entry point. So is a method whose name opens and ends with `__`, the spelling
Python keeps for the special methods it calls, `__init__` or `__eq__`. So is a property's accessor. No call spells their
names. The `__` spelling is a heuristic, so a class's own `__custom__` is one too.

## Fingerprint

The fingerprint covers the crate's version and source and the grammar's version, node types and table sizes, so a cache
keeps the extractions of each build of this crate apart.
