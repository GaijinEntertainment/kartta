//! Python for the kartta code graph: the functions, classes, fields, calls and imports of Python source.
//!
//! [`Python`] implements [`Language`] over the `tree-sitter-python` grammar. It claims every file whose extension is
//! `py` or `pyi`, in any case.
//!
//! # What a file extracts to
//!
//! Every function, method and class is a symbol, and so is a variable assigned to a bare name at module level, each
//! name of a chain: `a = b = 1` defines both, and `a, b = 1, 2` defines nothing. A name assigned in a class body so,
//! `name: str = ""` or `count = 0`, is a field of its class, and so is an attribute a method assigns on its first
//! parameter, `self.size = size`, declared once where it is first assigned unless the class body declares a member of
//! its name; a static method has no such parameter. A symbol is qualified by the module its path names and by the
//! classes around it: `pkg.service.Service.greet` for a method of `Service` in `pkg/service.py`, and `pkg.Service` for
//! a class in `pkg/__init__.py`; a root `__init__.py` names no module. A definition nested in a function is qualified
//! by the module alone, is no member of a class around that function, and is local to the function's body. A decorated
//! definition starts at its first decorator. A name that starts with `_` is not exported.
//!
//! A declaration that `overload` of `typing` or `typing_extensions` decorates, imported under any name or read from the
//! module, is a [`Callable`](kartta_lang::Callable) of one key with the last `def` of its name after it in the same
//! scope, whatever statements stand between them. A `def` under `if TYPE_CHECKING:` or in an `except` clause replaces
//! none before it, and a property's setter or deleter is none. A later assignment or import of the name, any other
//! condition and `from typing import *` are not read. A declaration that no such `def` follows is no callable.
//!
//! Inside a definition, a class body included, and outside every definition, at file scope, each read, write (`=`) and
//! update (`+=`) of an attribute or a module-level value is a data site; where the module binds a name is no site of
//! it. A `del` is a write, as it reads no value. An attribute on a method's first parameter is a member of the class
//! around the method. One on a name that neither a function around it nor the class body it is read in binds, or that a
//! `global` declaration gives the module, takes that name as its owner path where the module binds it to a class, a
//! `def` or an import, or binds it not at all, and binds only a member of an owner of that name. On anything else, a
//! value the module binds, a name those scopes bind or an expression that is no name, the path is empty, a member of a
//! value of no known type, which binds the one field of the name the file declares. A name that no function around it
//! binds, or that a `global` declaration gives the module, uses the module's name wherever the module binds it, by an
//! import, an assignment, a `def` or a `class`, since a body runs once the module has bound its names. A class body's
//! read or update of a name that body binds is a member of the class; the name reaches no method, nested class, lambda
//! or comprehension past its first iterable.
//!
//! A call records its callee and, for a member call, its receiver: `self.greet()` records `greet` on `self`, a call on
//! an attribute of `self`, `cls` or `other`, `self.io.raw.save()`, records `self.io.raw`, and a member call on
//! anything else but a name, `items[0].close()`, records the empty receiver. A member call on a name that a function
//! around it binds to calls of one name or chain of names alone, `srv = web.Server()`, records that call before the
//! name, `web.Server()|srv`, and `{n}()|srv` where such a function defines the class called, `n` its place among the
//! file's definitions. A name bound any other way too, as by `:=` or `with`, a parameter and a name the module binds
//! record the name, and `()|srv` where a function or a class body around the call binds to something else a name that
//! an import of the file spells.
//!
//! A call `Base.register(Cls)` of one argument, and a decorator `@Base.register` over `class Cls`, where `Base` and
//! `Cls` are each a name or a chain of names, also record a registration of `Cls` with `Base`, attributed as a call
//! there is, and with an empty name for one that a function or a class body around it binds to a value. A call is
//! attributed to the function around it, and a call in a class body outside every method, a
//! lambda's, a comprehension's and a method decorator's included, or in the class's bases, to the class; a class with
//! no name, which only a broken parse leaves, keeps the caller around it. A name in the bases is looked up in the scope
//! around the class, where Python evaluates them. A call in a default argument, `def f(x=make()):`, is attributed to
//! `f`, and its name is looked up in the scope of `f`. A call outside every function and class is a call from file
//! scope, before the file's first definition too.
//!
//! A bare call of a function or class that a function around the call defines is a local call to that definition, as
//! Python's scoping finds the name, and a bare call of a value that such a function binds, a parameter or the target
//! of an assignment, a loop, a `with` or an `except`, is not recorded, because nothing tells what the value holds. Nor
//! is a bare call of a builtin's name, `list()`, that neither a scope around it nor the module binds, by a definition,
//! an import or an assignment, because it reaches the builtin and no function of another file. An
//! import or a `global` declaration nearer the call hides a definition around it, a `nonlocal` declaration does not,
//! and the names a class body binds reach a call in that body but neither its methods nor the function around the
//! class.
//!
//! # Resolution
//!
//! An `import` or `from ... import` that names a module of the repository includes its file, `a/b/__init__.py` or else
//! `a/b.py`, or failing both its stub, `a/b/__init__.pyi` or `a/b.pyi`: an absolute module is probed from each
//! directory around the importing file that is no package, nearest first, and from the repository root last, and a
//! relative one from the importing file's directory, one level up for each leading dot after the first. So a file
//! beside the importing one in a package answers a relative import alone, and `import json` in `pkg/user.py` reads no
//! `pkg/json.py` where `pkg/__init__.py` is there. An absolute module found nowhere so is read from the one directory
//! of the tree that holds its top-level package, `lib/kit/part.py` for `import kit.part` in `test/`, where a directory
//! that is a package itself or lies below a `test` or `tests` directory does not count. A directory with the package's
//! source comes before one with its stub alone. Where several directories of that kind hold the package, or a module
//! file of its name lies outside every package in another directory, nothing tells which one the import means, so it
//! includes no file. A from-import also includes each imported name that is a submodule of the package, a namespace
//! package without an `__init__.py` included, and probes none below a plain module file. An import that includes no
//! file, such as one of the standard library or a `from __future__ import`, is recorded as written. An absolute one
//! also binds the names it writes outside the repository, `json` for `import json`, `np` for `import numpy as np` and
//! `Field` for `from sphinx.util.docfields import Field`, so a call through such a name, or a call or a use of it,
//! binds no definition of the repository. It binds none where the repository holds the module's own file, `a/b.py` or
//! `a/b.pyi`, or that of a name the import writes as a submodule, at any depth, as one a `sys.path` entry reaches, or
//! where one of several directories that hold its top-level package holds the module. A module file with an
//! `__init__.py` or an `__init__.pyi` in its directory or in one above it counts for no import of its one name, as such
//! a directory is a `sys.path` entry only where a script makes it one.
//!
//! An import that names a module of the repository binds the name it writes to the file the probe finds for that
//! module: `a` to that of `a` for `import a.b`, `c` to that of `a.b` for `import a.b as c`, and `b` to it for `from a
//! import b`. A namespace package has no file, so its name is bound to none. A call on a bound name binds what the
//! module holds: what an import of its file takes under the name, renamed or not, else a definition at the top level of
//! the file, and for a value of the name, `choice = _inst.choice`, the definition or the member of that name that a
//! file its imports reach declares, where one alone may be meant. A name the module gets from neither binds no
//! definition, since a module answers a name from its namespace alone (the language reference, "Modules"). Two things
//! leave such a call to that name alone. One is a module that can answer a name its file does not show: it holds a
//! `__getattr__`, imports one anywhere in its code, writes into `globals()`, or takes its own entry of `sys.modules`.
//! The other is a name the file binds to something else too, a second module or `None` in the other arm of a `try`, or
//! a local of a function that calls through it, except where one of the imports is of outside code and so keeps the
//! name. A name another file sets on the module is not seen.
//!
//! A from-import binds each name it takes, under its alias where it has one, to the module it names, and a bare call of
//! the name binds the definition the name leads to: one at the top level of the module's file, or, where an import of
//! that file binds the name there, the one that import leads to in turn, through any number of files. An import binds
//! the attribute the module has under the name before a submodule of it (the language reference, "The import
//! statement"). A wildcard import hands on each name of its module but one that starts with `_`, whatever the `__all__`
//! of the module lists. An import in the body of a function or a class binds the name for that body alone, a `global`
//! declaration aside. A function or a class that the same body defines under the name after the import is what the name
//! holds there, and so is one it defines before an import in an arm of an `if` or a `try`, which may not run. Where a
//! name leads to no definition, as through a module that computes it or through a relative import of a module with no
//! source, a call of it binds one of that name only as a guess. So does a call where the two arms of a `try` lead to
//! two definitions, the first of them, or one arm to a definition and the other to outside code or to none that can be
//! followed. Where such arms leave a class open, so does a call of its member on a value made of it, or of a member
//! that only it lends as a base. Where each way leads to outside code a call binds none.
//!
//! A member call on `self`, `cls` or `other`, or on a class the module defines or imports, binds the member the nearest
//! class above that class holds, where the class holds none itself. A parent is read by the last name its base writes,
//! that of the value a subscripted base subscripts, `Base` for `Base[int]`, among the classes of the module and of the
//! files its imports reach, unless the name the base starts with comes from outside the repository. A bare base that a
//! from-import binds is the class the name leads to, unless a class body or a function around the class binds the name,
//! or a class its scope defines holds the name. Where such a body binds an imported name to a value, a
//! parameter or an assignment, it is no parent there, and a builtin's name that no import binds is no class of another
//! module. A member call on a name that an import leads to a class, a wildcard one too, `Field.clean()`, binds the
//! member of that class or of one above it, and of no other class of the name; a member they lack is left to the
//! submodule of the name, if any, and to the call's name alone, and so is a call on a name that an import spells and a
//! function or a class body around it binds to something else.
//!
//! A member call on an attribute of `self`, `cls` or `other` asks the object the attribute holds, so it binds no
//! member that the class around the call declares: `self.io.save()` in `Editor.save` binds no `Editor.save`. A member
//! of the name that a file the module imports, or a tier past it, offers in its place is a guess.
//!
//! A member call on a value of a class nothing tells, `connection.execute()`, binds the member of the name that a file
//! the module imports declares, as a guess where the name does not tell the class: a method of the runtime's own values
//! has it, as `rows.append(1)`, or a callable of another qualified name does. A function outside every class is such a
//! guess too, `value.helper()`, unless an import binds the receiver's name. Where the call is on `self`, `cls` or
//! `other` and the class around it declares the name, it binds that class's member instead.
//!
//! A member call on a name that holds what a call of a class returned, `srv = web.Server()`, binds the member that
//! class holds, else the one the nearest class above it does, and where none does no method of another class. An
//! instance answers a name from its class and that class's bases, and calling a class makes an instance of it unless
//! its `__new__` returns another object (the language reference, "Custom classes", "Class instances" and
//! `object.__new__`). So a class that holds a `__new__`, itself or above it, that names a parent its file sees as
//! something else than a class, or that shares its name with a class that holds the member, leaves a member it lacks to
//! the call's name alone.
//!
//! A file named `test_*`, `*_test` or `conftest`, or below a `test` or `tests` directory in any case, is test code. A
//! `*_pb2` or `*_pb2_grpc` file, or one with a [`Banner`](kartta_lang::Banner) in the comments and module docstring
//! that open it, is generated code. The header is read after a UTF-8 byte order mark, and its docstring is a
//! triple-quoted plain, raw or unicode string, never a bytes or formatted one, that no escaped quote closes. A `.pyi`
//! stub takes the module name and the role of the `.py` source it describes. A free `def main` at module level is an
//! entry point, as is a method whose name opens and ends with `__`, the spelling Python keeps for the special methods
//! it calls, `__init__` or `__eq__`, and a property's accessor: no call spells their names. The `__` spelling is a
//! heuristic, so a class's own `__custom__` is one too.
//!
//! # Properties
//!
//! A method that `property`, `cached_property` or `abstractproperty` decorates is the getter of a property, and one
//! that `@size.getter`, `@size.setter` or `@size.deleter` does over `def size`, or `@Box.size.setter` in a subclass, is
//! another accessor of the property `size`. The signature of an accessor opens with that decorator,
//! `@size.setter def size(self, value):`, and no other signature opens with one. The conventions name the decorators,
//! so a read of the attribute through a method's first parameter calls the getter, a write calls the setter and an
//! update both, while a use on the class, `Box.size`, takes the property itself and calls none. A `del` is recorded as
//! a write, so it calls the setter, if any, and a deleter has no caller.
//!
//! # Fingerprint
//!
//! [`Python::fingerprint`] identifies this crate's name and version, a digest of its manifest, of the versions its
//! build's lock resolves for its `[dependencies]` and of its source, and the grammar: its version, ABI version, node
//! types, and the counts of its node kinds, parse states and fields. A change to `kartta-lang` is covered by
//! `kartta_lang::FINGERPRINT`, which a cache keys beside it. It cannot see a grammar built from changed sources that
//! keep its version and tables, nor a change to the tree-sitter runtime that keeps its version.
//!
//! # Examples
//!
//! ```
//! use kartta_lang::Language;
//! use kartta_lang_python::Python;
//!
//! let python = Python::new();
//! assert!(python.claims("pkg/service.py"));
//!
//! let raw = python.extract(b"class Service:\n    def greet(self):\n        return helper()\n");
//! let names: Vec<&str> = raw.symbols.iter().map(|symbol| symbol.qualified_name.as_str()).collect();
//! assert_eq!(names, ["Service", "Service.greet"]);
//! assert_eq!(raw.calls[0].callee, "helper");
//! ```

use kartta_lang::path::has_extension;
use kartta_lang::{
    Conventions, DocComments, Implements, IncludedRuntimeMembers, Language, ModuleMembers,
    NamedMemberCalls, NestedFunctions, OwnMembers, RawExtraction, ReceiverMembers, Receivers,
    Repository, Resolver, SameMethod, UnlistedReceivers, ValueUses,
};

use crate::resolve::Modules;

mod accessors;
mod banner;
mod resolve;
mod runtime;
mod walk;

/// The Python language.
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct Python;

impl Python {
    /// The Python language.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

/// The names a value of the caller's own class goes by.
pub(crate) const OWN_TYPE_RECEIVERS: &[&str] = &["cls", "other", "self"];

/// The function a module answers a name it does not bind through.
pub(crate) const MODULE_FALLBACK: &str = "__getattr__";

const CONVENTIONS: Conventions = {
    let mut conventions = Conventions::DEFAULT;
    conventions.own_members = OwnMembers::Unreached;
    conventions.owner_chain_separator = Some(".");
    conventions.runtime_methods = runtime::METHODS;
    conventions.included_runtime_members = IncludedRuntimeMembers::SpelledOwnOrGuessed;
    conventions.value_uses = ValueUses::Imported;
    conventions.native_names = runtime::BUILTINS;
    conventions.own_type_receivers = Some(OWN_TYPE_RECEIVERS);
    conventions.nested_functions = NestedFunctions::InTheMethod;
    conventions.unlisted_receivers = UnlistedReceivers::NoOwnMemberOnFields;
    conventions.receivers = Receivers::ReturnedInstances("__new__");
    conventions.receiver_members = ReceiverMembers::InheritedUpToAnyField;
    conventions.module_members = ModuleMembers::Reached(MODULE_FALLBACK);
    conventions.constructor = Some("__init__");
    conventions.accessor_decorators = Some((accessors::GETTERS, accessors::SETTER));
    conventions.implements = Implements::Overrides(SameMethod(accessors::overrides));
    conventions.named_member_calls = NamedMemberCalls::OnClasses;
    conventions.includers = Some(
        "the files whose import or from ... import names this file's module, a from-import also naming each submodule \
         it imports",
    );
    conventions.unrecorded_definitions = Some(
        "alias of a type statement, or variable set other than by a name = value statement directly in a module or a \
         class",
    );
    conventions
};

impl Language for Python {
    fn name(&self) -> &'static str {
        "python"
    }

    fn claims(&self, path: &str) -> bool {
        has_extension(path, &["py", "pyi"])
    }

    fn fingerprint(&self) -> &[u8] {
        kartta_lang::tree_sitter_fingerprint!(grammar(), tree_sitter_python::NODE_TYPES)
    }

    fn doc_comments(&self) -> DocComments {
        DocComments::lines(&["#"]).with_docstrings()
    }

    fn conventions(&self) -> Conventions {
        CONVENTIONS
    }

    fn extract(&self, source: &[u8]) -> RawExtraction {
        kartta_lang::tree::extract(&grammar(), source, walk::raw_walk)
    }

    fn resolver(&self, _repository: &dyn Repository) -> Box<dyn Resolver> {
        Box::new(Modules)
    }
}

fn grammar() -> tree_sitter::Language {
    tree_sitter_python::LANGUAGE.into()
}

const fn is_python_extension(extension: &str) -> bool {
    extension.eq_ignore_ascii_case("py") || extension.eq_ignore_ascii_case("pyi")
}
