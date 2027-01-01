//! TypeScript, TSX, JavaScript and the script of a Vue component for the kartta code graph.
//!
//! Three [`Language`] values, [`TypeScript`], [`Tsx`] and [`JavaScript`], each parse their files with their own
//! tree-sitter grammar and share one walk and one family, `jsts`, so a `.tsx` component and the `.ts` module it
//! imports resolve against each other in one graph. A fourth, [`Vue`], joins the family with the `<script>` and
//! `<script setup>` blocks of a `.vue` file, which it parses as one program, at their lines in the file, with the
//! grammar their `lang` names: TypeScript for `ts`, TSX for `tsx`, and JavaScript for `js`, `jsx` or none. It finds
//! them as Vue's compiler does: the first block of each kind among the root elements that holds code or names a `src`,
//! of a `lang` the compiler compiles. A block that names a `src` yields nothing. Beside a `<script setup>` block, which
//! exposes the script's top-level names to the template, the root `<template>` in HTML records, at file scope, each of
//! those names its interpolations and directives spell, a call where a `(` follows it and a use otherwise, and a call
//! of each component its tags name, `<list-item>` naming `ListItem` too. Its scopes are not read, so a `v-for` alias
//! or a slot's parameter that shadows a top-level name counts as that name.
//!
//! # What a file yields
//!
//! - Functions, classes, interfaces, type aliases, enums, namespaces and ambient `declare module "m"` blocks, a member
//!   owned by the chain of names that encloses it: `run` in `namespace A { class Worker { run() {} } }` is
//!   `A.Worker.run`, and a variable or a constant a namespace declares is its member too: `limit` in
//!   `namespace A { export const limit = 1 }` is `A.limit`. A body never owns members, a class's static block
//!   included, so a class declared inside a function starts a new chain. A class with no name goes by the name that
//!   binds it, as JavaScript names it: `default` for an anonymous `export default class`, `Box` for
//!   `const Box = class {}`, `A.Box` inside `namespace A`, and flat, as an object key is, `Box` for `ns.Box = class {}`
//!   and `{ Box: class {} }`; the methods of one that nothing names are free functions. A type alias owns the members
//!   its type spells, as an interface does: `open` in `type Api = { open(): void }` is `Api.open`. One that names
//!   types, `type Api = Client | Server`, records them, and a call on a value of it is one on a value of those. A class
//!   or an interface records each type it extends or implements as written, `ns.Base`, and a call on a value of it
//!   that no member of its own answers binds the one the nearest of them declares ([`ReceiverMembers::Inherited`]). A
//!   parameter that a class's constructor declares with `public`, `private`, `protected`, `readonly` or `override` is a
//!   field of the class too, as one the class's body declares: `shape` in `constructor(private shape: Shape) {}`. In
//!   the constructor the bare name is the parameter.
//! - A function bound to a name is a function that owns the calls in its body: `const f = () => {}`, a function
//!   wrapped in `memo`, `forwardRef`, `useCallback`, `observer` or `debounce`, one a `useMemo` callback returns as its
//!   body, `useMemo(() => (page) => {})`, an object property
//!   `{ onClick: () => {} }`, named by its key and owned by nothing, a class field `handler = () => {}`, a method of
//!   the class, and an anonymous `export default` function, named
//!   `default`. An anonymous callback such as an inline JSX prop opens no scope: its calls belong to the function
//!   around it. A declared class, an anonymous `export default class` included, owns the calls of its body outside
//!   every such function, a field's initializer, a decorator and a static block, and `this` there names the class; a
//!   class expression, `const Box = class {}`, `ns.Box = class {}` or `{ Box: class {} }`, has them made by the name
//!   that binds it, and `this` there names the class too.
//! - A test registration — `describe`, `it` and `test` with their `x` and `f` forms, `suite`, `bench`, and their
//!   `.skip`, `.only`, `.todo`, `.concurrent`, `.sequential` and `.failing` modifiers — is a function named by its
//!   description, and a bare lifecycle hook, `beforeEach`, `afterEach`, `beforeAll` or `afterAll`, one named by the
//!   hook. Either name is a label, so no call or use of the name binds the registration. A registration whose
//!   description is not a plain string opens no scope.
//! - Calls, with a capitalised JSX tag as a call of the component and `new Foo()` as a call of `Foo`. A bare call of a
//!   name a parameter holds binds nothing and counts as a site, unless the file, not a minified one, defines a function
//!   or a class of the name that no type or namespace owns, other than the definition that makes the call, which is
//!   most often the value it passes. A call on
//!   `this` names the class as its receiver in a method, a function a class field holds and a class body outside
//!   them, an instance field's initializer and a static one's alike, and an arrow function keeps the `this` of the
//!   scope it is written in. Any other function, a function expression or a declaration inside a method, an object
//!   literal's method or a function outside every class, gives a `this` of no known type, and a call on it records
//!   the empty receiver. A call on a value the file declares before
//!   it, inside the scope that declares it — a parameter, a `let`, `const` or `var`, a destructured name, a catch
//!   binding, a loop variable, a function declared inside a function body, the name of a function expression inside
//!   it — records the empty receiver, because a value's name names no type, unless it is a parameter written as one
//!   name whose annotation or, with no annotation, whose function's context spells its type, which it records, or
//!   a variable written as one name whose annotation or `new` spells it, which it records, or that a call initializes,
//!   which records the call as a path the graph follows through return types
//!   ([`Receivers::ReturnPaths`]); an import binding, a class, a namespace and a class declared in a nearer scope keep
//!   their name, which on a call ends in `.` but for a namespace import's, `Shape.` for `Shape.make()` and `ns.Shape.`
//!   for `ns.Shape.make()`, where an import or a `require` binds `ns`, or `ns` is a function or a class of the file's
//!   top level, so that the graph tells the class from `this` and a value of its type. An annotation records the types
//!   it names, the one or those of a union, spelled as that convention spells a union: `null`, `undefined`, a
//!   primitive, a literal, an array, a tuple, a function type and a constructor type are left out, so `string` records
//!   `|`, and a type with no name to give is `?`: a type parameter, an object type, `any`, `unknown`, `object`, and an
//!   alias of the standard library that makes its type from its arguments, as `Readonly<Shape>` does, told by its
//!   spelling alone. One left with `?` alone records what a value without an annotation does. A `new` or an object
//!   literal that initializes the variable goes ahead of an annotation that spells no single name, and any annotation
//!   goes ahead of a call, an alias alone as `Readonly<Shape>` too, unless only `?` is left of it. A `new Shape()`
//!   spells no type where `Shape` is a parameter, or a variable of a function or of a block, nor does a
//!   `new ns.Shape()` where the file declares `ns` as a value. A call on a `new`, `new Shape().area()`, records what
//!   one on a variable with no annotation that the `new` initializes does, but in a generated file the empty receiver.
//!   A `!` after the name, or after the call that gives the value, changes none of this. A call on a field of `this`,
//!   `this.shape.area()`, records what one on a parameter with the field's annotation does, where the class around
//!   declares the field on the side `this` stands for: a static property in a static member, and in any other an
//!   instance property or a parameter property of the constructor. A field without an annotation takes the class that a
//!   `new` constructs, `Shape` or `ns.Shape`, as its annotation where the file imports or declares that name, and `|`
//!   where it does not. It takes the path of the call that initializes it as a local does, so a call gives a type only
//!   where the called definition has a return annotation. A call on any other field, one declared under a computed name
//!   included, records the empty receiver. So does one in a function that declares a `this` parameter, in a function
//!   expression a field holds, and in a class's `extends` clause, a member's decorator or a member's computed name. A
//!   definition of the file answers a call on the empty receiver as likely at most ([`CallsOnValues::GuessedInFile`]).
//! - A variable, a constant or a function a function body declares by one name, unless a class is its value, is local
//!   to that body: no use binds it, a call of its name inside the scope that declares it calls it, and a read or a call
//!   of a namesake the module declares never binds it. A function an object literal holds as a property or a method is
//!   local to the code around it too. Outside its body such a function is reached only by a call through a receiver or
//!   by a bare call of a parameter or of a name a pattern binds, each of which calls a value. A call on the name an
//!   `import * as` binds names an export of the module, so it reaches such a function only where no free definition
//!   answers, and only one of the caller's file or of what it imports.
//! - Data sites inside a definition, each a read, a write (`=`, a key of an object literal whose type is written beside
//!   it) or an update (`+=`, `++`): a member taken without a call, on `this` as a member of the class around the
//!   method, on a value whose declaration spells one type, `p: Props` or `new Pool()`, as a member of that type, on one
//!   whose declaration spells a union, `p: Props | null`, as a member of the types the union names, on a field of
//!   `this` or the result of a call as a member of the types a call on it is looked up in, on a field of another such
//!   value, `p.shape`, as a member of the types the field holds, on a cast, `(p as Props)`, as a member of the types it
//!   names, on a class or an import by its name, each in parentheses too, and on anything else as a member of a value
//!   of no known type, which binds nothing; and a use of a module-level variable or constant the file imports or
//!   declares, or of a function or class it declares at its top level taken as a value, before its declaration too,
//!   which binds the declaration in the file, in the one module it imports that declares it, or through a re-export. A
//!   `var` that a block outside every body declares, `if (ready) { var root = window; }`, is a module-level variable,
//!   and so is a function such a block declares in a script that is not strict code, one with no `import`, no `export`
//!   and no `"use strict"` whose name does not end in `.mjs` or `.mts`, as ECMAScript's Annex B.3.3 scopes it; a `let`,
//!   a `const` and a class stay their block's. Outside every definition, at file scope, the walk records the same uses
//!   of those names, and no member.
//! - Overload signatures joined to the implementation that follows them, as one callable.
//! - Imports, `require` and dynamic `import()` of a string, and `export … from` re-exports, a type-only one included,
//!   and `export { answer as reply }`, a re-export of the file's own `answer`.
//!
//! Export assignments, `module.exports = …` and `exports.f = …`, are not modelled: a function that exists only as the
//! right side of one yields no symbol. No symbol is an entry point. They still make a JavaScript file a module, whose
//! top-level definitions another file's bare call does not name, as does a call of `require` with one argument or of
//! `Object.defineProperty` on `exports` or `module.exports` with a literal key, anywhere in the file; so is every
//! `.mjs`, `.cjs`, `.mts` and `.cts` file that is not a declaration file.
//!
//! A file is test code when its name holds `.test.` or `.spec.`, or a directory on its path is `__tests__` or
//! `tests` in any case; a directory named `test` is not enough. A file is generated code, its text read after a UTF-8
//! byte order mark, when a [`Banner`](kartta_lang::Banner) stands in the comments before its first line of code, when
//! that first line of code runs past 500 bytes, as a minified bundle's does, or when its name holds `.gen.` or
//! `.generated.` or its stem ends in `_pb`, `.pb` or `.min`. A hand-written `.d.ts` file stays ordinary. A file under a
//! `node_modules` or `vendor` directory is vendored code.
//!
//! # How imports resolve
//!
//! The resolver reads every `tsconfig.json`, `jsconfig.json` and `package.json` of the repository, except those under
//! a `node_modules` or `vendor` directory, when it is built, and the files that a `tsconfig.json` or `jsconfig.json`
//! extends or references when it compiles that one. A specifier then resolves to a file of the repository:
//!
//! - `./m` and `../m` probe the specifier as written, with each script extension, and as a directory with an
//!   `index` file; a miss retries an ESM `./m.js` as the TypeScript source beside it. `.` and `..` probe the `index`
//!   file of the directory alone.
//! - `#m` takes the `imports` of the nearest `package.json` above the importing file.
//! - Any other specifier takes the `paths` of the nearest `tsconfig.json` or `jsconfig.json` above the importing
//!   file, the `tsconfig.json` first where a directory holds both, with its `baseUrl`. It inherits both as the
//!   compiler does, through any number of `extends` steps and lists, but nothing from an `extends` that names a
//!   package or an absolute path. A solution-style config takes those of the sibling configs it references. A
//!   root-relative `/scripts/m.js` takes the `paths` alone, so a `"/*": ["./*"]` pattern roots it at the config's
//!   directory, the one a web server serves. Failing that, a specifier that names a package of the repository takes
//!   its `exports`, its `module` or `main`, or the file under its directory. Two packages of one name resolve to the
//!   one nearer the importing file, and two equally near resolve to neither.
//! - A specifier with a `?query`, as Vite writes them, resolves without the query when it does not resolve with it.
//!
//! A resolved import is an include of its file; one that names no file of the repository, such as an external
//! package, is kept as an import as written. A re-export names the file its specifier resolves to by the same rules,
//! or none. Each name that an `import` of a bare specifier binds, or a declarator that takes a `require` of one,
//! `const fs = require("fs")` and `const { readFileSync } = require("fs")`, is an import binding outside the
//! repository where the specifier resolves to no file, so a member call through it, `<Dialog.Footer>` with `Dialog`
//! from `@chakra-ui/react`, and a call of the name itself, `useState()` with `useState` from `react`, bind no
//! definition of the repository outside the caller's file; a specifier that starts with `.`, `/` or `#` names a file
//! of the repository whether it resolves or not. Each name an `import` of a specifier
//! that resolves binds, `Shape` of `import { Shape }` and `direct` of `import { answer as direct }`, is an import
//! binding to that file under the imported name, or under `default`, and the name of an `import * as` or an
//! `import ns = require()` one to the file itself. An `export default` of a name, or of a declaration with one, is a
//! re-export of it as `default`. So a bare call or use of `direct` binds the file's `answer`, or what the file's
//! re-exports reach, and a type or a class written `Shape` or `ns.Shape` is the one that file exports. A type that a
//! file neither declares nor imports, or that the imported file does not show, is a namesake, as likely as the type
//! meant. One that an import takes from a package that a `declare module "m"` of the repository describes is the type
//! declared there: the export that the import names, whatever the local name, the `default` of a default import, or the
//! module where it has none, and a type of the module after `import * as ns`. Neither an `import type Own` nor a
//! `require` that a declarator takes of a file binds a name to it.
//!
//! The resolver keeps only what it derived: the aliases of each `tsconfig.json` and `jsconfig.json`, the `imports` of
//! each `package.json`, and each package's name, directory, `exports` and entry. A resolver built again over an edit
//! that changes none of them, such as a `version` or `dependencies` bump in a `package.json`,
//! [resolves as](kartta_lang::Resolver::resolves_as) the one built before, so an engine that follows the tree resolves
//! no script again for it.
//!
//! # Fingerprint
//!
//! Each language's fingerprint holds this crate's name, version and a digest of its manifest, of the versions its
//! build's lock resolves for its `[dependencies]` and of its sources, and its grammar's declared version, node types,
//! ABI version and counts of node kinds, parse states and fields. A change in `kartta-lang` is covered by
//! `kartta_lang::FINGERPRINT`, which a cache keys beside it. It cannot see a grammar built from changed sources that
//! keep its version and tables, nor a change to the tree-sitter runtime that keeps its version.
//!
//! # Examples
//!
//! ```
//! use kartta_lang::{Language, SymbolKind};
//! use kartta_lang_jsts::TypeScript;
//!
//! let raw = TypeScript::new().extract(b"export const greet = (name: string) => hello(name);\n");
//!
//! let greet = &raw.symbols[0];
//! assert_eq!((greet.name.as_str(), greet.kind, greet.exported), ("greet", SymbolKind::Function, true));
//! assert_eq!(raw.calls[0].callee, "hello");
//! ```

mod config;
mod flavor;
mod generated;
mod modules;
mod package_json;
mod resolve;
mod runtime;
mod sfc;
mod syntax;
#[cfg(test)]
mod tests;
mod tsconfig;
mod walk;

use kartta_lang::{
    CallsApart, CallsOnValues, Conventions, DocComments, IncludedRuntimeMembers, Language,
    LocalFunctions, MemberCalls, NamedMemberCalls, Overloads, OwnMembers, RawExtraction,
    ReceiverMembers, Receivers, Repository, Resolver, TypeUses, UntypedMembers, ValueUses,
};

use crate::flavor::Flavor;
use crate::resolve::JstsResolver;
use crate::sfc::Sfc;

const FAMILY: &str = "jsts";

const CONVENTIONS: Conventions = {
    let mut conventions = Conventions::DEFAULT;
    conventions.own_members = OwnMembers::Unreached;
    conventions.owner_chain_separator = Some(".");
    conventions.bare_call_reaches_enclosing_owners = true;
    conventions.local_functions = LocalFunctions::CarriedByValues;
    conventions.member_calls = MemberCalls::NearbyFreeFunctionsUnlessTyped;
    conventions.receivers = Receivers::ReturnPaths;
    conventions.named_member_calls = NamedMemberCalls::OnWrittenClasses(walk::MEMBER_ACCESS);
    conventions.receiver_members = ReceiverMembers::Inherited;
    conventions.calls_apart = CallsApart::Marked;
    conventions.calls_on_values = CallsOnValues::GuessedInFile;
    conventions.runtime_methods = runtime::METHODS;
    conventions.included_runtime_members = IncludedRuntimeMembers::SpelledOrOwn;
    conventions.value_uses = ValueUses::Imported;
    conventions.untyped_members = UntypedMembers::Unbound;
    conventions.accessor_words = Some(("get", &["set"]));
    conventions.type_uses = TypeUses::Nowhere;
    // constraint: a class's `constructor` is no method of it: the class body sets it apart from its other elements
    // (ECMA-262 spec.html:25704, 25733), a derived class runs its base's only through `super()`
    // (spec.html:19907-19910), and TypeScript checks overrides over a base's properties (checker.ts:47524), its
    // constructor not among them
    conventions.constructor = Some("constructor");
    // constraint: TypeScript rejects an overload signature the implementation does not directly follow
    // (checker.ts:43223)
    conventions.overloads = Overloads::Together;
    conventions.includers = Some(
        "the files whose import, export ... from, require or import() of a string resolves to this file",
    );
    conventions.foreign_includers = Some(
        "the files whose import, export ... from, require or import() of a string resolves to this file, listed \
         with lang=\"jsts\"",
    );
    conventions.unrecorded_definitions = Some(
        "enum member, destructured variable, object property that holds a plain value, or name an assignment to a \
         member adds",
    );
    conventions
};

macro_rules! flavor_language {
    ($(#[$doc:meta])* $language:ident => $flavor:expr) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub struct $language;

        impl $language {
            /// The language.
            #[must_use]
            pub const fn new() -> Self {
                Self
            }
        }

        impl Language for $language {
            fn name(&self) -> &str {
                $flavor.name()
            }

            fn family(&self) -> &str {
                FAMILY
            }

            fn claims(&self, path: &str) -> bool {
                $flavor.claims(path)
            }

            fn fingerprint(&self) -> &[u8] {
                $flavor.fingerprint()
            }

            fn conventions(&self) -> Conventions {
                CONVENTIONS
            }

            fn doc_comments(&self) -> DocComments {
                DocComments::C_LIKE
            }

            fn extract(&self, source: &[u8]) -> RawExtraction {
                $flavor.extract(source)
            }

            fn resolver(&self, repository: &dyn Repository) -> Box<dyn Resolver> {
                Box::new(JstsResolver::new(repository))
            }
        }
    };
}

flavor_language! {
    /// TypeScript, named `typescript`: the files ending in `.ts`, `.mts` or `.cts`, in any case.
    TypeScript => Flavor::TypeScript
}

flavor_language! {
    /// TypeScript with JSX, named `tsx`: the files ending in `.tsx`, in any case.
    Tsx => Flavor::Tsx
}

flavor_language! {
    /// JavaScript, named `javascript`: the files ending in `.js`, `.jsx`, `.mjs` or `.cjs`, in any case.
    JavaScript => Flavor::JavaScript
}

flavor_language! {
    /// The script of a Vue single-file component, named `vue`: the `<script>` and `<script setup>` blocks of the files
    /// ending in `.vue`, in any case.
    Vue => Sfc
}
