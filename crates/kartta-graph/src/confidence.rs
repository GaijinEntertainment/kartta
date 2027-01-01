//! How sure each tier of the call cascade is of the symbol it binds, from 95 down to 15.
//!
//! A call or a use is resolved by the first tier that binds it, and the answer carries that tier's confidence: a
//! [`Limits`](crate::Limits) floor of [`INCLUDE`] keeps the calls bound through an include and every tier above it.
//!
//! A call the cascade binds to a definition a macro invocation writes, or leaves ambiguous where such a definition
//! shares its name, runs the cascade again over the written definitions alone and takes what that run binds; a member
//! of the type the receiver is declared as binds in either run. A value a macro invocation writes binds no call.

/// A receiver that names an import binds an export of the imported directory, or what the imported module's file shows
/// the call.
///
/// A call of a name imported from a module's file binds what that file shows it under the name. The file shows an
/// export to any call, a definition it does not export to a call from the file or a file it includes, directly or
/// through others, and a test definition only to test code that shares an include root with the file. A dot import
/// binds where one dot import answers the name. A receiver that names the module an included file declares binds that
/// file's definition of the name. In a language whose import names an export of a module, as TypeScript's does, such a
/// call binds that export, through the re-exports of the files on the way. Under
/// [`ModuleMembers::Reached`](kartta_lang::ModuleMembers::Reached), a receiver an import binds to a module's file, and
/// a bare call of a name an import takes from one, binds the definition the name leads to: one at the top level of that
/// file or, through the imports of that file in turn, of another.
pub const IMPORT: u8 = 95;
/// A callee or a namespace's value written qualified binds the symbol of that qualified name.
///
/// Under [`FreeFunctions::OwnNamespaceFirst`](kartta_lang::FreeFunctions::OwnNamespaceFirst), a bare call binds here
/// the one function of its full name in a namespace.
pub const QUALIFIED: u8 = 90;
/// A callee written with more scopes or fewer than a qualified name keeps binds by its trailing owner and name.
///
/// A qualified callee written inside a namespace binds first, ahead of the qualified name it spells, the definition
/// that its innermost enclosing scope names and the caller's file sees: `time_internal::f` called inside `absl` binds
/// `absl::time_internal::f`.
///
/// `ns::inner::Widget::draw` binds `Widget::draw`, and `Widget::Kind` binds a member of `Widget` of a longer qualified
/// name, `ns::Widget::Kind`, one that the caller's file sees first. A namespace's value written inside an enclosing
/// namespace, `detail::scale` inside `cfg`, binds `cfg::detail::scale` here.
pub const QUALIFIED_TAIL: u8 = 88;
/// A receiver that names an owner binds that owner's member.
pub const RECEIVER: u8 = 85;
/// A local, or a definition in the caller's own file, binds; so does a member of the caller's owner on a written
/// receiver that names no owner.
///
/// The caller's owner binds only once the scope tiers bind nothing, and where a language lists
/// [`kartta_lang::Conventions::own_type_receivers`], off that list only as its
/// [`kartta_lang::Conventions::unlisted_receivers`] say: nowhere, or here.
///
/// A call on a bare name that the language writes only for a class, of which the graph holds no type, binds neither
/// here nor at any tier below the include tiers.
///
/// Under [`kartta_lang::MemberCalls::ModulePaths`], a method call on a value the graph cannot type, or on a type
/// alias, binds a member of the caller's own owner here only as a guess, at [`FIRST_PARTY`], where the language's
/// standard library declares the name or the member is the caller itself: `child.wait()` in `Client::wait`, after
/// `let child = spawn();`. One on an expression whose type nothing shows binds any member of the file at
/// [`FIRST_PARTY`] instead where [`Conventions::runtime_methods`](kartta_lang::Conventions::runtime_methods) lists the
/// name: `self.slots.lock().push(slot)` binds `Queue::push` as a guess.
///
/// Under `ModulePaths` too, a method call on a type alias that other files alone declare binds here only a member of an
/// interface, or one an implementation gives a type the graph does not hold, and one on a value whose type the caller's
/// file shows to lie outside the graph binds no other member at any tier. A name that another type of the graph bears
/// beside such an alias keeps this tier.
///
/// Under [`kartta_lang::CallsOnValues::GuessedInFile`], a member call on the empty receiver binds a definition of the
/// caller's own file at [`UNIQUE`] at most, and the caller itself or a member of its owner at [`FIRST_PARTY`]:
/// `$(el).contents()` binds the file's `Box.contents` as likely.
pub const SAME_FILE: u8 = 80;
/// A definition in the caller's package directory binds, where a language's packages are directories.
///
/// Under [`kartta_lang::MemberCalls::MembersOrExtensions`], a member call that no member of its receiver's type answers
/// binds here an extension function of that type that a file of the caller's package declares: `s.shout()` binds `fun
/// String.shout()`. An extension the caller's own file declares binds at [`SAME_FILE`], one a file it includes at
/// [`INCLUDE`], the first of several that one file declares at [`INCLUDE`] at most, and one of any type on a value
/// whose type the extraction cannot name at [`FIRST_PARTY`]. Under
/// [`kartta_lang::MemberCalls::MembersOrTypedExtensions`] the same holds of an extension method, `s.Twice()` binding
/// `Twice(this string s)`, and a value whose type the extraction cannot name binds none.
///
/// Under [`kartta_lang::MemberExtensions::OfReceiversInScope`], an extension that a class declares as its member and a
/// value in scope offers binds at [`SAME_FILE`] where it extends the receiver's type, and at [`INCLUDE`] where it
/// extends another type, the extraction cannot name the receiver's, or the caller's file imports the extension.
pub const PACKAGE: u8 = 75;
/// The one file of those the caller's file includes that defines the name binds.
///
/// Where the language's includes are transitive and none of those defines the name, the one file of those the
/// includes reach in turn binds a name few definitions share. A method call of a method the language's standard library
/// declares, on a value the graph cannot type, binds here only where its receiver spells the callable's owner, and
/// otherwise at [`FIRST_PARTY`]: `src.as_ptr().cast()` binds the `Ptr::cast` of a module the file declares as a guess.
/// A method call binds at [`FIRST_PARTY`] too where another file the caller includes directly offers a type of the
/// name, which it cannot call: `hasher.hash()` binds the one `hash` member beside `eastl::hash` as a guess.
///
/// Under [`IncludedRuntimeMembers::SpelledOwnOrGuessed`](kartta_lang::IncludedRuntimeMembers::SpelledOwnOrGuessed), a
/// call of a name the language's runtime gives its values, or that callables of several qualified names share, binds a
/// member at [`FIRST_PARTY`] where neither its receiver nor its caller's owner reaches the member's owner:
/// `rows.append(1)` binds the `Shelf.append` of an imported module as a guess. So it binds a function outside every
/// owner, `value.helper()`, where it names its receiver and no import binds that name. A member of the caller's own
/// owner, `self.append(1)` in a class that declares it, binds at [`SAME_FILE`] in place of that guess.
///
/// A bare use under [`ValueUses::Expanded`](kartta_lang::ValueUses::Expanded) that its file and includes leave open
/// binds here the definition of
/// [`Conventions::module_seen_everywhere`](kartta_lang::Conventions::module_seen_everywhere), unless
/// [`Conventions::native_names`](kartta_lang::Conventions::native_names) holds its name.
///
/// Under [`Twins::Overloads`](kartta_lang::Twins::Overloads), a call a tier above binds here where the file of its
/// definition holds another definition of that qualified name that takes the call's count of arguments too, and the
/// types of its arguments, under
/// [`Conventions::argument_conversions`](kartta_lang::Conventions::argument_conversions), select none of them:
/// `F(all[0])` binds `F(int)` here beside `F(string)`, and `F("s")` binds `F(string)` at the tier above. A call of no
/// arguments that such a tier bound to a definition requiring some binds instead the one of those definitions that
/// takes none, at that tier, or the first of several here, and a call that passes an extension method's value as an
/// argument binds here the first definition beside it that extends no type: `Sync.Run(make)` binds `Run(Func<Task<T>>
/// make)` beside `Run(this Task<T> task)`. A construction there reaches here each constructor of its class that takes
/// its count of arguments, where several do and the types of its arguments select none.
///
/// Under [`ScalarOverloads::Exact`](kartta_lang::ScalarOverloads::Exact), a bare call that the tiers above leave
/// ambiguous binds here the one free function of its name, of the files its file reaches and the namespaces it looks
/// the name up in, that its arguments, each of a builtin arithmetic type, match exactly, a non-template ahead of a
/// template: `lo(x, 1.f)` with a `float x` binds `float lo(float, float)` beside `int lo(int, int)`.
///
/// A C++ callee written through a scope with template arguments, `Box<int>::make(1)`, binds here at most the member of
/// the class those arguments pick where that class holds another member of the name, an overload the call may run
/// instead.
///
/// Under [`ModuleMembers::Reached`](kartta_lang::ModuleMembers::Reached), a call through a name that a dot import, a
/// Python `import *`, brings the caller's file or a module on the way binds the definition the name leads to here at
/// most, since the module may keep the name from such an import.
pub const INCLUDE: u8 = 70;
/// A re-export chain from an included file binds the definition it renames.
pub const RE_EXPORT: u8 = 65;
/// The one callable of the name binds from anywhere, and where the language's includes paste text, from a file that
/// reaches it or a declaration of it, or that a file reaching one includes directly.
///
/// A call of a method the language's runtime gives its values binds here only where its receiver spells that
/// callable's owner in any case: `session.seek()` binds the one `seek`, `Session.seek`. A method call of a method the
/// language's standard library declares, on a value the graph cannot type, binds here only where its receiver spells
/// the callable's owner, and otherwise at [`FIRST_PARTY`]: `found.start()` binds `Watcher::start` as a guess. A call
/// from outside test code binds no test definition here, and a test definition still counts among the definitions of
/// its name, except against the one type outside test code, which such a call binds.
///
/// A bare use under [`ValueUses::Expanded`](kartta_lang::ValueUses::Expanded) binds here the one definition the files
/// including its file bind the name to, or, where they bind none, the files a public `require` hands its file to,
/// unless that definition is a variable, a constant or an enum.
///
/// A DSHL use its own file and includes leave unbound binds here the one file that declares the name, of all the
/// scripts the use's file compiles in.
///
/// Under [`UntypedMembers::FileFieldByName`](kartta_lang::UntypedMembers::FileFieldByName), a member use on a value of
/// no known type binds here the field of the name its own file declares, where the tree holds no other field of the
/// name, and at [`FIRST_PARTY`] where it holds one.
///
/// Under [`IncludeReach::Script`](kartta_lang::IncludeReach::Script), a bare call whose name several callables share
/// binds here what the files including the caller's file offer it through their other includes, directly or else in
/// turn, where each that offers one offers the same definition: a call in an included `.glsl` file binds the first of
/// the `mod` overloads a header the block included before it defines, as the block's own call does.
///
/// Under [`Conventions::module_seen_everywhere`](kartta_lang::Conventions::module_seen_everywhere), a call with no
/// receiver binds here and at the steps below only a definition its file reaches or that module holds.
///
/// Under [`Receivers::ReturnPaths`](kartta_lang::Receivers::ReturnPaths) and
/// [`ValueUses::Imported`](kartta_lang::ValueUses::Imported) together, a call or a use on a type whose name its file
/// neither declares nor imports binds here a member of a type of that name.
///
/// Under [`ModuleMembers::Reached`](kartta_lang::ModuleMembers::Reached), a call on a module that holds a value under
/// the name binds here the one top-level definition of the name among the files the value's file includes, and a bare
/// call of a name an import takes from a file its own file does not include, which only may be the module, binds the
/// definition the name leads to here at most.
pub const UNIQUE: u8 = 60;
/// A definition a macro invocation writes binds at a tier this high at most, and none below [`SAME_DIR`].
///
/// Such a definition's name is often a trait's method or another file's macro-made namesake, which a call may mean
/// instead.
pub const MADE: u8 = 55;
/// The one callable of the name in the caller's directory binds.
///
/// Here and at the two steps after it, a call from outside test code binds no test definition, and a test definition
/// still counts among the definitions of its name nearest the caller. A method call of a method the language's standard
/// library declares, on a value the graph cannot type, binds here and at the next step only where its receiver spells
/// the callable's owner, and otherwise at [`FIRST_PARTY`].
pub const SAME_DIR: u8 = 50;
/// The one callable of the name in the caller's parent directory binds.
pub const PARENT_DIR: u8 = 30;
/// The one callable of the name outside vendored code binds.
///
/// The one callable of the name nearest the caller binds here too, at any step, where the call's arguments turned
/// another definition of the name away. An attribute write on a value binds here whatever tier found it, where the
/// language marks one by [`kartta_lang::Conventions::setter_suffix`], and so does a member of the caller's owner on a
/// field of a listed receiver, where the language's [`kartta_lang::Conventions::unlisted_receivers`] say so. A file
/// whose top level names a member, which keeps no receiver for the name, lists among the member's references here.
///
/// Under [`kartta_lang::CallsOnValues::NoNearestGuess`], a member call on the empty receiver whose caller's own file or
/// includes offer the caller itself, or a declaration of it, passes over it there where a callable of another name
/// answers the call, and binds here whatever a tier past it finds: `get_impl()->tick()` in `Wrapper::tick` binds
/// `Impl::tick` as a guess. Under [`kartta_lang::UnlistedReceivers::NoOwnMemberOnFields`], a call on a field of a
/// listed receiver passes over a member of the caller's owner the same way: `self.io.save()` in `Editor` binds no
/// `Editor.save`, and `Binding.save` of an included file as a guess.
///
/// A call that reaches a method in place of the one it binds, through a parent of the method's class, reaches it here
/// at most where the class reaches that parent only through a base no scope around its writer declares, which only the
/// names the writer's file imports name: `self.readable()` in `a.Dispatcher.run` reaches `Chat.readable` as a guess
/// under `from a import Dispatcher` and `class Chat(Dispatcher)`.
///
/// Under [`ModuleMembers::Reached`](kartta_lang::ModuleMembers::Reached), a bare call or use of a name an import takes
/// from a module, and a call on a module of a name it takes so, binds a definition of the name in another file here at
/// most where the graph cannot follow the name, or where another import of the name in the same scope leads outside the
/// graph.
pub const FIRST_PARTY: u8 = 15;

/// How sure an answer reads a call or a use bound at a confidence.
///
/// It is certain from [`SAME_FILE`], where the call binds by structure; likely from [`SAME_DIR`], where it binds by
/// the module layout, to a definition a macro writes, to the first of the overloads its argument count leaves, or by
/// its name alone to its one callable in the tree or in the caller's directory, to its one field in the tree or, on a
/// value of no known type, to a definition of the caller's own file; and a guess below, where it binds by its name
/// alone otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Certainty {
    /// Bound at [`SAME_FILE`] or above.
    Certain,
    /// Bound from [`SAME_DIR`] up to below [`SAME_FILE`].
    Likely,
    /// Bound below [`SAME_DIR`].
    Guess,
}

impl Certainty {
    /// How sure an answer reads a call or a use bound at `confidence`.
    #[must_use]
    pub const fn of(confidence: u8) -> Self {
        if confidence >= SAME_FILE {
            Self::Certain
        } else if confidence >= SAME_DIR {
            Self::Likely
        } else {
            Self::Guess
        }
    }

    /// Its word: `certain`, `likely` or `guess`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Certain => "certain",
            Self::Likely => "likely",
            Self::Guess => "guess",
        }
    }

    /// The mark an answer writes for it, `likely` or `guess`; none for a certain one, which answers leave unmarked.
    #[must_use]
    pub const fn mark(self) -> Option<&'static str> {
        match self {
            Self::Certain => None,
            Self::Likely | Self::Guess => Some(self.label()),
        }
    }
}
