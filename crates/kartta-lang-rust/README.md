# kartta-lang-rust

Rust for the kartta code graph: the items, members and calls of Rust source, and the files its `mod` declarations
pull in.

`Rust` implements the `kartta_lang::Language` contract over the `tree-sitter-rust` grammar. It claims every file whose
extension is `rs`, in any case.

## What a file extracts to

Every function, struct, union, enum, trait, type alias, `macro_rules!`, constant, static and inline module is a symbol,
and so is every named field and every enum variant.

A member of a `trait`, or of an `impl` whose target names a type, is owned by that type and qualified under it,
`Service::new`. A member of an `impl` for a tuple, `dyn` or function type is owned by the type as written inside a
function body, `(u8, u8)::show`, and has no owner outside one.

wasm-bindgen makes some functions of an `extern` block a type's members, and each is owned by that type:

- One that `#[wasm_bindgen(method)]` marks is owned by the type its first parameter, `this`, refers to.
- One that `constructor` marks is owned by the type it returns, `T` of a `Result<T, E>`.
- One that `static_method_of = T` marks is owned by `T`.

An item of an inline module is qualified by the chain of its modules, `a::b::Worker`. A `macro_rules!` is the exception:
it keeps its bare name and is exported only by `#[macro_export]`, at its crate's root path. A function marked
`#[proc_macro]` is a macro, since it is invoked as one.

`impl Trait for Type` adds `Trait` to the parents of the `Type` the file declares under that name or path. Of a `Type`
it does not declare, the file asserts that `Type` implements `Trait`, where its `use`s, a glob or a path can lead each
name into the tree.

An invocation of a `macro_rules!` the file defines before it, in its block or module or one around it, by its bare name,
defines items. They are the items that the first arm its tokens match names by a metavariable, `pub struct $name;` or
`fn $name()`, once for each identifier the invocation binds to it, qualified and owned where the invocation is.
`impl Trait for $name { .. }` adds `Trait` to the parents of the type it binds, and the `fn`s, `const`s and `type`s of
an impl for `$name`, with a trait or without, are that type's members.

These define nothing:

- An item the arm spells by a literal name.
- A member of a struct, an enum or a trait the arm makes.
- An arm that forwards to another invocation.
- An invocation no arm matches.
- A macro of another file or crate.

## Calls and uses

A call records its callee and, where the syntax spells one, its receiver: `self.greet()` and `Self::new()` record the
type of the `impl` around them, and `Widget::new()` records `Widget`.

A method call on a lowercase value other than `other` records the name after a `.`, `.socket` for `socket.connect()`,
since alone it would read as the module that a path call, `socket::connect()`, names. `Fish.write()` records `Fish`.

A method call on a parameter its function declares `T`, `&T`, `&mut T`, `T<'a>`, `Box<T>`, `Rc<T>`, `Arc<T>`, `Self`,
`impl Trait` or `dyn Trait` records the type instead, `Ranking` for `ranking.offer()` in
`fn offer(ranking: &mut Ranking)`. It does so in any of these cases:

- A `use` outside every function body brings the type from outside the toolchain's crates.
- A path names it through another crate or the file's own.
- The file declares it and no `use` brings it.
- A top-level glob from outside the toolchain's crates may bring it and the prelude does not name it.

A method call on a named field of `self` records the type the field is declared as, in the same cases, where the struct
or union of the `impl`'s type is declared beside an `impl` that names it by a bare name: `Index` for
`self.index.refresh()` beside `struct Engine { index: Index }`. With no such struct or union, as in
`impl super::Engine`, the call spells the field through the `impl`'s type, which the graph reads.

A method call on a local records the type its `let` declares or its initializer constructs, `Watcher` for `w.drain()`
after `let w = Watcher::new()?;` or `let w = Watcher { .. };`. It does so in the same cases but the glob, and a `use`
inside the function body counts too: the innermost `use` around where the type is written decides. `T::f()` constructs
`T` whatever `f` returns; a free function's call, a function whose name ends in `builder` and a call through `Box`, `Rc`
or `Arc` construct none. A name that a `let`'s struct pattern of `Self` or a bare struct name binds to one of its
fields, not through a nested pattern, takes the type its struct declares the field as, `Writer` for `writer.flush()`
after `let Self { writer, .. } = self;`. Where the file does not declare that struct, or a `use` in a block around the
pattern brings its name, the call spells the field through it, which the graph reads.

A type parameter and a type of the standard library, as `File` or `Vec`, keep the value's name, but a `let` that
declares `Box<T>`, `Rc<T>` or `Arc<T>` gives `T`, as a parameter does. The innermost binding of a name decides: a `let`
that binds it again replaces the type with the one it gives, or none, and a closure's parameter, whatever type it is
written with, or another pattern leaves none.

A method call on a chain records what the chain holds:

- The type `T::f()` constructs.
- What a declared `Option<T>` or `Result<T, E>` holds once it is unwrapped.
- The path of up to eight calls to what a method returns, `Sink::first()?`, which the graph follows through each
  method's return type.

A macro invocation is a call marked as one. It binds only a macro, and any other call binds no macro, so `ready!(x)`
beside `fn ready` and `derive(x)` beside `macro_rules! derive` bind nothing.

A call of an item that a function body declares is a local call of that item. A bare call of a name that a pattern
binds calls the value the name holds and is no call, whatever the file imports or declares under the name. The pattern
is a parameter, a `let`, a closure's parameter, a match arm, a `for` or an `if let`, as `helper()` in
`fn f(helper: fn())` or `run()` after `let run = || {};`.

A call written in a macro's arguments, `assert!(C.opens(x))`, is a call of the function around the macro, for the macros
of any crate. The grammar reads the arguments as tokens, so a name, a path or a member before a `(` is a call, and a
name before a `!` is a nested macro invocation. A closure there binds its parameters to the end of its token tree.

Some arguments hold no call:

- Arguments that interpolate, `#name` or `#(..)*`, as `quote!` writes them. They are a template of generated code.
- An attribute.
- The parameters and body of a `fn` the arguments declare.
- A pattern: the standard `matches!`'s, between its value and its guard, and a `(` tree before `=`, a guard's `if` or an
  unguarded arm's `=>`, `if let Some(x) =`.

The conventions name the methods and associated functions of the standard library that code calls most, so a call of one
through a receiver or a path, `name.clone()` or `fs::write()`, binds a member of the name and no free function of the
repository. They list `other` alone as the receiver of a value of the caller's own type, since a call on `self` binds
through the type it records, so `input.parse()` inside a `parse` binds no member of the caller's own type. They say no
call names a module, so `tree.walk()` beside a `mod walk;` binds no call to the module, and `text()` in a file that
declares `mod text;` and `fn text` binds the function. They let a member call bind a free function only through a
lowercase receiver, a module's, as `walk::run()` names one, so `index.refresh_paths()`, `self.refresh_paths()` and
`Index::refresh_paths(self)` bind no free `fn refresh_paths`, and `Poll::Ready(x)` binds no struct `Ready`.

A `use` of a path that may start at another crate or at the file's own crate or module,
`use kartta_lang::tree::{self, text}` or `use super::helper`, keeps each name it binds with the path the name reaches. A
path call through such a path, `kartta_walk::walk::run()` or `crate::m::f()`, keeps its receiver with its path, or its
name where the path ends at `crate`, `self` or `super`, as `super::f()` does. A macro invocation through one,
`kartta_lang::mac!()`, keeps its macro's name the same way. Each is read through the `use` of its first segment where
the file has one.

A name the file declares at its top level, or binds to two paths anywhere, keeps none. A `use` still keeps a name the
file declares only as a module, which Rust keeps apart from what the `use` binds, as `use parse::parse;` beside
`mod parse;`. `as _`, a capitalised first segment, a path through `self::` or `super::` inside an inline module and the
standard library's crates keep nothing.

A `use` or a glob whose first segment is a module the file declares where it is written starts at the file's own module,
so `use m::helper;` beside `mod m;` keeps `self::m::helper`. Inside an inline module it keeps nothing, as a path through
`self::` there.

A glob outside every function body and inline module, `use super::*;`, keeps the path of the module it ends at once,
under those rules. One inside a block, or of a capitalised item, keeps nothing.

The path a declared type is written through, `&crate::config::Config`, keeps a capitalised type's name with its path
too, unless the file calls that name bare. A type's name that such paths alone bind, with no `use`, keeps nothing
in a file that holds a glob and also writes the name bare, as a declared type or as the type a call goes through, since
the glob may bring another type of the name.

A `use` inside a function body or an inline module is in scope in its block alone, not in a module nested in it. Outside
the blocks of the `use`s that alone bind a name, a path call reads the name as the crate it spells, and a bare call of
the name, a call through it as a type, `Config::load()`, and a declared type of the name leave it no path.

A name read where no call takes it, `items.map(helper)`, `Handler { on_event: helper }` or the base `SETTINGS` of
`SETTINGS.enabled`, is a use of it. So are `Self::make` and `Service::make` of the member `make`. The field of a field
access, `enabled` there, is recorded nowhere.

A name a pattern binds hides it from the end of what the binding reads on:

- A parameter hides it in its function or closure.
- A match arm's pattern hides it in the arm.
- A `for`'s pattern hides it in its body.
- An `if let`'s pattern hides it in the operands after it and its consequence.
- A `let`'s pattern hides it to the end of its block.

A bare read is kept where its inline module declares an item of its name or where a `use` or a glob may bring it. A
lowercase bare name in a macro's arguments, `criterion_group!(benches, rank)`, is kept only where it is a function the
inline module declares or a `use` binds it, and not as a word of the arguments themselves of a macro called in a
function, `cov_mark::check!(a_test)`, which more often takes it by name.

A read through a type, `Config::load`, is kept where the file declares the member or, outside every inline module, the
type, or where a `use`, a path or a glob brings the type's name. A camel-case name read through a type,
`Shape::Round`, is taken for a variant, a method so spelled too, and is kept only where the file declares it.

## Resolution

A bodiless `mod NAME;` includes the file it pulls in, by its `#[path]` override or by Cargo's module layout. By the
layout the file lies beside a crate root or a file named `lib.rs`, `main.rs` or `mod.rs`, under the directory named for
any other file's stem, and one directory deeper for each inline module around it.

A directory that holds a `Cargo.toml` is a package. Its crate roots are its library's root, read below, `src/lib.rs`,
`src/main.rs`, `build.rs` and each target under `src/bin/`, `examples/`, `tests/` and `benches/`. A top-level `fn main`
in a crate root of that layout other than `src/lib.rs` is the entry point. A file that only the manifest's `[lib] path`
makes a crate root is none.

A package is built with every package the tree holds of each name its manifest's dependency tables list, and with what
every build of those takes in turn. So a call that no import or path names binds a definition of another package only
where its package is built with that one: `Config::default()` in a crate built with no crate that declares `Config`
binds nothing.

A package's library is named by its manifest's `[lib] name`, else by its `[package] name` with `-` read as `_`. It lies
at its `[lib] path`, else at `src/lib.rs`. Each value is read only from a `key = "value"` on one line under its table's
header, the form Cargo writes, or a `key = 'value'`. A value in any other form is not read. A manifest without a
`[package] name` declares no library.

A kept path starts at the library its first segment names, the caller's own package's or else the nearest package's, and
none where two are as near. A path through `crate::` starts at the caller's crate root: the file itself or the target's
`main.rs`, else the nearer of the library and the main binary whose directories hold it. A path through `self::` starts
at the caller's module, and each `super::` at the module above. Each segment after the first names a module file by the
same layout.

The path imports the file of the module it ends at, or of the module that holds the item it ends at. So `text()` after
`use kartta_lang::tree::text;` binds the `text` that `crates/kartta-lang/src/tree.rs` exports at its top level, and
`Wrapper(1)` after `use crate::m::Wrapper;` binds the struct `src/m.rs` declares.

A glob imports the file of the module it ends at, and none for a path that ends past a module. So a bare call in a
separate `src/tests.rs` that `use super::*;` opens binds what `src/lib.rs` shows it, its private items included, where
the caller's own file declares nothing of the name. A function there wins over a type of its name, which Rust keeps
apart from values, so `kevent()` binds the `extern` function `kevent` beside a `struct kevent`.

Code gated by an attribute whose path ends in `test` or `bench`, as `#[test]` and `#[tokio::test]` do, or by a `cfg`
that holds only under `test` is test code. So is a file below a `tests` directory outside `src`, in the lower case of
Cargo's own target directory. A `*.gen.rs` or `*_generated.rs` file, or one with a `@generated` or `DO NOT EDIT` marker
in its leading comments, is generated code.

## Fingerprint

The fingerprint covers the crate's version and source and the grammar's version, node types and table sizes, so a cache
keeps the extractions of each build of this crate apart.
