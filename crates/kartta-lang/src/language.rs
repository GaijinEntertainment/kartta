use std::any::Any;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::{io, iter};

use crate::arguments::Conversion;
use crate::doc::DocComments;
use crate::extraction::{Extraction, RawExtraction};
use crate::path;
use crate::symbol::SymbolKind;

/// A language the code graph understands: which files are its, what it extracts from their bytes, and how it
/// resolves what it extracted against the repository.
///
/// The engine names no language of its own. It is handed the languages to build with, and each claims its files,
/// extracts them on the build's threads, and resolves its imports through the [`Resolver`] it builds over a read-only
/// [`Repository`]. A crate that implements this trait plugs a language in without a change to kartta.
///
/// Extraction is split in two so that its expensive half can be shared. [`Language::extract`] sees only the bytes, so
/// a cache keyed by their hash and by [`Language::fingerprint`] can hand its result to every file with the same
/// content, in any tree; [`Resolver::resolve`] applies the path and the repository, which no cache shares.
pub trait Language: Send + Sync + fmt::Debug {
    /// The language's name: `go`, `cpp`. Answers report it, and the cache files the language's extractions under it.
    fn name(&self) -> &str;

    /// The family whose files resolve against each other in one graph; the language's own name unless several
    /// languages share one, as TypeScript and JavaScript files call each other.
    ///
    /// The languages of one family build interchangeable [resolvers](Language::resolver): an engine builds one for
    /// the family, from the first of its languages in the order the engine was given them, and resolves every file of
    /// the family through it.
    fn family(&self) -> &str {
        self.name()
    }

    /// Whether the file at `path`, root-relative with forward slashes, is this language's.
    fn claims(&self, path: &str) -> bool;

    /// Why the language leaves out of its graph the file at `path`, a file of its kind that it does not
    /// [claim](Language::claims), as a clause an answer can quote: Go's
    /// `no Go build reads a file whose name starts with _ or .`. `None`, the default, for every other file.
    fn declines(&self, path: &str) -> Option<&str> {
        let _ = path;
        None
    }

    /// Identifies what [`Language::extract`] computes from the same bytes: it changes whenever the grammar or the
    /// language's extraction does, and a cache keeps the extractions of each fingerprint apart. The code of this crate,
    /// which shapes the result too, is identified by [`FINGERPRINT`](crate::FINGERPRINT), which a cache folds in
    /// beside it.
    fn fingerprint(&self) -> &[u8];

    /// The conventions the graph resolves this language's calls under.
    fn conventions(&self) -> Conventions {
        Conventions::DEFAULT
    }

    /// Where the language writes the comments that document a definition from the lines above it; none by default.
    fn doc_comments(&self) -> DocComments {
        DocComments::NONE
    }

    /// What `source`, one file's whole content, holds, from the bytes alone.
    ///
    /// Runs on the build's threads, many files at a time. A file the parser gives no tree for yields an empty
    /// extraction; a tree with syntax errors, which a recovering parser such as tree-sitter returns, is extracted as
    /// far as the language can read it.
    fn extract(&self, source: &[u8]) -> RawExtraction;

    /// Why [`Language::extract`] reads no definition of `source`, a claimed file's whole content, on purpose, as a
    /// clause an answer can quote, as daslang does for a file of its first syntax. `None`, the default, for content the
    /// language reads, whatever it finds in it.
    fn leaves_unread(&self, source: &[u8]) -> Option<&str> {
        let _ = source;
        None
    }

    /// The resolver for one build over `repository`, which the build asks of the first language of the
    /// [family](Language::family) once and then shares between its threads and every file of the family. A language
    /// that reads configuration — a `go.mod`, a `tsconfig.json` — reads it here, and the resolver owns what it read:
    /// it keeps no borrow of `repository`, which each [`Resolver::resolve`] is handed again.
    fn resolver(&self, repository: &dyn Repository) -> Box<dyn Resolver>;
}

/// Applies a file's path and the repository to what its language extracted from the bytes.
///
/// An engine that follows a changing tree resolves a file again when an answer the repository gave its resolution
/// changes, and it learns which answers those were by watching the repository while [`Resolver::resolve`] runs. So
/// `resolve` asks the repository on the thread that called it, and asks again for each file what it needs rather than
/// answering one file from what it asked for another. It reads no file's content: the engine learns that a file's
/// content changed only when it reads that file itself. Configuration is read by [`Language::resolver`] as it builds
/// the resolver, which the engine watches apart: when a change reaches what it read, the engine builds the resolver
/// again, and resolves every file of the family again when what the resolver derived changed, as
/// [`Resolver::resolves_as`] tells.
pub trait Resolver: Any + Send + Sync {
    /// The extraction of the file at `path`, from `raw`: its imports and includes resolved against `repository`, its
    /// symbols' flags completed by what the path shows.
    fn resolve(&self, raw: RawExtraction, path: &str, repository: &dyn Repository) -> Extraction;

    /// Whether this resolver, built again over a changed tree, resolves every file as `kept`, built before the change,
    /// still does over the same tree, so the engine resolves none of the family's files again for the change to its
    /// configuration. A resolver that holds what it derived from its configuration answers whether `kept` is its own
    /// type holding the same, the bytes it derived nothing from left out.
    ///
    /// The default answers `false`, so a change to any byte the resolver read resolves every file of its family again.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::any::Any;
    ///
    /// use kartta_lang::{Extraction, RawExtraction, Repository, Resolver};
    ///
    /// #[derive(PartialEq)]
    /// struct Modules(Vec<String>);
    ///
    /// impl Resolver for Modules {
    ///     fn resolve(&self, raw: RawExtraction, path: &str, _: &dyn Repository) -> Extraction {
    ///         raw.into_extraction(path).0
    ///     }
    ///
    ///     fn resolves_as(&self, kept: &dyn Resolver) -> bool {
    ///         (kept as &dyn Any).downcast_ref::<Self>() == Some(self)
    ///     }
    /// }
    ///
    /// let kept = Modules(vec!["example.com/m".to_owned()]);
    /// assert!(Modules(vec!["example.com/m".to_owned()]).resolves_as(&kept));
    /// assert!(!Modules(vec!["example.com/n".to_owned()]).resolves_as(&kept));
    /// ```
    fn resolves_as(&self, kept: &dyn Resolver) -> bool {
        let _ = kept;
        false
    }
}

/// The repository as a resolver sees it: the files a build indexes, and the bytes of any of them.
///
/// Paths are root-relative with forward slashes, and `.` and the empty path both name the root directory, as
/// [`path::dir`](crate::path::dir) and [`path::join`](crate::path::join) spell it. An index may keep its paths in a
/// compact form it rebuilds on reading, so the lookups hand out owned paths rather than borrowing them.
pub trait Repository: Sync {
    /// Whether `path` is a regular file of the repository.
    fn contains(&self, path: &str) -> bool;

    /// The regular files directly in `dir`, in index order.
    fn files_in_dir<'a>(&'a self, dir: &str) -> Box<dyn Iterator<Item = String> + 'a>;

    /// The regular files `name` directly in a directory whose last component is `dir`, in index order.
    ///
    /// This is for a language that gives the file of every package one name, such as `__init__.py`, where
    /// [`files_named`] answers one file for each package of the tree. The root has no name, so no `dir` finds a file
    /// directly in it. The default filters the answer of [`files_named`].
    ///
    /// [`files_named`]: Repository::files_named
    fn files_in_dirs_named<'a>(
        &'a self,
        dir: &str,
        name: &str,
    ) -> Box<dyn Iterator<Item = String> + 'a> {
        let dir = dir.to_owned();
        Box::new(self.files_named(name).filter(move |file| {
            (file.rsplit_once('/')).is_some_and(|(around, _)| path::base(around) == dir)
        }))
    }

    /// The regular files whose last component is `name`, in index order.
    fn files_named<'a>(&'a self, name: &str) -> Box<dyn Iterator<Item = String> + 'a>;

    /// The regular files whose last component equals `name` when ASCII letters are compared without case, in index
    /// order. A byte outside ASCII matches only itself.
    ///
    /// This is for a language whose files a build finds on a file system that ignores letter case, such as a C++
    /// include that Windows opens in whatever case it is written. The default answers [`files_named`] alone, for a
    /// repository that cannot compare names without case.
    ///
    /// [`files_named`]: Repository::files_named
    fn files_named_ignoring_case<'a>(
        &'a self,
        name: &str,
    ) -> Box<dyn Iterator<Item = String> + 'a> {
        self.files_named(name)
    }

    /// The regular files whose path equals `path` when ASCII letters are compared without case, `path` itself among
    /// them when it is one, in index order. A byte outside ASCII matches only itself.
    ///
    /// This is for a language whose loader ignores letter case, such as a game engine reading its files from an
    /// archive that lowercases every path. The default answers `path` alone when it is a file, for a repository that
    /// cannot compare paths without case.
    fn files_ignoring_case<'a>(&'a self, path: &str) -> Box<dyn Iterator<Item = String> + 'a> {
        Box::new(self.contains(path).then(|| path.to_owned()).into_iter())
    }

    /// The regular files whose last component ends in a dot and `extension`, ASCII letters compared without case, in
    /// index order.
    ///
    /// The answer reads the path of every entry, so it is for a [`Language::resolver`] that finds its configuration by
    /// where the files of its language lie, because no convention names the configuration, and not for
    /// [`Resolver::resolve`]. The default answers no file, for a repository that cannot list its files.
    fn files_with_extension<'a>(
        &'a self,
        extension: &str,
    ) -> Box<dyn Iterator<Item = String> + 'a> {
        let _ = extension;
        Box::new(iter::empty())
    }

    /// The content of the file at `path`.
    ///
    /// # Errors
    ///
    /// The error of reading it.
    fn read(&self, path: &str) -> io::Result<Vec<u8>>;
}

/// The conventions a language's calls resolve under and its uses are recorded by, which the graph cannot infer from its
/// extractions. The default states those of the languages that change none.
///
/// The struct is `#[non_exhaustive]` so that a field the graph comes to need breaks no language crate, one kartta does
/// not ship included: outside `kartta-lang` no struct literal or `..` update builds it. A language cannot tell at
/// compile time that a field it should set was added; the field keeps its default until the language states it.
///
/// Each enum among its fields is `#[non_exhaustive]` for the same reason, so that a rule a language comes to need is a
/// new variant in a minor release. A language that states a new variant needs a graph of that release: an older one
/// reads the variant as the enum's default where it matches and as none of the others where it compares, and an unknown
/// [`Receiver`](crate::Receiver) as an empty [`Path`](crate::Receiver::Path).
///
/// # Examples
///
/// A language states its conventions as a `const` that sets the fields it changes on the default, which leaves a field
/// added later at its default too:
///
/// ```
/// use kartta_lang::{Conventions, OwnMembers, TypeUses};
///
/// const CONVENTIONS: Conventions = {
///     let mut conventions = Conventions::DEFAULT;
///     conventions.own_members = OwnMembers::Unreached;
///     conventions.type_uses = TypeUses::Nowhere;
///     conventions
/// };
///
/// assert_eq!(CONVENTIONS.own_members, OwnMembers::Unreached);
/// assert_eq!(CONVENTIONS.values_are_call_targets, Conventions::DEFAULT.values_are_call_targets);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Conventions {
    /// When a bare call inside a member reaches the members of that member's own owner. A bare call inside a member of
    /// a namespace reaches the namespace's members whatever this says, because a namespace is a lexical scope.
    pub own_members: OwnMembers,
    /// What a bare call that reaches no member of the caller's own owner takes from the owners that owner derives
    /// from.
    pub inherited_members: InheritedMembers,
    /// Whether a variable or a constant can be called. True where a function-valued binding is a callable form of the
    /// language; false where such a name is data, and a call of it is some other symbol's.
    pub values_are_call_targets: bool,
    /// Where a call reaches a function a body declares.
    pub local_functions: LocalFunctions,
    /// Whether a call can bind a namespace of the name it calls.
    pub namespace_calls: NamespaceCalls,
    /// The separator that joins an owner's chain of names, `.` in `A.Worker` and `::` in `a::Worker`, where an owner
    /// is such a chain: a receiver that spells the chain's end at a separator, `Worker` or `m::Worker` for
    /// `a::m::Worker`, names that owner. `None` where an owner is a single name.
    pub owner_chain_separator: Option<&'static str>,
    /// The separator that joins a class's own methods to their owner, `.` in Ruby's `Formula.build`, where one owner
    /// can hold a class method and an instance method of one name, `Formula.build` beside `Formula#build`. A member
    /// call's receiver or a use's receiver path that ends in it is the class itself: `Formula.` names the owner
    /// `Formula`, and `.` alone a class the language cannot name. Of an owner's methods of the name, a receiver on the
    /// class reaches those joined with this separator first, and any other receiver the others first; an owner that
    /// holds only one kind offers it to both, but for a call on the class that a method of a class above it or one of
    /// [`Conventions::class_object_methods`] answers ahead of an instance method. `None` where the language keeps no
    /// such methods apart.
    pub class_member_separator: Option<&'static str>,
    /// The public methods the language's runtime gives every class, in ascending order, where
    /// [`Conventions::class_member_separator`] keeps a class's own methods apart: Ruby's `name` and `new`. A member
    /// call of one on a class binds no instance method of a class, but where a type's body makes the call on that type.
    /// Empty where a language names none.
    pub class_object_methods: &'static [&'static str],
    /// Whether a bare call reaches a member of an owner whose chain encloses the caller's own owner at
    /// [`Conventions::owner_chain_separator`], as a TypeScript `namespace` is a lexical scope of what it holds.
    pub bare_call_reaches_enclosing_owners: bool,
    /// The separator a qualified name joins its scopes with, `::` in `ns::Widget::draw`, where a member's qualified
    /// name keeps only its owner, `Widget::draw`, and an owner is a single name: a callee written with more scopes
    /// than that is read by its trailing `Widget::draw`, a callee written from the root, `::draw`, names a global
    /// symbol, and a base written `ns::Base` names the owner `Base`. A receiver names the owner of its last name,
    /// `Widget` for `b::Widget`, and of the classes of that name nearest the caller, the one its spelling names from
    /// the caller's scope outward. `None` where a language writes no such names.
    pub scope_separator: Option<&'static str>,
    /// How the extraction writes each entry of `Symbol::parents`.
    pub parent_spelling: ParentSpelling,
    /// Whether a package is the files of one directory that declare it, as a Go package is: they see each other's
    /// package-level symbols with no import, and an import names the directory.
    pub directory_packages: bool,
    /// Which namespaces around a type name hand it their types by qualified name, wherever the files that declare
    /// those types sit.
    pub namespace_types: NamespaceTypes,
    /// Which packages' free functions a bare call binds by name alone.
    pub free_functions: FreeFunctions,
    /// Which extension functions a bare call binds.
    pub bare_extensions: BareExtensions,
    /// Which extension functions that a class declares as its members a call on a value binds.
    pub member_extensions: MemberExtensions,
    /// How far through its includes a file's calls bind the names they define.
    pub include_reach: IncludeReach,
    /// Which file an include stands for in what another file reaches through it.
    pub include_lookup: IncludeLookup,
    /// The files the language records as including a file, as a phrase an answer can quote after "counts", where a
    /// count of a file's includers would otherwise read as one of every file that names it: Rust's `the files whose
    /// bodiless mod declaration loads this file, so a crate root has none, and not a file that only names its items in
    /// a use declaration or a path`. `None` where the language states none.
    pub includers: Option<&'static str>,
    /// The files of this language the language records as including a file of another language, as a phrase an
    /// answer quotes after "counts" as it quotes [`Conventions::includers`]: Jam's `the Jam files whose Sources
    /// list names this file`. A question about such a file, which that file's own graph cannot answer, lists them.
    /// `None` where the language records no include of another language's file.
    pub foreign_includers: Option<&'static str>,
    /// The module every file sees with no include, where only includes put a definition in a file's scope: a call with
    /// no receiver binds by its name alone only a definition of a file its own file reaches through includes, however
    /// deep, or of the file whose package this names, and a bare use under [`ValueUses::Expanded`] that the use's file
    /// and includes leave open binds its definition. `None` where the language's scope reaches further.
    pub module_seen_everywhere: Option<&'static str>,
    /// What a member call, `x.f()`, can call besides a member.
    pub member_calls: MemberCalls,
    /// The methods the language's runtime gives its own values, a string's, an array's or a table's, in ascending
    /// order: a member call of one, `line.trim()`, binds no free definition, and a member of the name only where scope
    /// reaches it, the caller's file, its imports, package or includes, or the caller's own owner, or as the name's one
    /// callable where its receiver spells that callable's owner, `session.seek()` for a `Session`, because a call on
    /// such a value reaches the runtime, not a function of the repository. Empty where a language names none.
    pub runtime_methods: &'static [&'static str],
    /// The methods the language's standard library declares, in ascending order: a method call of one, marked by
    /// `CallRef::calls_a_method`, on a value whose type the graph does not follow, `found.start()`, binds a callable
    /// of its name that no scope of the value names only as a guess, the one callable, a nearest one or, in the
    /// caller's own file, a member of the caller's own owner, unless its receiver spells that callable's owner, because
    /// the value is as often one of the library's or of a crate outside the tree as one of the repository's. Empty
    /// where a language names none.
    pub library_methods: &'static [&'static str],
    /// The methods of the standard library's interfaces that a repository's type can declare, in ascending order,
    /// where a type implements an interface without naming it: the library may call such a method on a value of the
    /// type, so a dead-code query counts a type's method of one as dispatched. Empty where a language names none.
    pub library_interface_methods: &'static [&'static str],
    /// The types of the standard library that the repository's code holds values of, which no file of the repository
    /// declares: a call on a value of one, or through one, that the type's own method takes binds no extension method,
    /// and one it takes none of binds an extension method of a type the value converts to. `None` where a language
    /// names none.
    pub library_types: Option<LibraryTypes>,
    /// The namespace of the standard library, C++'s `std`. A call of a qualified name in it binds a definition of the
    /// tree only where the caller's file reaches that definition's file, a vendored standard library's included: a
    /// qualified lookup finds only the declarations its translation unit holds before the call, and a specialization
    /// serves only a use its declaration is reachable from, so elsewhere the callee is the standard library the build
    /// compiles against. `None` where a language names none.
    pub library_namespace: Option<&'static str>,
    /// The character that ends the name of the method an attribute write calls, Ruby's `=` in `f=`, where the language
    /// names one so. A call of such a method on a value whose type the graph does not follow, `x.f = 1`, binds only as
    /// a guess, because many types declare a writer of one name. `None` where a language names none.
    pub setter_suffix: Option<char>,
    /// The words a member's signature writes for a property's accessors, the getter's first, then each setter's: right
    /// before its name, TypeScript's and JavaScript's `get` in `get size()` and `set` in `set size(value)`, or bare in
    /// the list of accessors after its name, where one with no body writes its `;` right after the word, C#'s `get`
    /// and `set` in `Size { get {…} set; }`, and an arrow right after the name is the getter's body, `Size => …`. Words
    /// that end in `(` open instead the accessors a member's signature writes after its type, Kotlin's `get(` and
    /// `set(` in `size: Int get() = … private set(value) {…}`, where one with no body writes no `…`.
    /// A member read of such a property runs its getter and a member write runs its setter, so the use is a call of
    /// the accessor it runs. `None` where a language writes no such accessors.
    pub accessor_words: Option<(&'static str, &'static [&'static str])>,
    /// The decorators that make a method an accessor of the property of its name, the getter's, then the setter's, each
    /// by the last name of its chain: Python's `property` in `@property def size(self)` and `setter` in
    /// `@size.setter def size(self, value)`, each written before the head in the method's signature. A member read or
    /// write runs the accessor as [`Conventions::accessor_words`] says. The one exception is a use whose receiver is a
    /// [`Receiver::Path`](crate::Receiver::Path) that is not empty: the path names the class, which holds the property
    /// itself, so the use runs no accessor. `None` where a language writes no such decorators.
    pub accessor_decorators: Option<(&'static [&'static str], &'static str)>,
    /// Which members of the files a file includes a member call of one of the
    /// [`Conventions::runtime_methods`] binds, under [`IncludedRuntimeMembers::SpelledOwnOrExported`] any method call
    /// on a value too, and under [`IncludedRuntimeMembers::SpelledOwnOrGuessed`] any other call.
    pub included_runtime_members: IncludedRuntimeMembers,
    /// What an owner that no type of its name declares is.
    pub untyped_owners: UntypedOwners,
    /// Whether a member call on a value, `x.f()` with an `x` that names no owner, guesses the callable of its name
    /// nearest the caller.
    pub calls_on_values: CallsOnValues,
    /// Whether a function can call itself.
    pub recursion: Recursion,
    /// What a member call's receiver spells.
    pub receivers: Receivers,
    /// What a receiver written as a bare name, of letters, digits and `_`, names.
    pub bare_receivers: BareReceivers,
    /// The receivers a member call writes for a value of the caller's own type: its own receiver, as `self` and `cls`
    /// in Python, and `other`, as a comparison names its second operand. Where the language lists them, a member call
    /// on any other name that names no owner, a value's, binds as [`Conventions::unlisted_receivers`] says. A language
    /// that records its own receiver as the name of the caller's owner, as Rust does `self` and `Self`, lists only
    /// `other`, since a call on that name binds through the owner it names. `None` keeps the caller's own owner for
    /// every name.
    pub own_type_receivers: Option<&'static [&'static str]>,
    /// Whose value the caller's own receiver names in a function nested in a method.
    pub nested_functions: NestedFunctions,
    /// What a member call on a name outside [`Conventions::own_type_receivers`] binds of the caller's own owner.
    pub unlisted_receivers: UnlistedReceivers,
    /// The receivers a member call writes for the caller's base class, as Quirrel's `base`, daslang's `super` and PHP's
    /// `parent`. A member call on one binds the member of the name that the first base the caller's class declares
    /// holds, else the one the nearest class above that base holds, and nothing where the graph holds neither, so never
    /// a member of the caller's own class. A member read or written on one, as C#'s `base.Size`, which a use records
    /// as its [`Receiver::Path`](crate::Receiver::Path), binds and names its member in the same way. Empty where a
    /// language writes none.
    pub base_receivers: &'static [&'static str],
    /// The method a construction runs where a class declares it under one name, as PHP's `__construct` and Python's
    /// `__init__`; a call bound to another class's runs that class's own, never an override of it. A call of it on a
    /// receiver written from the root binds what that class's table holds, and nothing where the table holds none, so
    /// never another class's. Where a language's extraction records a construction's run of it, it records it right
    /// after a call of the class's last name on the class written from the root; on a class the graph does not hold,
    /// that call alone counts among the calls that bound nothing. `None` where a language has no such name.
    pub constructor: Option<&'static str>,
    /// What a member call on a class the graph holds reaches of the types above that class.
    pub receiver_members: ReceiverMembers,
    /// What a member call on a name an import binds to a module's file binds past what that file exports.
    pub module_members: ModuleMembers,
    /// Where the language records a use of a type.
    pub type_uses: TypeUses,
    /// Where the language records a read or a write of a field, a variable or a constant.
    pub data_uses: DataUses,
    /// The kinds among field, variable and constant whose reads and writes the language records nowhere, as Rust
    /// records no access to a field: a definition of such a kind has no use but one that spells its name as something
    /// else, a callable's, would, so no use of it does not show that nothing reads it. Empty where the language records
    /// such uses of every kind it extracts.
    pub unrecorded_data: &'static [SymbolKind],
    /// The kinds of definition that files of the language declare and its extraction leaves out, as the words an answer
    /// puts after "records no", the first in the singular: Go's `embedded field`. They never name a function's
    /// parameter, take in a local of its body only where that makes them shorter and complete, and pass over a form too
    /// rare to earn its words in every answer that states them. `None` where the extraction records every kind, or
    /// where the language states none it leaves out.
    pub unrecorded_definitions: Option<&'static str>,
    /// Where a bare use of a name that its own file does not declare binds.
    pub value_uses: ValueUses,
    /// The names the runtime answers before [`module_seen_everywhere`](Self::module_seen_everywhere) does, in functions
    /// no file holds: such a use binds nothing past the use's file and includes. A bare parent of such a name that no
    /// import binds names no type of another file.
    pub native_names: &'static [&'static str],
    /// What a member use on a value of a type the language cannot name binds.
    pub untyped_members: UntypedMembers,
    /// Which calls bind apart from the definitions other calls of their name bind.
    pub calls_apart: CallsApart,
    /// What a call reaches where the tier that binds it holds several definitions of one qualified name equal.
    pub twins: Twins,
    /// Where an overload of a function may be defined, which says what a definition a call's count of arguments
    /// turns away shows of the definitions the count leaves.
    pub overloads: Overloads,
    /// Which interfaces a type implements and which of their methods its method stands for, so that a call bound to a
    /// parent's method may run the type's method of the name.
    pub implements: Implements,
    /// The calls that name the member that runs, so that a call bound to a parent's method runs no method that
    /// [`Conventions::implements`] reads as standing for it.
    pub named_member_calls: NamedMemberCalls,
    /// Whether [`Symbol::exported`](crate::Symbol::exported) follows what the language exports.
    pub exports: Exports,
    /// Which classes a value of the type a call's receiver names may be an instance of, so that a call bound to a
    /// parent's method runs no method of the others.
    pub declared_types: DeclaredTypes,
    /// Whether the types of one qualified name are parts of one type.
    pub type_parts: TypeParts,
    /// What a bare call that the cascade leaves ambiguous binds by the builtin arithmetic types of its arguments. It
    /// reads the texts that [`argument_conversions`](Self::argument_conversions) reads in another form, so a language
    /// sets one of the two at most.
    pub scalar_overloads: ScalarOverloads,
    /// How the language converts an argument to a parameter's type, by which a call under [`Twins::Overloads`] binds
    /// the overload its arguments' types select. `None` where the extraction records no such types. Which type is below
    /// another comes from the graph and [`library_types`](Self::library_types), and where a language names none, a
    /// conversion that depends on it stays unknown and rules no overload out. No language sets it beside
    /// [`scalar_overloads`](Self::scalar_overloads), which reads the same texts in another form.
    pub argument_conversions: Option<ArgumentConversions>,
    /// Which types a call that binds a type constructs.
    pub type_constructions: TypeConstructions,
    /// The extensions, in any letter case, of the sources none of whose calls names a type, C's `c`: C looks a called
    /// name up apart from a struct's, a union's or an enumeration's tag and has no constructor, so such a call binds no
    /// type and no constructor, where C++'s `T(1)` may construct the type it names. So does no call of a file that such
    /// a source includes, directly or through other files, and no source includes that
    /// [reads as C++](crate::scalar::names_cpp_source) by its own extension. Empty where a language has no such
    /// sources.
    pub type_free_sources: &'static [&'static str],
}

impl Conventions {
    /// The default conventions, which [`Conventions::default`] returns, as a value a `const` can start from.
    pub const DEFAULT: Self = Self {
        own_members: OwnMembers::Fallback,
        inherited_members: InheritedMembers::Unreached,
        values_are_call_targets: true,
        local_functions: LocalFunctions::InTheirBody,
        namespace_calls: NamespaceCalls::Bound,
        owner_chain_separator: None,
        class_member_separator: None,
        class_object_methods: &[],
        bare_call_reaches_enclosing_owners: false,
        scope_separator: None,
        parent_spelling: ParentSpelling::Written,
        directory_packages: false,
        namespace_types: NamespaceTypes::Directories,
        free_functions: FreeFunctions::OfAnyPackage,
        bare_extensions: BareExtensions::OfAnyType,
        member_extensions: MemberExtensions::ByName,
        include_reach: IncludeReach::Direct,
        include_lookup: IncludeLookup::Resolved,
        includers: None,
        foreign_includers: None,
        module_seen_everywhere: None,
        member_calls: MemberCalls::NearbyFreeFunctions,
        runtime_methods: &[],
        library_methods: &[],
        library_interface_methods: &[],
        library_types: None,
        library_namespace: None,
        setter_suffix: None,
        accessor_words: None,
        accessor_decorators: None,
        included_runtime_members: IncludedRuntimeMembers::Any,
        untyped_owners: UntypedOwners::Types,
        calls_on_values: CallsOnValues::NearestGuessed,
        recursion: Recursion::Allowed,
        receivers: Receivers::Owners,
        bare_receivers: BareReceivers::Any,
        own_type_receivers: None,
        nested_functions: NestedFunctions::Apart,
        unlisted_receivers: UnlistedReceivers::NoOwnMember,
        base_receivers: &[],
        constructor: None,
        receiver_members: ReceiverMembers::Declared,
        module_members: ModuleMembers::Anywhere,
        type_uses: TypeUses::Partial,
        data_uses: DataUses::Partial,
        unrecorded_data: &[],
        unrecorded_definitions: None,
        value_uses: ValueUses::Declared,
        native_names: &[],
        untyped_members: UntypedMembers::FileField,
        calls_apart: CallsApart::None,
        twins: Twins::First,
        overloads: Overloads::Anywhere,
        implements: Implements::Declared,
        named_member_calls: NamedMemberCalls::BaseReceivers,
        exports: Exports::Recorded,
        declared_types: DeclaredTypes::Classes,
        type_parts: TypeParts::Apart,
        scalar_overloads: ScalarOverloads::Unread,
        argument_conversions: None,
        type_constructions: TypeConstructions::AnyType,
        type_free_sources: &[],
    };
}

impl Default for Conventions {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Where an overload of a function may be defined.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Overloads {
    /// Anywhere, outside the graph included, as a native function may share a daslang script function's name: a
    /// definition a call's count of arguments turns away shows the name has overloads, so the one the count leaves
    /// binds no guess.
    #[default]
    Anywhere,
    /// Beside it, as TypeScript's overload signatures directly precede the implementation they belong to: a definition
    /// of a call's name the count turns away is another function, so the one the count leaves binds as though the name
    /// held nothing else wherever every definition left declares the arguments it takes. A member call whose count
    /// turns away a definition its own file holds binds another file's definition as a guess.
    Together,
}

/// What a member call on a receiver a language does not list among its [`Conventions::own_type_receivers`] binds of the
/// caller's own owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum UnlistedReceivers {
    /// Nothing: the call goes on to the tiers after the caller's own owner.
    #[default]
    NoOwnMember,
    /// Nothing, as under [`UnlistedReceivers::NoOwnMember`], and at no other tier either where the receiver is a field
    /// of a listed one, `self.io` or `self.io.raw`, which holds another object: the scope tiers pass over the member,
    /// and what a tier past it finds is a guess. A language sets it with [`Receivers::Owners`],
    /// [`UntypedOwners::Types`] and no [`Conventions::scope_separator`] alone, since with a separator a field of no
    /// known type loses its spelling before the scope tiers read it. Its walk joins the fields after a listed name with
    /// `.` and writes nothing else there: a call or a subscript, `self.next()`, would read as a field.
    NoOwnMemberOnFields,
    /// Its member, as on a listed receiver, and as a guess on one field of a listed receiver, `this.slot`, which holds
    /// any class: the list then says only which receivers name the caller's class.
    OwnMemberFieldsAsGuess,
}

/// Whether the types of one qualified name are parts of one type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum TypeParts {
    /// Each is a type of its own, as two files' top-level classes of one name are.
    #[default]
    Apart,
    /// They are parts of one type, as C#'s `partial` declarations are: the parents of every part are the type's, and
    /// a member any part holds is the type's own.
    OneType,
}

/// What a bare call that the cascade leaves ambiguous binds by the builtin arithmetic types of its arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ScalarOverloads {
    /// Nothing: the extraction records no such types, or the language picks no overload by them.
    #[default]
    Unread,
    /// The one free function of its name that each argument matches exactly, a non-template ahead of a template, where
    /// every argument's type is one the extraction records.
    Exact,
}

/// Which types a call that binds a type constructs, so that a call bound to another type binds nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum TypeConstructions {
    /// Every type: a call binds whatever type it names.
    #[default]
    AnyType,
    /// A class or a struct, which a constructor initializes: a call bound to an enumeration, or to an alias whose
    /// [value type](crate::Symbol::value_types) is one empty path or names only such types, makes a value that no call
    /// initializes: it binds nothing and is none of the calls that bound nothing.
    ClassesOnly,
}

/// How the extraction writes each entry of `Symbol::parents`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ParentSpelling {
    /// As the file spells it, which the graph reads through the language's scopes.
    #[default]
    Written,
    /// From the root, as the qualified name the language compiles it to: a base is the type of exactly that qualified
    /// name, and the graph holds none where that name is a type outside the tree, whatever namesake a file reaches. A
    /// receiver that starts with a separator reads the same way.
    FromRoot,
}

/// Which namespaces around a type name hand it their types by qualified name, wherever their files sit.
///
/// Of the types of the name the graph holds, the name reaches the one whose qualified name is the innermost such
/// namespace joined to the name as written, several of one such name told apart by the directories the file
/// dot-imports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum NamespaceTypes {
    /// None: a namespace's types are those of the directories the file dot-imports.
    #[default]
    Directories,
    /// The file's own package and the types around the name inside it, as a Java or Kotlin package spans every file
    /// that declares it and no package encloses another; a name qualified from the root names its type.
    Package,
    /// The namespace and the types around the name, then each namespace enclosing them, up to the global one, as C#
    /// looks a name up. A type of such a namespace hides one the file imports, but one an import written inside a
    /// nearer namespace's declaration brings in; one of test code hides none from code outside it.
    Enclosing,
}

/// Which packages' free functions a bare call binds by name alone, where no scope the graph reads offers the name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum FreeFunctions {
    /// Any package's.
    #[default]
    OfAnyPackage,
    /// Those of the full name the call has, and nothing else of the name, as PHP looks a function up. A callee that
    /// starts with `\` spells the full name from the root, `\App\run`. Any other is a plain name: a function of the
    /// caller's own namespace, and where that holds none, one outside every namespace.
    OwnNamespaceFirst,
    /// Those of the caller's own package, those its file imports, by name or with their whole package, as an
    /// [`ImportBinding`](crate::ImportBinding) under `.` with no directory names either, and those of the packages
    /// the language imports into the file itself.
    Imported(DefaultImports),
}

/// Lists, from a file's path, the packages whose functions the language brings into the file with no import written.
///
/// A Kotlin file gets the standard library's, and a Java file of the same family gets none.
#[derive(Debug, Clone, Copy)]
pub struct DefaultImports(pub fn(&str) -> &'static [&'static str]);

impl PartialEq for DefaultImports {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.0, other.0)
    }
}

impl Eq for DefaultImports {}

impl Hash for DefaultImports {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

/// Which extension functions a bare call binds.
///
/// An extension function is one with parents: the first names the type it extends as written, and the last, where there
/// are two, the bound that a type parameter written there stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum BareExtensions {
    /// Any type's.
    #[default]
    OfAnyType,
    /// Those of a type that a value in scope where the call is written may be, in the files [`ExtensionCallers`] names:
    /// an instance of a class around the caller, or the value the caller extends. A call
    /// [on a value no definition shows](crate::CallRef::on_an_unseen_value) and a call in any other file bind any
    /// type's.
    OfReceiversInScope(ExtensionCallers),
}

/// Which extension functions that a class declares as its members, methods with parents, a call on a value binds under
/// [`MemberCalls::MembersOrExtensions`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum MemberExtensions {
    /// Those its name reaches, as a member of the class that declares them.
    #[default]
    ByName,
    /// Those that a value in scope where the call is written declares or inherits: an instance of a class around the
    /// caller, where [`MemberScopes`] says that one is in scope, the companion object of such a class, or the value
    /// the caller extends. One that [`MemberScopes`] says is private binds only in the code of its class. A member
    /// qualified through a scope inside its class is one of the companion object. After these come those that the
    /// call's file imports by their qualified names. A call
    /// [on a value no definition shows](crate::CallRef::on_an_unseen_value) binds by its name one of its own file, or
    /// an exported one, too.
    OfReceiversInScope(MemberScopes),
}

/// Says from [signatures](crate::Symbol::signature) what the code of a class has in its scope.
#[derive(Debug, Clone, Copy)]
pub struct MemberScopes {
    /// Whether the code of the nested type that the first declares has an instance in scope of the type around it,
    /// which the second declares.
    pub has_the_outer_instance: fn(&str, &str) -> bool,
    /// Whether it declares a private definition. The code of the class that declares a private member sees it, the
    /// types nested in that class included. The code of the file that declares a private definition at the top level
    /// sees it.
    pub is_private: fn(&str) -> bool,
}

impl PartialEq for MemberScopes {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.has_the_outer_instance, other.has_the_outer_instance)
            && std::ptr::fn_addr_eq(self.is_private, other.is_private)
    }
}

impl Eq for MemberScopes {}

impl Hash for MemberScopes {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (self.has_the_outer_instance, self.is_private).hash(state);
    }
}

/// What a member call on a class the graph holds, named by the receiver or one of
/// [`Conventions::own_type_receivers`], reaches of the types above that class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ReceiverMembers {
    /// Nothing the receiver's tier reads, as a language with no opt-in stands, and as C++ and Go stay: C++ looks its
    /// bases up under [`InheritedMembers::Found`], and Go through [`Receivers::TypePaths`].
    #[default]
    Declared,
    /// The member the nearest type above the class holds, where the class holds none, ahead of a namesake of the
    /// class: the `parents` of each type breadth-first, a level's traits first, as PHP's method table takes a class's
    /// own method, then its traits', then its parent's, and an interface's declaration only where no body above the
    /// class holds the member.
    Inherited,
    /// [`ReceiverMembers::Inherited`], where a field of the name that the walk meets ahead of the member hides it and
    /// the call binds nothing, as a class's values and methods share one table: Quirrel's `_members`. A field with no
    /// member above it leaves the call to the name tiers, since a Quirrel class hands on a function of its file as
    /// `f = f`.
    InheritedUpToFields,
    /// [`ReceiverMembers::InheritedUpToFields`], where a field answers with no member above it too, as a call on a
    /// field runs what the field holds, and standing in for Python's C3 order. A field with
    /// [`value_types`](crate::Symbol::value_types) only declares the name, so the walk goes past it.
    InheritedUpToAnyField,
}

/// What a member call on a name an [`ImportBinding`](crate::ImportBinding) gives a module's file binds past what that
/// file exports, and what a name such a binding takes from a module's file leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ModuleMembers {
    /// What the call's name binds, wherever it is defined.
    #[default]
    Anywhere,
    /// What the module holds, as a Python module's namespace holds what its code binds and no more: what an import of
    /// the module's file takes under the name, which another module can hold so in turn, else a definition at the top
    /// level of that file, exported or not. A value the file gives the name, as `choice = _inst.choice` does, stands
    /// for a definition or a member of the name in a file the value's file includes, where one alone may be meant. A
    /// name an import takes from a module is what the module holds under it too.
    ///
    /// Several imports of a name in one scope lead to a definition where each leads to it, and one in a body,
    /// [`ImportBinding::scope`](crate::ImportBinding::scope), holds for that body alone.
    ///
    /// A module whose file gives the name stated here a value at its top level, by a definition, an assignment or
    /// an import, answers any name, as one with a Python `__getattr__` does, so there a name it does not hold binds
    /// wherever it is defined.
    Reached(&'static str),
}

/// Whose value one of [`Conventions::own_type_receivers`] names in a function nested in a method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum NestedFunctions {
    /// No value the language shows: the function reaches no instance of the class around the method.
    #[default]
    Apart,
    /// The method's own, as Python's nested function reads the method's `self` from the scope around it. One that takes
    /// a parameter of the name reads as the method's too, since the method hands such a function its own `self`.
    InTheMethod,
}

/// How far through its includes a file's calls bind the names they define.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum IncludeReach {
    /// The files it includes itself: an import names one module, and what that module imports in turn is not in the
    /// importing file's scope.
    #[default]
    Direct,
    /// Every file it reaches through includes, however deep, as a C or C++ `#include` pastes the included text in
    /// place. A call whose receiver names an owner or an import binds through that name, not through includes. A
    /// name's one callable binds a call only where the caller's file, or a file that includes it directly, reaches that
    /// callable or a declaration of it.
    Transitive,
    /// Every file it reaches through includes, however deep, as a DSHL script joins its includes, under
    /// [`IncludeReach::Transitive`]'s rule for a call past the direct includes, unless a copy of the name sits nearer
    /// the call than the file reached. A name's one callable binds a call wherever it is, since no name comes from
    /// outside the repository and it can sit in a file behind an include the resolver cannot follow. For the same
    /// reason, a definition a call's arguments turn away shows no overload the graph lacks, so what is left binds as
    /// though the name held nothing else. A type that a use's receiver or a base names, and that neither the file nor
    /// the files it includes itself declare, is the one the other files it reaches declare, else the one that the files
    /// including it declare or reach, or, where these hold none, the first file that does on each path further up; two
    /// such files name none.
    Script,
}

/// Which file an include stands for in what another file reaches through it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum IncludeLookup {
    /// The file it resolved to: an include names one file, whatever file a compile starts from.
    #[default]
    Resolved,
    /// The file of its name beside the file the reach starts from, where there is one, as a DSHL game's
    /// configuration lists the game's own shader directory first; else the file it resolved to. An include that the
    /// starting file writes itself, and one of a file beside the file that writes it, stand for the file they resolved
    /// to.
    StartingDirectoryFirst,
}

/// What a member call's receiver spells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Receivers {
    /// The owner of the member the call reaches, as the language writes owners, or an import: the graph binds a member
    /// of an owner of that name. Where scopes nest, a name the caller's body does not declare is spelled after the
    /// operator that takes the member, `.lock` or `->lock`, and the graph binds a member of the owner the
    /// [value type](crate::Symbol::value_types) of the caller's owner's field of that name names, else of a base's.
    #[default]
    Owners,
    /// A type path, which names the receiver's type in the scope of the calling file. It starts with a name that the
    /// file's package declares or that an import of the file binds, `Server` or `http`, and goes on in steps: `.name`
    /// selects a member of a package or a field or a method of a type, `()` takes the first result of calling what
    /// precedes and `()#n` its result `n`, counted from zero, so `()` is `()#0` and `pkg.Open()#1` is the second
    /// result of `pkg.Open`, `[]` takes an element of a container, the second value a range over it yields, and `[]#0`
    /// the first. A path that starts with `[]` is a container of what follows, `[]Item`, and one that starts with
    /// `[Key]` yields `Key` first, as a function a range calls does: `[Item]` for one value, `[Key]Item` for two. A
    /// definition a range calls by its name records such a path as its first value type. The graph follows the paths
    /// that definitions give as their [value types](crate::Symbol::value_types) and binds a member of the type the
    /// receiver reaches or of a type that type embeds; a path that leaves the code the graph holds binds nothing.
    TypePaths,
    /// As [`Receivers::Owners`], where a receiver can also spell a chain of calls from an owner, which the extraction
    /// cannot follow past its file: `T::m()::n()?` calls `m` on `T`, then `n` on what `m` returns, and `?` takes what
    /// an `Option`, a `Result` or a `Promise` holds. A chain can start from a bare call, `f()::n()`, which binds as the
    /// call would. The graph finds each method as the owner tier does, reads the owner it returns from its
    /// [value type](crate::Symbol::value_types), and binds the call as one on the last owner. A path that reaches no
    /// type leaves the receiver the value after its `|`, `T::m()|.value` for `.value`, and without one the empty
    /// receiver. A chain can also start from a field of an owner, `T::.f::n()`, found among the fields of the name as
    /// the owner tier finds a method, whose value type gives the owner `n` is called on; a field that holds an `Option`
    /// or a `Result` reaches no type.
    ///
    /// A receiver whose declaration spells a union names its types after a `|` each, `| Project | Task`, without the
    /// types the language defines itself, so `|` alone is a union of those, and `?` stands for one the extraction
    /// cannot name. A language that cannot tell whether the graph holds the one type a declaration spells writes it as
    /// a union of one, `| Project`, where `Project` alone is an owner. The graph binds a member of the one type that
    /// declares the name and leaves the call ambiguous among several, reading a member a type inherits as
    /// [`ReceiverMembers`] says. Where none declares it, a `?` leaves the empty receiver. Without one, a union of no
    /// type the graph holds binds no member, and any other binds by the member's name alone, where one of the caller's
    /// own file, or of another type of its first name, answers only if a type above one of the union's types owns it or
    /// one of them is an alias.
    ///
    /// Each name a union spells is the type the file that writes it declares or imports by that name, through the
    /// re-exports of the imported file, and an alias is the types its [value types](crate::Symbol::value_types) name.
    /// Else it is one of the name, which binds at `kartta_graph::confidence::UNIQUE` at most. Under
    /// [`ValueUses::Imported`] a name a call writes as a class's ([`NamedMemberCalls::OnWrittenClasses`]), the owner a
    /// chain of calls starts at and the type each call of it returns are read the same way, and a chain that a function
    /// found at a lower confidence starts binds at that confidence at most.
    ///
    /// A value type can spell a union too, after its `?` where a `Promise` holds the value. A chain that ends there
    /// binds as a receiver of that union does, its names read in the file of the definition that returns it. A chain
    /// goes on past it only where it names one type and no `?`.
    ///
    /// A use's [`Receiver::Path`](crate::Receiver::Path) spells such a chain or such a union too, and can end at a
    /// field of the owner that either reaches, `T::.f`, for the type that the field or the getter `f` holds. It binds a
    /// member of the type the path reaches, and nothing where it reaches none.
    ///
    /// A receiver that starts with `..` spells a value whose type the calling file shows to lie outside the tree,
    /// `..Vec` with the type's name, or `..` alone where the file spells none. A path that starts at a type,
    /// `Request::builder()::method()`, spells such a value too where the graph holds no type of the start's last name
    /// that the file's package reaches, unless it ends in a `|` with no value after it, `Slab::get()|`, which says that
    /// one of its calls may hand back a type of the tree.
    ReturnPaths,
    /// As [`Receivers::Owners`], where a receiver can also spell a property the extraction cannot read from its file,
    /// `->name`. The graph walks up from the caller's class to the nearest type that declares a field of the name,
    /// a type's traits before the class it extends. Where the caller's class can read that field, its
    /// [value type](crate::Symbol::value_types) is the call's receiver. A field with no value type, one private to a
    /// type above the caller's class, and a name no type declares leave the empty receiver. Where [`MemberScopes`] says
    /// that the caller's class has an instance in scope of the class around it, the graph then looks from that class.
    ///
    /// A receiver can also spell a path of calls as under [`Receivers::ReturnPaths`], with no `?` and no union,
    /// `\App\Box::red()::next()`, which can start from a field read as above, `->box::red()`. A value type `static`
    /// gives the owner that the step is called on, and a bare start that binds only as a guess reaches no type.
    ///
    /// A language may spell two receivers more, as Kotlin does.
    ///
    /// `.fx.model.`, between two `.`, names the package `fx.model`. The receiver does not count as an argument. The
    /// call binds only a function at the top level of that package.
    ///
    /// `.fx.Media::`, which ends in `::`, names the class `fx.Media` itself and not a value of it. A call on it binds
    /// an extension of the companion object of the class before one of the class. A language under
    /// [`NamedMemberCalls::OnWrittenClasses`] ends such a receiver in the text that variant names instead, and one that
    /// sets [`Conventions::class_member_separator`] in that separator. A language that does not tell the class from its
    /// values writes the class alone.
    InheritedFields,
    /// As [`Receivers::Owners`], where a bare call can also spell the named bodies a library pastes into the scope
    /// around it, which the extraction cannot read from its file: `+` and the bodies' names one a line, nearest first.
    /// A line of `@` and a filter stands for every body some file's top level pastes in by that filter, which a file
    /// records as a use of the body's name, and one of the body's name, `@` and the filter per filter.
    /// The call binds the definition of its name whose [value type](crate::Symbol::value_types) is the first such body
    /// that holds one, nearest the caller where several files define it, even one local to its file; a name no body
    /// holds binds as a call with no receiver. A file's top level records such a read as a use of the line, `#` and the
    /// call's name, per line.
    PastedBodies,
    /// As [`Receivers::Owners`], where the language sets no [`Conventions::scope_separator`] and a receiver can still
    /// spell a chain of fields as C++'s does, `.inner` or `Material.textures[]`: the HLSL of the `dshl` family,
    /// whose DSHL owners are joined with `.`, which a separator would read as scopes. The graph binds a member of the
    /// owner that the [value type](crate::Symbol::value_types) of the chain's last field names, each field found in the
    /// owner the one before it reached. A callee or a parent that starts with C++'s `::` is written from the root, and
    /// a bare callee so written binds only a definition that no namespace and no type holds.
    FieldChains,
    /// As [`Receivers::Owners`], where a receiver can also spell what a call returned and the name that holds it,
    /// `mod.C()|c` for `c` after `c = mod.C()`, in a language that constructs a class by calling it. The graph binds
    /// the call before the `()` as the file's own calls of it bind, or takes the definition of the caller's file whose
    /// [`SymbolId`](crate::SymbolId) is `n` for a `{n}` there. Where that is a class, bound by the file or its imports
    /// or as the one callable of its name, the call binds the member the class holds, else the one the nearest class
    /// above it does, or nothing. Any other such receiver reads as the name after the `|`. So does one whose member
    /// neither the class nor one above it holds where the instance may still hold it: one of them holds a member of the
    /// name given here, which can return an instance of another class, names a parent its file sees as something else
    /// than a class, or goes by the name of another class that holds the member. A receiver with no call before the
    /// `()`, `()|c`, holds an unknown value that hides what the imports of the file bind the name to.
    ReturnedInstances(&'static str),
}

impl Receivers {
    /// The two values a range yields over the container that a [`Receivers::TypePaths`] path spells, each empty where
    /// the path names none, or `None` for a path of no container.
    ///
    /// # Examples
    ///
    /// ```
    /// use kartta_lang::Receivers;
    ///
    /// assert_eq!(Receivers::yielded("[]Item"), Some(("", "Item")));
    /// assert_eq!(Receivers::yielded("[Key]Item"), Some(("Key", "Item")));
    /// assert_eq!(Receivers::yielded("[[]Key]Item"), Some(("[]Key", "Item")));
    /// assert_eq!(Receivers::yielded("Items"), None);
    /// ```
    #[must_use]
    pub fn yielded(path: &str) -> Option<(&str, &str)> {
        let held = path.strip_prefix('[')?;
        let mut open = 0_usize;
        for (at, bracket) in held.match_indices(['[', ']']) {
            match (bracket, open) {
                ("[", _) => open += 1,
                (_, 0) => return Some((&held[..at], &held[at + 1..])),
                _ => open -= 1,
            }
        }
        None
    }
}

/// What a receiver written as a bare name, of letters, digits and `_`, names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum BareReceivers {
    /// A value, a module or a type alike, so a bare name that no type the graph holds is named can still hold a value
    /// of one.
    #[default]
    Any,
    /// A module where exactly one other file declares a module of that name, as daslang's `mod::f()` qualifies a call,
    /// whether or not the caller's file requires the module: the call binds that module's definition of the name or
    /// nothing. A call not marked [`CallRef::calls_a_method`](crate::CallRef) through a name no symbol holds names a
    /// module outside the graph and binds nothing. Any other bare name reads as under [`BareReceivers::Any`].
    Modules,
    /// A class, as a PHP static call writes `Mockery::mock()` while a value is written `$mock`, except for the scope
    /// keywords listed, `self`, `static` and `parent`, compared without case. A call on any other bare name that no
    /// type the graph holds is named calls a member of a class outside the graph and binds nothing, as does a receiver
    /// written from the root that names no type. A receiver the graph has a type of reads the class the caller's file
    /// holds or includes, else the one of the caller's scope, ahead of a namesake farther off.
    Classes(&'static [&'static str]),
    /// A value, but for a name that starts in upper case, which names a constant: a class, a module or a value bound
    /// once, as Ruby writes them. A call through a receiver whose last segment is such a name, and of which the graph
    /// holds neither a type nor a value, as `Hash.new` where the tree defines no `Hash`, calls code outside the graph:
    /// once no member of that owner binds it, it binds nothing.
    Constants,
}

/// What a member call, `x.f()`, can call besides a member.
///
/// A free function is a definition with no owner. Beyond the caller's directory and the one above it, where only the
/// one callable of the name outside vendored code is left to guess at, a member call takes a member alone under each,
/// so a lone free `trim` elsewhere in the tree is not guessed for `line.trim()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum MemberCalls {
    /// A free function the caller's file sees, the one definition of its name, or one in the caller's directory or the
    /// one above it, where no member of the name is a candidate: what a value holds can be read as free, an object's
    /// property, a table's slot, a module that a name holds or a path a call spells.
    #[default]
    NearbyFreeFunctions,
    /// As [`MemberCalls::NearbyFreeFunctions`], but a receiver that names a type the caller's file holds or includes
    /// takes a member alone, unless that file is generated, whose names say nothing of a type.
    NearbyFreeFunctionsUnlessTyped,
    /// Nothing: a Go member call calls a method or a field of its value and reaches a package's function only through
    /// the import of the package, which binds before any tier that takes a member, and a PHP one looks its method up in
    /// the class of its value or the class it names. Yet a function of the name, one local to a body included, counts
    /// against the one callable of the name, so the call binds no lone member by its name alone beside it.
    Members,
    /// As [`MemberCalls::Members`], and where no member of the value's type answers the call, a function the type is
    /// extended by: one whose first entry of [`Symbol::parents`](crate::Symbol::parents) names the type it extends,
    /// as a Kotlin extension function's does, and that the caller's file sees, the nearest first; only in a file
    /// [`ExtensionCallers`] names.
    MembersOrExtensions(ExtensionCallers),
    /// As [`MemberCalls::MembersOrExtensions`], where a method whose first parent names the type it extends, as a C#
    /// extension method's does, is one too, a receiver names its value's type as the file writes it, by its last name,
    /// and a call on a value the extraction cannot type, the empty receiver, takes no extension: a C# extension method
    /// is found through the type of the value it is called on, which a namesake instance method of that type outside
    /// the graph answers first.
    MembersOrTypedExtensions(ExtensionCallers),
    /// A free function only through a receiver that names a module, a name whose last segment starts in lower case, as
    /// the receiver of a Rust path call `walk::run()` does, and then as [`MemberCalls::NearbyFreeFunctions`] takes one,
    /// but for the caller's own file, where it takes only the item whose qualified name ends with the receiver,
    /// `walk::run` of an inline `mod walk`; such a call takes a member only where the receiver names its owner. A call
    /// on a value, the empty receiver or one of [`Conventions::own_type_receivers`], and one through a type, a
    /// receiver written capitalised as `Poll::Ready(x)` is or as the owner a call on `self` records, take a member
    /// alone. A call through a capitalised receiver of which the graph holds neither a type nor a value of its last
    /// segment's name, `Vec::new()` or `tempfile::NamedTempFile::new()`, calls code outside the graph: once no member
    /// of that owner binds it, it binds nothing. A call on a value from outside the graph, as
    /// [`Receivers::ReturnPaths`] spells one, takes a member of an interface, or one an implementation gives a type
    /// whose name no type in reach bears or, in the caller's file, the receiver spells, and no other. A call on the
    /// type a path of calls returns, where the graph does not hold it, takes a member of that type alone. A member read
    /// through a type and not called, `Config::load` passed as a value, that the file does not declare binds the member
    /// of the type the file imports, or where the file does not show the type, the one member the graph holds under
    /// that owner.
    ModulePaths,
}

/// Whether a function can call itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Recursion {
    /// It can: a call binds the function it is made from where a tier finds it.
    #[default]
    Allowed,
    /// It cannot, as HLSL rejects a recursive call: a member call that its name alone would bind to the function it is
    /// made from binds nothing, since its operand is of a type the graph does not hold, whose method it calls.
    Rejected,
}

/// Whether a member call on a value, `x.f()` with an `x` that names no owner, guesses the callable of its name nearest
/// the caller once nothing the caller's file sees binds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum CallsOnValues {
    /// The callable in the caller's directory or the one above it, then the one outside vendored code.
    #[default]
    NearestGuessed,
    /// None near the caller, where such a value's type is most often declared far from it, as a C++ operand's
    /// container, smart pointer or library type is, so the nearest namesake is most often not what the value holds.
    /// The one callable of the name still binds. The caller's own file and includes do not bind the caller itself
    /// where a callable of another qualified name answers the call, as a member forwarding to its namesake on another
    /// object writes it, and what binds past them binds as a guess.
    NoNearestGuess,
    /// As [`CallsOnValues::NearestGuessed`], and the definition of the name in the caller's own file binds as likely
    /// rather than as certain, since a value whose type the extraction cannot name often holds another one. The
    /// function the call is made from and a member of its owner bind as a guess: a call on the instance itself names
    /// that owner, so `this.list.layout()` in `layout` most often passes on to its namesake on another object.
    GuessedInFile,
}

/// Which calls of a language bind apart from the definitions other calls of their name bind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum CallsApart {
    /// None: a call can bind a macro or anything else of its name.
    #[default]
    None,
    /// Those marked [`CallRef::binds_apart`](crate::CallRef::binds_apart): such a call binds only a macro, as Rust's
    /// `name!()` beside `name()` does, and any other call no macro.
    Marked,
    /// Those marked [`CallRef::binds_apart`](crate::CallRef::binds_apart): such a call binds no definition of its own
    /// file, as a shader call above the `#define` of its name, or past the `#undef`, means what the file includes. Any
    /// other call can bind a macro or anything else of its name.
    PastTheirFile,
}

/// What a call reaches where the tier that binds it, its caller's file or the type its receiver names, holds several
/// definitions of one qualified name and kind equal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Twins {
    /// The first of them, as an overload or a namesake copy is one definition among others.
    #[default]
    First,
    /// The one of them that the types of the call's arguments select, where
    /// [`Conventions::argument_conversions`](crate::Conventions::argument_conversions) reads them and they leave one:
    /// such overloads differ in their parameters' types, which pick the one a call runs, as C# and Java pick one.
    /// Else the first of them that takes the call's count of arguments, at the tier of a call bound through an include
    /// at most where another of them in its file takes it too. A language that sets it counts the arguments of every
    /// call, so a count of `0` passes none. A call bound to a class or a struct, a
    /// construction, reaches too the constructor the class declares that the types select, and where they select none
    /// each one that takes the call's count of arguments, at the call's tier where one does and at that of a call bound
    /// through an include at most where several do.
    Overloads,
    /// Every one of them, as each branch of a Rust `cfg` defines a name the others define too and some build compiles
    /// each: those in the bound one's file, and, where the caller's file reaches it through a file it includes, those
    /// in every file it includes; of members, the exported ones, and in one file those of a type it defines twice.
    Every,
    /// Every one of them in the other files of its package, as a Go build constraint keeps files that declare one name
    /// apart and some build selects each, unless the caller's own file holds one, the one that file is built with, and
    /// none in a file [`BuiltApart`] keeps from the caller's. A use reaches them as a call does.
    Package(BuiltApart),
}

/// Which interfaces a type implements, and which of their methods a method of its name stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Implements {
    /// Those its parents name, as a class names what it implements or extends; a method stands for every method of
    /// its name they declare.
    #[default]
    Declared,
    /// Those its parents name, and of their methods of its name a method stands for those [`SameMethod`] says it
    /// overrides, as a C++ member overrides only a virtual one of its parameters.
    Overrides(SameMethod),
    /// Those its parents name, and of their methods of its name a method stands for a class's that `class` says it
    /// overrides and, where it is [exported](crate::Symbol::exported), an interface's that `interface` says it
    /// implements, as a C# method overrides a class's method only where it is declared `override` and implements an
    /// interface's only where it is public or names that interface, by its signature and its `static` modifier. A
    /// property, a field whose accessors [`Conventions::accessor_words`] names, stands for a parent's property as a
    /// method does for a method, and a use that binds the parent's runs the accessor its access picks of each that
    /// does.
    ClassOrInterface {
        /// Whether the method overrides a method of a class.
        class: SameMethod,
        /// Whether two methods of one name write their parameters alike, which tells that they have one signature where
        /// `class` and `interface` may read two as one. A method that overrides one a class declares anew overrides
        /// none above that class, where the three are written alike.
        alike: SameMethod,
        /// Whether the method implements a method of an interface.
        interface: ImplementsMember,
        /// Whether the method names the interface whose method it implements, so its bare name does not reach it.
        explicit: ExplicitMember,
    },
    /// The traits and interfaces its parents name, as a Rust impl names a trait: a type of another kind that a parent
    /// reaches is a namesake of the trait.
    Traits,
    /// Every interface whose methods its package gives it, each of the same name and of the type [`SameMethod`] reads
    /// alike, with no declaration that it does, as a Go type implements an interface by its method set.
    MethodSets(SameMethod),
}

/// The calls that name the member that runs, so that no method overriding the one such a call binds runs in its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum NamedMemberCalls {
    /// A member call on one of [`Conventions::base_receivers`], as PHP's `parent::f()`, Quirrel's `base.f()` and
    /// daslang's `super.f()` are, and no other call.
    #[default]
    BaseReceivers,
    /// As [`NamedMemberCalls::BaseReceivers`], and a call whose callee is written qualified at
    /// [`Conventions::scope_separator`], as C++'s `Base::f()` and `p->Base::f()` are.
    Qualified,
    /// As [`NamedMemberCalls::BaseReceivers`], and a member call on a receiver that is the name of the class of the
    /// method it binds or of a class below it, as Python's `Base.f(self)` and Quirrel's `Base.f()` are. A language
    /// whose extraction writes a value's type as its receiver as written states no such calls. Under
    /// [`BareReceivers::Classes`], of the members that classes of one name hold, such a call binds the one of the class
    /// its receiver names in the caller's scope, else the nearest.
    OnClasses,
    /// As [`NamedMemberCalls::OnClasses`], for a call whose receiver ends in this text alone, and the class is the one
    /// the receiver names in the caller's scope. The extraction writes the text after a receiver that the source may
    /// write as a class, PHP's `self::` and `Base::` and JavaScript's `Base.`, and leaves it out after the type of a
    /// value, which the graph otherwise reads as the same name. Under [`Conventions::class_member_separator`], a
    /// receiver that is the class of the method that makes the call may be that method's `self` or the class of it,
    /// which can be a class below, so the call names no member.
    OnWrittenClasses(&'static str),
}

/// Which classes a value of the type a call's receiver names may be an instance of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum DeclaredTypes {
    /// A value of a class or a struct is an instance of that class or of a class below it, and a value of an interface
    /// may be one of any class, as a TypeScript interface admits every class that has its members.
    #[default]
    Classes,
    /// As [`DeclaredTypes::Classes`], and a value of an interface is an instance of a class that its parents, read as
    /// [`Implements::Declared`] reads them, make that interface or a type below it, as Java and Kotlin relate types
    /// only by the supertypes each declaration names. A receiver may write the arguments of its generic type after the
    /// type, `.fx.Box<Boolean>`, and a value of it is then no instance of a class that [`TypeArguments`] rules out
    /// from the types that name the generic type among their parents.
    Nominal(TypeArguments),
}

/// Says whether a class can be no instance of a generic type with the arguments a receiver writes for it.
///
/// It reads the [signature](crate::Symbol::signature) of the generic type, those of the types at or above the class
/// which name the generic type among their parents, and the arguments the receiver writes after the generic type, and
/// may ask [`IsBelow`] how two types the arguments name relate.
#[derive(Debug, Clone, Copy)]
pub struct TypeArguments(pub fn(&str, &mut dyn Iterator<Item = &str>, &str, &IsBelow<'_>) -> bool);

/// The types of a language's standard library that the graph holds no declaration of, as
/// [`Conventions::library_types`] names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct LibraryTypes {
    /// The type every value converts to and every type inherits the methods of, C#'s `Object`; its methods count where
    /// [`Self::types`] lists it.
    pub top: &'static str,
    /// Each type, in ascending order of [`LibraryType::name`].
    pub types: &'static [LibraryType],
    /// The library's type that every type of a kind derives from with no declaration that says so, C#'s `ValueType` of
    /// a struct.
    pub implied: &'static [(SymbolKind, &'static str)],
    /// The library's types that no declaration names as its base, C#'s `Array`.
    pub never_a_base: &'static [&'static str],
}

/// A type of a language's standard library: the types it inherits the methods of, the other types a value of it
/// converts to, and its methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct LibraryType {
    /// The name a receiver names the type by: its last name, with its count of type parameters after a backtick where
    /// it declares some, `` List`1 ``.
    pub name: &'static str,
    /// The types whose methods it inherits: a class's base class, an interface's base interfaces, by their names.
    pub inherits: &'static [&'static str],
    /// The other types a value of it converts to by a conversion an extension method's receiver takes: the interfaces a
    /// class or a struct implements, and the conversions the language gives the type.
    pub converts_to: &'static [&'static str],
    /// The methods it declares, static ones included, in ascending order of name: each overload's name and the fewest
    /// and the most arguments it takes, not counting the value it is called on, `u8::MAX` for any number, one entry
    /// for overloads of the same counts.
    pub methods: &'static [(&'static str, u8, u8)],
}

impl LibraryTypes {
    /// The library of the top type `top` and the types `types`, in ascending order of their names, that implies no
    /// base.
    #[must_use]
    pub const fn new(top: &'static str, types: &'static [LibraryType]) -> Self {
        Self {
            top,
            types,
            implied: &[],
            never_a_base: &[],
        }
    }

    /// The library, with the types that every type of a kind derives from.
    #[must_use]
    pub const fn with_implied(mut self, implied: &'static [(SymbolKind, &'static str)]) -> Self {
        self.implied = implied;
        self
    }

    /// The library, with the types that no declaration names as its base.
    #[must_use]
    pub const fn with_never_a_base(mut self, never_a_base: &'static [&'static str]) -> Self {
        self.never_a_base = never_a_base;
        self
    }

    /// The type named `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&'static LibraryType> {
        let types = self.types;
        types
            .binary_search_by(|ty| ty.name.cmp(name))
            .ok()
            .map(|at| &types[at])
    }
}

impl LibraryType {
    /// The type `name`, which inherits the methods of `inherits`, converts to `converts_to` and declares `methods`,
    /// each as its field writes it.
    #[must_use]
    pub const fn new(
        name: &'static str,
        inherits: &'static [&'static str],
        converts_to: &'static [&'static str],
        methods: &'static [(&'static str, u8, u8)],
    ) -> Self {
        Self {
            name,
            inherits,
            converts_to,
            methods,
        }
    }
}

/// Says whether the type one name names is the type another names or a type below it.
///
/// A type is below another as the parents read for implementors reach it. The answer is `Some(true)` where it is,
/// `Some(false)` where each name names one type the graph holds and it is not, and `None` where a name names no such
/// type or several.
pub type IsBelow<'a> = dyn Fn(&str, &str) -> Option<bool> + 'a;

impl PartialEq for TypeArguments {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.0, other.0)
    }
}

impl Eq for TypeArguments {}

impl Hash for TypeArguments {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

/// Says how a language converts an argument to the type of a parameter, both as [`arguments`](crate::arguments) writes
/// them.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct ArgumentConversions {
    /// The conversion of a first type, an argument's or a parameter's, to a second. It may ask [`IsBelow`] how two
    /// types the texts name relate, of which the graph answers `None` where a conversion that one of them declares,
    /// as [`Self::converts_to`] reads its members, may take a value of the first to the second.
    pub conversion: fn(&str, &str, &IsBelow<'_>) -> Conversion,
    /// The last name of the type that a member of a type, of the [signature](crate::Symbol::signature) that follows,
    /// converts a value to with no cast, the type itself or another; `None` for a member that converts none.
    pub converts_to: fn(&str) -> Option<String>,
    /// The type of a value of a first type read for a member, a field or a property of the name and the
    /// [signature](crate::Symbol::signature) that follow, both types as [`arguments`](crate::arguments) writes one, or
    /// `None` where the signature does not tell.
    pub member_type: fn(&str, &str, &str) -> Option<String>,
    /// Whether the language prefers a parameter of a first type to one of a second for an argument that converts to
    /// both, where neither type converts to the other, as C# prefers a signed integer to an unsigned one.
    pub is_preferred: fn(&str, &str) -> bool,
}

impl ArgumentConversions {
    /// The conversions `conversion` tells, those that a type's member declares as `converts_to` reads it, the type
    /// `member_type` reads of a member, and the choice of `is_preferred` between two types.
    #[must_use]
    pub const fn new(
        conversion: fn(&str, &str, &IsBelow<'_>) -> Conversion,
        converts_to: fn(&str) -> Option<String>,
        member_type: fn(&str, &str, &str) -> Option<String>,
        is_preferred: fn(&str, &str) -> bool,
    ) -> Self {
        Self {
            conversion,
            converts_to,
            member_type,
            is_preferred,
        }
    }
}

impl PartialEq for ArgumentConversions {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.conversion, other.conversion)
            && std::ptr::fn_addr_eq(self.converts_to, other.converts_to)
            && std::ptr::fn_addr_eq(self.member_type, other.member_type)
            && std::ptr::fn_addr_eq(self.is_preferred, other.is_preferred)
    }
}

impl Eq for ArgumentConversions {}

impl Hash for ArgumentConversions {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.conversion.hash(state);
        self.converts_to.hash(state);
        self.member_type.hash(state);
        self.is_preferred.hash(state);
    }
}

/// Says from a file's path whether a member call it writes can call an extension function.
///
/// A Kotlin file's can, and a Java file's of the same family cannot, Java calling one only through the class its file
/// compiles to.
#[derive(Debug, Clone, Copy)]
pub struct ExtensionCallers(pub fn(&str) -> bool);

impl PartialEq for ExtensionCallers {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.0, other.0)
    }
}

impl Eq for ExtensionCallers {}

impl Hash for ExtensionCallers {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

/// Says from two [signatures](crate::Symbol::signature) whether a method stands for a parent's method of its name.
///
/// For [`Implements::MethodSets`] it says whether the two have one type, their parameters and results alike, for
/// [`Implements::Overrides`] whether the method overrides the parent's, and for [`Implements::ClassOrInterface`]
/// whether it overrides a class's or is written alike with another, two properties or two fields given to it as two
/// methods are.
#[derive(Debug, Clone, Copy)]
pub struct SameMethod(pub fn(&str, &str) -> bool);

impl PartialEq for SameMethod {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.0, other.0)
    }
}

impl Eq for SameMethod {}

impl Hash for SameMethod {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

/// Says for [`Implements::ClassOrInterface`] whether a method implements an interface's method of its name.
///
/// It reads the [signatures](crate::Symbol::signature) of the two and the [name](crate::Symbol::name) of the interface,
/// two properties or two fields given to it as two methods are.
#[derive(Debug, Clone, Copy)]
pub struct ImplementsMember(pub fn(&str, &str, &str) -> bool);

impl PartialEq for ImplementsMember {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.0, other.0)
    }
}

impl Eq for ImplementsMember {}

impl Hash for ImplementsMember {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

/// Says for [`Implements::ClassOrInterface`] from a method's [signature](crate::Symbol::signature) whether the method
/// names the interface whose method it implements, a property or a field given to it as a method is.
#[derive(Debug, Clone, Copy)]
pub struct ExplicitMember(pub fn(&str) -> bool);

impl PartialEq for ExplicitMember {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.0, other.0)
    }
}

impl Eq for ExplicitMember {}

impl Hash for ExplicitMember {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

/// Says from two files' [build constraints](crate::Extraction::build_constraint), the empty one for a file with none,
/// whether no build compiles both files. A pair it cannot tell within its bound reads as built together.
#[derive(Debug, Clone, Copy)]
pub struct BuiltApart(pub fn(&str, &str) -> bool);

impl PartialEq for BuiltApart {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.0, other.0)
    }
}

impl Eq for BuiltApart {}

impl Hash for BuiltApart {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

/// Whether a call can bind a namespace of the name it calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum NamespaceCalls {
    /// It can: a namespace is a candidate as any callable of its name is.
    #[default]
    Bound,
    /// It cannot, where a call never names a namespace, as no Rust call names a `mod`: a call binds another definition
    /// of the name or none. The namespace still counts among the definitions of its name where a call binds only the
    /// one callable of a name, as a definition the call's shape rules out does, so a function named like a namespace
    /// is not the one callable of its name.
    Unbound,
}

/// Where a language records a use of a type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum TypeUses {
    /// Nowhere code names a type as one, such as a declaration, a signature, a generic argument or an import: a type's
    /// sites are the calls that name it and, where the language records them, its reads as a value, as a Rust unit
    /// struct is read.
    Nowhere,
    /// Where some code names a type, as Python's extraction records an annotation inside a body: code can name a type
    /// where the language records no use, so a type that no use names may still be named.
    #[default]
    Partial,
    /// Wherever code names a type that is not local to a body, as Go's extraction records a use in a declaration or a
    /// composite literal and a call in a conversion: such a type that no call and no use names is named nowhere the
    /// language reads. A local type stays unjudged, because no use binds a local.
    Every,
}

/// Whether a language's extraction records which definitions the language exports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Exports {
    /// [`Symbol::exported`](crate::Symbol::exported) follows the language's rule for what code outside a definition's
    /// file or module can name.
    #[default]
    Recorded,
    /// The extraction marks a definition exported that the language keeps to its file: no answer counts what the
    /// language exports by the mark.
    Unrecorded,
}

/// Where a language records a read or a write of a field, a variable or a constant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum DataUses {
    /// Where some code reads or writes one, or nowhere: code can read or write one where the language records no use,
    /// as a Python framework reads a class's attribute by its name and a C macro's expansion a field, so such a
    /// definition that no use names may still be used.
    #[default]
    Partial,
    /// Wherever code reads or writes one that is not local to a body, as Go's extraction records a selector, a
    /// composite literal's key and a package-level name: such a definition that no use names is read and written
    /// nowhere the language reads but through a call on it, which the extraction records as a call, or by its
    /// runtime's reflection. A local stays unjudged, because no use binds a local.
    Every,
}

/// Where a call reaches a function local to a body, one of an extraction's
/// [`local_symbols`](crate::Extraction::local_symbols).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum LocalFunctions {
    /// From inside that body alone.
    #[default]
    InTheirBody,
    /// Through the values that carry it out of that body too, as a TypeScript object literal's method or a closure a
    /// body returns: a call [`CallRef::calls_a_value`](crate::CallRef::calls_a_value) marks reaches it, and so does
    /// a member call without the mark, one on a module namespace, where no free definition answers and the caller's
    /// file or what it imports declares it. Where values are call targets, any other bare call outside its body counts
    /// it among the callables of its name, though it binds it by no guess.
    CarriedByValues,
}

/// Where a bare use of a name that its own file does not declare binds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ValueUses {
    /// In the use's package, where packages are directories, or a dot-imported one, else where an import of a module's
    /// file, named or a glob, takes a bare call of the name.
    #[default]
    Declared,
    /// In the one file of those the use's file includes that exports the name outside every body and owner, else in
    /// the definition a re-export chain from them renames, else in the one included file that declares the name
    /// without exporting it: a module imports a name from the module that exports it. A use of a name that an import of
    /// its file binds to code outside the graph binds none, except under [`FreeFunctions::Imported`], where an import
    /// that names no file can name a member of a package the graph holds.
    Imported,
    /// As [`ValueUses::Imported`], else, where no file the use's file includes declares the name, in the one file of
    /// those its includes reach in turn that declares the name outside every body and owner, whatever its kind: a file
    /// and everything it includes compile as one script. A use that would bind an enum, or that two files tie on, binds
    /// the one variable of the name those files hold, its own included, where they hold one: an enum there names the
    /// ranges of the variable of its name. A use all that leaves unbound binds the one file that declares the name, of
    /// all the files that compile in a script with the use's file: those that share a file no file includes with it. Of
    /// several, the one that shares the most leading directories with the use's file, at least two, binds. A macro
    /// takes no use at any step, since its name alone does not invoke it.
    ImportedThenReached,
    /// As [`Imported`](Self::Imported), else in [`Conventions::module_seen_everywhere`], else in the one definition
    /// that the files including the use's file bind the name to that way, the file itself first, else in the one those
    /// files and every file a re-export hands the use's file to bind it to: a macro's quoted code names what the file
    /// that expands the macro reaches. Two definitions among those files bind none, and neither does a variable, a
    /// constant or an enum they bind, since quoted code reads none and a name compiled where it is written reads only a
    /// global its own file reaches. A name of [`Conventions::native_names`] stops after `Imported`.
    Expanded,
    /// In the one variable, constant or function of the name outside every owner and body that the use's own file
    /// declares, else that the files it includes declare, else, for a name few of them share, that the files those
    /// reach declare, as an include pastes the included text in place: a function named without a call is taken as a
    /// value. A type or a macro of the name binds no use, and a declaration and its definition count once.
    Included,
}

/// Which members of the files a file includes a member call of a runtime method, `obj.setValue(1)`, binds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum IncludedRuntimeMembers {
    /// Any member of the name, as the members of the caller's own file are.
    #[default]
    Any,
    /// A member whose owner the receiver spells at its last segment in any case, `settings.setValue(1)` for
    /// `Settings`, whose owner the caller's own owner is or derives from, or whose owner is an interface or a type
    /// alias, where the values such a call is made on are most often the native values a host or the runtime hands
    /// the code, so that an included class's member of the name is a namesake of the runtime's method, while an
    /// interface or a type alias, which makes no value, is included to type the values the caller holds.
    SpelledOrOwn,
    /// As [`IncludedRuntimeMembers::SpelledOrOwn`] for a runtime method's call, and for any other method call on a
    /// value, `pool.prec(1)`, as well where the member is not exported, as a type's private method is out of the
    /// including module's reach and a trait impl's member is one of the trait's namesakes, where no tier above follows
    /// the value's type. A file whose one member of the name the call turns away leaves the call unbound, as
    /// two files that offer one each do, since the member it keeps elsewhere is a namesake no likelier the callee.
    SpelledOwnOrExported,
    /// Any member of the name, and one [`IncludedRuntimeMembers::SpelledOrOwn`] turns away only as a guess, where the
    /// call names a runtime method, or a name that a callable of another qualified name has too: `rows.append(1)` binds
    /// the `Shelf.append` of an imported module as a guess, since the name does not tell the class from the runtime's
    /// types or from the other classes that declare it. An overload, or the stub of a source file, has the same
    /// qualified name and shares nothing. A function outside every owner is such a guess for a call of a shared name
    /// too, `value.helper()`, unless an import binds the receiver's name, as a module's, or the receiver is empty, as
    /// for a dotted module's path. Where the caller's own owner declares the name and the receiver is of its type, its
    /// member binds in place of the guess.
    SpelledOwnOrGuessed,
}

/// What an owner that no type of its name declares is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum UntypedOwners {
    /// A type the graph does not hold, which a member call reaches on any value of it.
    #[default]
    Types,
    /// One value, a table a module binds, which a member call reaches through a receiver that spells it, `t.f()` for
    /// the table `t`, or from a member of it. Where members of several owners in one scope answer a member call on any
    /// other value, `events.f()`, the members of such owners drop out, so the member of the class the value holds binds
    /// past the table's namesake; a member that no other owner ties still binds.
    Tables,
}

/// What a member use on a value of a type the language cannot name binds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum UntypedMembers {
    /// The one field of the name its own file declares outside other bodies.
    #[default]
    FileField,
    /// That field by its name alone: as likely where no other field of the tree has the name, and as a guess where
    /// one does, which the value's type may declare instead.
    FileFieldByName,
    /// Nothing, where values are most often built from literals and inline types, so that the file's one field of the
    /// name is a namesake of the member a value holds.
    Unbound,
    /// The one field of the name its own file declares outside other bodies, else the one the files it includes
    /// declare, else, for a name few fields share, the one the files those reach declare, as an include pastes the
    /// included text in place.
    IncludedField,
}

/// When a bare call inside a member reaches the members of that member's own owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum OwnMembers {
    /// Before a free symbol of the name, as C++ name lookup does inside a member function: the caller's own class is
    /// searched first.
    First,
    /// Only when no free symbol of the name exists, as in a class method whose body is wrapped in `with(self)`.
    #[default]
    Fallback,
    /// Never: a member is reached only through a receiver, `s.len()` or `self.load()`, and a bare name reaches a
    /// package- or module-level symbol.
    Unreached,
}

/// How a bare call reaches the members of the types the caller's owner derives from, as the `parents` of its type
/// name them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum InheritedMembers {
    /// A bare call reaches no inherited member.
    #[default]
    Unreached,
    /// The `parents` of a type also name types its member lookup does not search, as a Ruby `extend` does, so an
    /// inherited member is one candidate among those of its name.
    Admitted,
    /// The `parents` of a type are the bases its member lookup searches, as C++ class-scope lookup does, so an
    /// inherited member a base certainly declares is taken when the caller's owner declares none of the name, and
    /// when the class a call's receiver names declares none of it.
    Found,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_returns_the_const_default() {
        assert_eq!(Conventions::default(), Conventions::DEFAULT);
    }
}
