use std::sync::Arc;

use crate::symbol::{Symbol, SymbolFlags, SymbolId};

/// What a language extracts from one file's bytes alone, before the file's path and the repository are applied.
///
/// It is a function of the language's code and the bytes and of nothing else — no path, no other file, no
/// configuration — which is what lets a cache share it between every file with the same content. Whatever depends on
/// the path or the repository is recorded as a [`RawDirective`] for the [`Resolver`](crate::Resolver) to replay. A
/// symbol's flags here carry only what the bytes show, such as a generated-code banner; the resolver adds what the
/// path shows, such as a test file's name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct RawExtraction {
    /// The definitions in the file, in the order the language found them.
    pub symbols: Vec<Symbol>,
    /// Identities of callables the language can establish without guessing; empty for a language that keeps none.
    pub callables: Vec<Callable>,
    /// In-class declarations folded into out-of-line definitions in the same file; empty for a language that folds
    /// none.
    pub folded_declarations: Vec<FoldedDeclaration>,
    /// The calls in the file, unresolved, except those in `local_calls`.
    pub calls: Vec<CallRef>,
    /// Calls the language's own scoping binds to a symbol of the file: one in `local_symbols`, their own caller, or the
    /// macro in force where the call stands.
    pub local_calls: Vec<LocalCall>,
    /// Uses of a name outside a call, unresolved; empty for a language that records none.
    pub uses: Vec<UseRef>,
    /// The symbols declared inside a body, local to it; see [`Extraction::local_symbols`].
    pub local_symbols: Vec<SymbolId>,
    /// What holds the symbols whose lines do not say it; see [`Extraction::held_symbols`].
    pub held_symbols: Vec<HeldSymbol>,
    /// Re-exports, their specifiers as written; empty for a language without them.
    pub re_exports: Vec<RawReExport>,
    /// The package or module the file declares itself part of; `None` for a language without one.
    pub package: Option<String>,
    /// Compile-time implements assertions the file states.
    pub assertions: Vec<ImplementsAssertion>,
    /// The blanket impls the file states; empty for a language without them.
    pub blanket_impls: Vec<BlanketImpl>,
    /// The impls the file states for a type no symbol stands for; empty for a language without them.
    pub outside_type_impls: Vec<OutsideTypeImpl>,
    /// The registrations the file states; empty for a language without them.
    pub registrations: Vec<Registration>,
    /// The file's imports and includes, in source order, for the resolver to replay, and whatever else of the file only
    /// its resolver reads.
    pub directives: Vec<RawDirective>,
    /// Symbols that become entry points when the file's path qualifies them, such as a `main` at a crate root.
    pub entry_candidates: Vec<SymbolId>,
}

impl RawExtraction {
    /// Adds `symbol` to [`symbols`](Self::symbols) and returns its id, its position there.
    pub fn push_symbol(&mut self, symbol: Symbol) -> SymbolId {
        let id = SymbolId(u32::try_from(self.symbols.len()).unwrap_or(u32::MAX));
        self.symbols.push(symbol);
        id
    }

    /// The [`Extraction`] of the file at `path`, holding everything this one holds but the directives, which come
    /// back beside it for the resolver to replay, and the entry candidates, which only the resolver can judge.
    ///
    /// The records move rather than copy; only the re-exports are rebuilt, to make room for the file each names, so a
    /// file with none costs no allocation here.
    #[must_use]
    pub fn into_extraction(self, path: &str) -> (Extraction, Vec<RawDirective>) {
        let Self {
            symbols,
            callables,
            folded_declarations,
            calls,
            local_calls,
            uses,
            local_symbols,
            held_symbols,
            re_exports,
            package,
            assertions,
            blanket_impls,
            outside_type_impls,
            registrations,
            directives,
            entry_candidates: _,
        } = self;

        let extraction = Extraction {
            file: path.to_owned(),
            symbols,
            callables,
            folded_declarations,
            calls,
            local_calls,
            uses,
            local_symbols,
            held_symbols,
            re_exports: re_exports.into_iter().map(ReExport::from).collect(),
            package,
            assertions,
            blanket_impls,
            outside_type_impls,
            registrations,
            ..Extraction::default()
        };
        (extraction, directives)
    }
}

/// One import or include as the file wrote it, for the resolver to replay against the path and the repository, or
/// another fact of the file that only its resolver reads, as Go's build constraint.
///
/// Only the language that recorded it reads it: `form` tells its resolver which shape of directive it is, `spec` is
/// the specifier with its delimiters stripped, and `names` the companion strings the form carries, such as an alias.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct RawDirective {
    /// Which of its language's directive shapes this is.
    pub form: u32,
    /// The specifier, as the resolver wants it.
    pub spec: String,
    /// The strings that come with the form.
    pub names: Vec<String>,
    /// The one-based line of the directive; 1 for a fact of the whole file, which several lines may state.
    pub line: u32,
}

impl RawDirective {
    /// A directive with no companion names.
    #[inline]
    #[must_use]
    pub const fn new(form: u32, spec: String, line: u32) -> Self {
        Self {
            form,
            spec,
            names: Vec::new(),
            line,
        }
    }
}

/// Everything a language found in one file, resolved against the file's path and the repository: what the graph
/// merges.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Extraction {
    /// The file's root-relative, forward-slash path.
    pub file: String,
    /// The definitions in the file, flags complete.
    pub symbols: Vec<Symbol>,
    /// Identities of callables. A declaration joins only the one definition with the same key whose file includes the
    /// declaration's file, directly or not, or, where includes are transitive, that the declaration's file includes;
    /// a file's includes start with itself.
    pub callables: Vec<Callable>,
    /// In-class declarations folded into out-of-line definitions in the file.
    pub folded_declarations: Vec<FoldedDeclaration>,
    /// The calls in the file, unresolved, except those in `local_calls`.
    pub calls: Vec<CallRef>,
    /// Calls the language's own scoping binds to a symbol of the file: one in `local_symbols`, their own caller, or the
    /// macro in force where the call stands.
    pub local_calls: Vec<LocalCall>,
    /// Uses of a name outside a call, unresolved.
    pub uses: Vec<UseRef>,
    /// The symbols declared inside a function, method or function-literal body, each local to that body, and those a
    /// language reads as local to the code around them, as a TypeScript object literal's method.
    ///
    /// No use binds a local, and a call in `calls` binds one only from inside its holder, the declaration whose
    /// body declares it. The holder is the nearest symbol before the local in `symbols` that this list does not name:
    /// it must be the caller of the calls in the body, or the holder of that caller where this list names the caller
    /// too. A local with no such symbol before it is its own holder, and no call of another symbol binds it.
    pub local_symbols: Vec<SymbolId>,
    /// What holds each symbol without an owner that the lines of the file do not place, in the order of the symbols:
    /// one that starts on the first or the last line of the function around it, and one that a function or a block
    /// without a name holds and no definition does. Empty for a language that gives no [`Symbol::bytes`]. No call and
    /// no use binds by it, unlike `local_symbols`.
    pub held_symbols: Vec<HeldSymbol>,
    /// The files this file includes, resolved.
    pub includes: Vec<IncludeRef>,
    /// Re-exports, their specifiers as written.
    pub re_exports: Vec<ReExport>,
    /// Module dependencies that name no file of the repository, kept as written.
    pub imports: Vec<ImportRef>,
    /// The names under which the file refers to the modules it imports, and where those modules are.
    pub bindings: Vec<ImportBinding>,
    /// The package or module the file declares itself part of, or that its resolver places it in, as a Cargo package
    /// holds its files. Of the owners of one name that a call's receiver names, one the caller's package declares
    /// binds before any outside the caller's directory, where a package is not a directory.
    pub package: Option<String>,
    /// The packages the file's package is built with, one per line, each as [`package`](Self::package) names it, where
    /// the resolver reads them, as Cargo manifests list a package's dependencies and theirs. Where they are read, a
    /// call binds a definition of another package by its name alone only where that package is among them and the
    /// definition is no test code; what an import or a path names binds wherever it lies. The files of one package
    /// share one list, so it is joined once per package.
    pub dependencies: Option<Arc<str>>,
    /// Compile-time implements assertions the file states.
    pub assertions: Vec<ImplementsAssertion>,
    /// The blanket impls the file states, each trait read as an assertion's interface is.
    pub blanket_impls: Vec<BlanketImpl>,
    /// The impls the file states for a type no symbol stands for, each trait read as an assertion's interface is.
    pub outside_type_impls: Vec<OutsideTypeImpl>,
    /// The registrations the file states.
    pub registrations: Vec<Registration>,
    /// Files of `includes` that this file pulls in as test-only modules. A file is test code, with every symbol in
    /// it, when every file that includes it lists it here or is such a file itself; one that a production file
    /// includes is not. Under [`IncludeReach::Transitive`](crate::IncludeReach) it must also include a test file
    /// itself, and the source of the same stem beside it, which nothing includes, does not count against it and is
    /// test code with it.
    pub test_includes: Vec<String>,
    /// What keeps the file from some builds, in the form the language's [`BuiltApart`](crate::BuiltApart) reads; `None`
    /// where nothing does.
    pub build_constraint: Option<String>,
    /// Whether code in another file reaches the file's top-level definitions only through what the file exports, as an
    /// ECMAScript module holds the rest in an environment of its own; `false` where files share their top-level names,
    /// as scripts share the global one, and for a language that marks no exports.
    pub exports_only: bool,
    /// The names of the language's library namespace that the file makes usable without that namespace, in the order
    /// the file writes them; empty for a language with no library namespace.
    pub library_uses: Vec<LibraryUse>,
}

impl Extraction {
    /// Adds `flags` to the flags of every symbol, as a resolver does with what the file's path shows.
    pub fn flag_symbols(&mut self, flags: SymbolFlags) {
        if flags == SymbolFlags::empty() {
            return;
        }
        for symbol in &mut self.symbols {
            symbol.flags = symbol.flags.union(flags);
        }
    }
}

/// What holds a symbol where the lines of its file do not say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct HeldSymbol {
    /// The symbol.
    pub symbol: SymbolId,
    /// The innermost function or method around it, or `None` where only functions or blocks without a name are.
    pub holder: Option<SymbolId>,
}

impl HeldSymbol {
    /// The record that `holder` holds `symbol`.
    #[must_use]
    pub const fn new(symbol: SymbolId, holder: Option<SymbolId>) -> Self {
        Self { symbol, holder }
    }
}

/// A call, unresolved.
///
/// Build one with [`CallRef::new`] and set the fields that apply. The type is `#[non_exhaustive]`, as every record of
/// this module except [`FoldedDeclaration`] is, so it gains fields without breaking a language.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a mark of how the call is written, read on its own by the tiers that care, and a call \
              carries any set of them"
)]
pub struct CallRef {
    /// The symbol whose body makes the call, or [`FILE_SCOPE`](crate::FILE_SCOPE) at file scope.
    pub site_of: SymbolId,
    /// The called name as written, or the full name the file gives it where the language's
    /// [`FreeFunctions`](crate::FreeFunctions) reads one.
    pub callee: String,
    /// The type of the receiver of a member call, where the language and the call's form name one, spelled as the
    /// language's [`Receivers`](crate::Receivers) convention says. Empty for a member call on an expression the
    /// language cannot name, which is still not a bare call; `None` for a bare call. A receiver written as a class ends
    /// in the text [`NamedMemberCalls::OnWrittenClasses`](crate::NamedMemberCalls) or the convention names, where one
    /// does.
    pub receiver: Option<String>,
    /// The one-based line that writes the callee's name, so each call of a chain across several lines has its own,
    /// or the line the call starts on where it writes no name of its callee, as Kotlin's `this(1)`.
    pub line: u32,
    /// Whether the call binds apart from the definitions other calls of its name bind. Under
    /// [`CallsApart::Marked`](crate::CallsApart::Marked), it binds only a macro, which in a language with no macro
    /// leaves a site that binds no definition: Rust marks `name!()`, written beside `name()`, and TypeScript a bare
    /// call of a parameter. Under [`CallsApart::PastTheirFile`](crate::CallsApart::PastTheirFile), it binds no
    /// definition of its own file: HLSL marks a call of a macro's name where no definition of its file is in force.
    /// False for every other call.
    pub binds_apart: bool,
    /// Whether the call is written as a member call where the language reads a member alone through that form, as
    /// Rust's `x.f()` and C++'s `x.f()` and `p->f()` are: such a call binds no variable, constant, type or constructor.
    /// False where a member call can call what a module or a table holds, a class among it, as Python's `models.User()`
    /// does.
    pub calls_a_method: bool,
    /// Whether the call calls a value rather than a declaration a scope finds: a bare call whose name is bound, where
    /// the call is written, to a value its scope holds, as a parameter, a name a pattern binds or a named function
    /// expression's own name, and a member call whose receiver is no module namespace, which names what its module
    /// exports. Under [`LocalFunctions::CarriedByValues`](crate::LocalFunctions::CarriedByValues), such a call may
    /// reach a function a body declares, and a member call without the mark reaches one only of the caller's file or of
    /// what it imports, where no free definition answers it. False for every other call, and for every call of a
    /// language of another [`LocalFunctions`](crate::LocalFunctions).
    pub calls_a_value: bool,
    /// Whether the call is a message send, whose method the receiver's class alone answers for when it runs, as
    /// Objective-C's `[widget draw]` and `[self draw]`, or a call that a property's dot syntax on `self` or on a name
    /// declared as a pointer to a class makes, `self.title` among them: the call binds only a definition whose
    /// signature opens as an Objective-C method's or property's does, with `-`, `+` or `@property`, and a member it
    /// binds by its name alone is a guess where the receiver does not spell its owner and names a class that neither
    /// is nor derives from that owner, or names no class and the member is the caller's own class's. False for every
    /// other call.
    pub sends_a_message: bool,
    /// Whether the call is the construction that an object declared with no initializer runs, C++'s `Widget w;`: a
    /// call on such an object names its class, so the call constructs no class that narrows the overrides its caller
    /// reaches through a parent. False for every other call.
    pub initializes_by_default: bool,
    /// Whether a container makes the call in the caller's stead, as a dependency-injection container constructs the
    /// class a registration names: the call passes whatever arguments the callee takes, so it reaches every
    /// constructor of the class it binds. False for every other call.
    pub made_by_a_container: bool,
    /// Whether the call is written inside a function literal, a lambda or a closure that the code of
    /// [`site_of`](Self::site_of) holds, rather than in that code itself: the call runs when the closure is called,
    /// which can be later, elsewhere or never, and not when `site_of` runs. False for every other call, and for every
    /// call of a language that marks none.
    pub in_closure: bool,
    /// Whether the call is written where a value that no definition around it shows may be in scope, as inside a
    /// function literal, an object expression or a declaration local to a body, and past a test that reads `this` as
    /// another type: under [`BareExtensions::OfReceiversInScope`](crate::BareExtensions::OfReceiversInScope), such a
    /// bare call binds an extension function of any type, and under
    /// [`MemberExtensions::OfReceiversInScope`](crate::MemberExtensions::OfReceiversInScope), such a call on a value
    /// one that any class declares. False for every other call, and for every call of a language that marks none.
    pub on_an_unseen_value: bool,
    /// The accessor whose body holds the call, where [`site_of`](Self::site_of) is a property that is one symbol with
    /// its accessors; `None` for a call outside their bodies, as one in the property's initializer, and for every call
    /// of a language that marks none, one whose accessors are symbols of their own among them.
    pub accessor: Option<Accessor>,
    /// How many arguments the call passes at least, the object of a member call among them, where the language counts
    /// them, or `0`. A call binds no definition that takes fewer ([`Symbol::most_arguments`](crate::Symbol)), and a
    /// count past `0` binds none that requires more ([`Symbol::fewest_arguments`](crate::Symbol)), so such a count
    /// holds all the arguments the call passes, up to `u8::MAX`. The graph only compares a count with a definition's,
    /// so a language in which a call of no arguments turns definitions away counts one past the written count on both
    /// sides, as DSHL does.
    pub arguments: u8,
    /// The types of the call's arguments, where the language reads them; `None` for every other call.
    ///
    /// Under [`ScalarOverloads::Exact`](crate::ScalarOverloads::Exact), the builtin arithmetic type of each argument of
    /// a bare call or of a call through the language's library namespace, and the namespaces a bare call's name is
    /// looked up in, as [`ScalarCall`](crate::scalar::ScalarCall) writes them, after a
    /// [`READ_AS_C`](crate::scalar::READ_AS_C) where the call's file reads as C, where the language reads every
    /// argument's type. Under [`Conventions::argument_conversions`](crate::Conventions::argument_conversions), the type
    /// of each argument and the type arguments the call writes, as [`Arguments`](crate::arguments::Arguments) reads
    /// them, where the language reads one of them.
    pub argument_types: Option<String>,
}

impl CallRef {
    /// A call of `callee` from `site_of` on `line`, with [`binds_apart`](Self::binds_apart),
    /// [`calls_a_method`](Self::calls_a_method), [`calls_a_value`](Self::calls_a_value),
    /// [`sends_a_message`](Self::sends_a_message), [`initializes_by_default`](Self::initializes_by_default),
    /// [`made_by_a_container`](Self::made_by_a_container), [`in_closure`](Self::in_closure) and
    /// [`on_an_unseen_value`](Self::on_an_unseen_value) false, in no [`accessor`](Self::accessor), and with
    /// [`arguments`](Self::arguments) 0. Set the fields that apply.
    #[inline]
    #[must_use]
    pub const fn new(
        site_of: SymbolId,
        callee: String,
        receiver: Option<String>,
        line: u32,
    ) -> Self {
        Self {
            site_of,
            callee,
            receiver,
            line,
            binds_apart: false,
            calls_a_method: false,
            calls_a_value: false,
            sends_a_message: false,
            initializes_by_default: false,
            made_by_a_container: false,
            in_closure: false,
            on_an_unseen_value: false,
            accessor: None,
            arguments: 0,
            argument_types: None,
        }
    }
}

/// A call the language's own scoping binds to a symbol of its file: a local one in scope, its own caller, or the macro
/// in force where it stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct LocalCall {
    /// The symbol whose body makes the call, or [`FILE_SCOPE`](crate::FILE_SCOPE) at file scope.
    pub site_of: SymbolId,
    /// The called symbol of the same file.
    pub local: SymbolId,
    /// The one-based line of the call, as [`CallRef::line`] says.
    pub line: u32,
    /// Whether the call is written inside a closure that the code of `site_of` holds, as
    /// [`CallRef::in_closure`] says.
    pub in_closure: bool,
}

impl LocalCall {
    /// A call of `local` from `site_of` on `line`, outside every closure.
    #[inline]
    #[must_use]
    pub const fn new(site_of: SymbolId, local: SymbolId, line: u32) -> Self {
        Self {
            site_of,
            local,
            line,
            in_closure: false,
        }
    }
}

/// A use of a name outside a call, unresolved: a type named as one, a read or a write of a value, a member of a
/// value taken without a call.
///
/// Its [`Receiver`] decides where the name is looked up. A bare or qualified name binds no enum variant, no local
/// symbol and no field but one a class scope holds for a [`Receiver::Bare`] and a member of the value a
/// [`Receiver::Qualifier`] names under [`Receivers::TypePaths`](crate::Receivers::TypePaths), and a language records no
/// use that a local binding of the name covers.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct UseRef {
    /// The innermost symbol declared around the use, or [`FILE_SCOPE`](crate::FILE_SCOPE) at file scope, where
    /// the use binds no edge and the graph keeps only the name it spells.
    pub site_of: SymbolId,
    /// The name as written, without what it is written on.
    pub name: String,
    /// What the name is written on.
    pub receiver: Receiver,
    /// How the use touches what the name binds.
    pub access: Access,
    /// The one-based line of the use.
    pub line: u32,
    /// Whether the use is written inside a closure that the code of [`site_of`](Self::site_of) holds, as
    /// [`CallRef::in_closure`] says of a call: the use is made when the closure is called, and not when `site_of`
    /// runs. False for every use of a language that marks none.
    pub in_closure: bool,
    /// The accessor whose body holds the use, as [`CallRef::accessor`] says of a call.
    pub accessor: Option<Accessor>,
}

impl UseRef {
    /// A read of `name`, written on `receiver`, from `site_of` on `line`, outside every closure and every accessor. Set
    /// [`access`](Self::access) for any other use.
    #[inline]
    #[must_use]
    pub const fn new(site_of: SymbolId, name: String, receiver: Receiver, line: u32) -> Self {
        Self {
            site_of,
            name,
            receiver,
            access: Access::Read,
            line,
            in_closure: false,
            accessor: None,
        }
    }
}

/// An accessor of a property: the code a read of the property runs, or the code a write runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Accessor {
    /// The getter, which a read runs.
    Getter,
    /// The setter, which a write runs: C#'s `set` or `init`, Kotlin's `set`.
    Setter,
}

/// What a use's name is written on, which decides where the graph looks the name up: a guess would be worse than no
/// reference.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Receiver {
    /// Nothing: a bare name. Under [`OwnMembers::First`](crate::OwnMembers::First) it first binds the field of the
    /// enclosing member's class or of a base. Otherwise it binds as [`ValueUses`](crate::ValueUses) says: under
    /// [`Declared`](crate::ValueUses::Declared), a symbol of the same file, the same package or a dot-imported package,
    /// else the one an import of a module's file takes a bare call of the name to;
    /// under [`Imported`](crate::ValueUses::Imported), those, else an included file's export, a re-export, or an
    /// unexported namesake of one included file; under
    /// [`ImportedThenReached`](crate::ValueUses::ImportedThenReached), those, else a declaration of one file its
    /// includes reach in turn, the one variable they hold before an enum or a tie, else the one file that declares the
    /// name of those that compile in a script with the file, of several the nearest; under
    /// [`Expanded`](crate::ValueUses::Expanded), those of [`Imported`](crate::ValueUses::Imported), else the definition
    /// in [`Conventions::module_seen_everywhere`](crate::Conventions::module_seen_everywhere), else the one definition
    /// the files including the file bind the name to, else the one those files and every file a re-export hands the
    /// file to bind it to, but for a variable, a constant or an enum; under
    /// [`Included`](crate::ValueUses::Included), the variable, constant or function of the name in the file, then in
    /// its includes, then in the files those reach.
    Bare,
    /// A qualifier as written, `pkg` in `pkg.Name`. It binds through the file's imports; where none binds it, under
    /// [`Receivers::TypePaths`](crate::Receivers::TypePaths) it names a value whose member the name binds and nothing
    /// else, and elsewhere, as the file's own module name, it names what the bare name the file declares does, and
    /// otherwise a module the file requires.
    Qualifier(String),
    /// The enclosing member's own receiver: `this`, `self`, or none written where the language reads a bare name as a
    /// member of it. The name binds a member of the enclosing member's owner.
    Own,
    /// A value of the type the path spells, as the language's [`Receivers`](crate::Receivers) convention says, or
    /// empty where the language cannot name that type, or one of the language's
    /// [`base_receivers`](crate::Conventions::base_receivers), as C#'s `base`, for the enclosing class's base. The name
    /// binds a member: a field, a property, or a method taken as a value.
    Path(String),
}

/// How a use touches what its name binds.
///
/// Exhaustive on purpose: a use reads, writes, does both or does neither, so the set is closed, and a `match` on it
/// in another crate stays checked by the compiler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Access {
    /// Reads it: takes its value, or a member through it, as `EventType.Created` reads the type `EventType`.
    Read,
    /// Assigns or deletes it without reading it: the left side of `=`, a key of a literal that builds its owner, a
    /// target of Python's `del`.
    Write,
    /// Reads and assigns it, as `+=` and `++` do.
    Update,
    /// Names it as a type, as a declaration, a signature, an annotation or a generic argument does, which reads no
    /// value.
    Type,
}

impl Access {
    /// The word for the access in an answer: `read`, `write`, `update` or `type`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Update => "update",
            Self::Type => "type",
        }
    }

    /// Whether the use reads the value: a read or an update.
    #[must_use]
    pub const fn reads(self) -> bool {
        matches!(self, Self::Read | Self::Update)
    }

    /// Whether the use assigns or deletes the value: a write or an update.
    #[must_use]
    pub const fn writes(self) -> bool {
        matches!(self, Self::Write | Self::Update)
    }
}

/// A file this file includes: its root-relative path, resolved by the language. A target outside the graph's files
/// adds no edge.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct IncludeRef {
    /// The included file's root-relative, forward-slash path.
    pub target: String,
}

impl IncludeRef {
    /// An include of the file at `target`.
    #[inline]
    #[must_use]
    pub const fn new(target: String) -> Self {
        Self { target }
    }
}

/// A using of names of the language's library namespace without that namespace.
///
/// A using-declaration, C++'s `using std::vector;`, or a using-directive, `using namespace std;`, makes them usable in
/// the lines after it that its scope holds.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct LibraryUse {
    /// The spelling a bare name takes through the namespace: the name a using-declaration brings in, `std::vector`,
    /// which only `vector` takes, or the namespace a using-directive nominates and its separator, `std::`, which every
    /// name takes.
    pub spelling: String,
    /// The one-based line of the declaration or the directive.
    pub line: u32,
    /// The one-based last line of the scope that holds the declaration or the directive.
    pub last_line: u32,
}

impl LibraryUse {
    /// A use that gives a bare name `spelling` after `line` and up to `last_line`.
    #[inline]
    #[must_use]
    pub const fn new(spelling: String, line: u32, last_line: u32) -> Self {
        Self {
            spelling,
            line,
            last_line,
        }
    }
}

/// A module dependency that names no file of the repository — a standard library module, an external package —
/// kept as written for the questions about what a file depends on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ImportRef {
    /// The module as written, its delimiters stripped.
    pub module: String,
    /// The names a from-style import takes; empty when the module itself is what binds.
    pub names: Vec<String>,
    /// The one-based line of the import.
    pub line: u32,
}

impl ImportRef {
    /// An import of `module`, taking `names`, on `line`.
    #[inline]
    #[must_use]
    pub const fn new(module: String, names: Vec<String>, line: u32) -> Self {
        Self {
            module,
            names,
            line,
        }
    }
}

/// The name under which the file refers to a module it imports, and where in the repository that module lives, or the
/// type whose nested types an import brings in.
///
/// A binding whose `target_dir` is `None` names code outside the repository: knowing that lets a call through it stop
/// rather than guess.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ImportBinding {
    /// The name as the import writes it — an alias, `.` for an import into the file's own scope, `_` for one that binds
    /// nothing — or `None` when the import binds the module's own name. Where the language's
    /// [`ModuleMembers`](crate::ModuleMembers) are `Reached`, `_` is a name like any other. An alias on a module that
    /// is one file names an item of it, under the item's own name too, so the module bound under another name takes
    /// `None` here and that name as its `last_segment`.
    pub alias: Option<String>,
    /// The imported module's root-relative directory, or its file where a module is one file, as a Rust module is, or
    /// `None` when it lies outside the repository. A call through a file binds what that file exports at its top
    /// level, or, where the language's [`ModuleMembers`](crate::ModuleMembers) are `Reached`, what the module holds,
    /// and a call of the bound name itself what the file exports. Under the alias `_`, where the language's
    /// [`NamespaceTypes`](crate::NamespaceTypes) are `Enclosing`, the qualified name of the type whose nested types the
    /// import brings into the file's scope.
    pub target_dir: Option<String>,
    /// The name the import binds when no alias is written and the module's declared name is unknown: the specifier's
    /// last path segment, or the segment before it where the language's convention skips a version suffix, `yaml` for
    /// Go's `gopkg.in/yaml.v3`. Under the alias `.` with no `target_dir`, where the language's
    /// [`FreeFunctions`](crate::FreeFunctions) are `Imported`, the qualified name of the package or the function
    /// the import brings into the file's scope. Under the alias `.` or `_` with a `target_dir`, where the language's
    /// [`NamespaceTypes`](crate::NamespaceTypes) are `Enclosing`, the namespace whose declaration holds the import,
    /// empty where none does. Where `target_dir` is `None`, an ECMAScript import writes its whole specifier, `/`
    /// and what it takes of the module: `pkg/api/Client` for the export `Client`, whatever the alias, `pkg/api/*` for
    /// the module itself, and `pkg/api/` where the import does not tell.
    pub last_segment: String,
    /// The definition in whose body alone the import binds the name, as a Python import in a function's body does, or
    /// `None` where it binds the name in the whole file.
    pub scope: Option<SymbolId>,
}

impl ImportBinding {
    /// The `last_segment` of a binding under an alias whose `target_dir` is a file, where the alias names what that
    /// file's module exports as `default`, as an ECMAScript default import does: a bare call of the alias binds the
    /// definition or the re-export of that name, else the file's top-level value of the alias's name, else nothing, and
    /// no member is reached through it.
    pub const DEFAULT_EXPORT: &str = "default";

    /// A binding of the module or type `target_dir` names, under `alias` where the import writes one.
    #[inline]
    #[must_use]
    pub const fn new(
        alias: Option<String>,
        target_dir: Option<String>,
        last_segment: String,
    ) -> Self {
        Self {
            alias,
            target_dir,
            last_segment,
            scope: None,
        }
    }
}

/// A compile-time assertion that a type implements an interface. It declares nothing of the type, so it is no parent
/// the type's members come from.
///
/// The graph reads both names from the asserting file by the rules it reads a parent the file writes by: where a
/// package is a directory, a bare name in the file's own package and a qualified one in the package its import binds.
/// A bare type name the asserting file declares names that type. Any other type name that reaches no type, or several,
/// adds nothing. A name with a file beside it, which only a resolver sets, is read from that file instead, as a Rust
/// path that reaches a module is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ImplementsAssertion {
    /// The implementing type as written: `T` or `pkg.T`.
    pub type_name: String,
    /// The interface as written: `I` or `pkg.I`.
    pub interface: String,
    /// The root-relative path of the file `type_name` is read from, where it is not the asserting file.
    pub type_file: Option<String>,
    /// The root-relative path of the file `interface` is read from, where it is not the asserting file.
    pub interface_file: Option<String>,
}

impl ImplementsAssertion {
    /// An assertion that `type_name` implements `interface`, each read from the asserting file.
    #[must_use]
    pub const fn new(type_name: String, interface: String) -> Self {
        Self {
            type_name,
            interface,
            type_file: None,
            interface_file: None,
        }
    }
}

/// An implementation of a trait for every type its bounds admit, as Rust's `impl<T: Display> Tr for T`, which names
/// no implementing type.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct BlanketImpl {
    /// The trait as the implementing file reaches it: `Tr`, `crate::a::Tr`, or `a::Tr` for one an inline module of
    /// the file declares.
    pub interface: String,
    /// The root-relative path of the file `interface` is read from, where it is not the implementing file.
    pub interface_file: Option<String>,
    /// The one-based line the impl starts on.
    pub line: u32,
}

impl BlanketImpl {
    /// A blanket impl of `interface` at `line`, the trait read from the implementing file.
    #[must_use]
    pub const fn new(interface: String, line: u32) -> Self {
        Self {
            interface,
            interface_file: None,
            line,
        }
    }
}

/// An implementation of a trait for a type no symbol stands for: one outside the tree, as Rust's `impl Tr for u32`,
/// or one a macro the extraction does not expand declares.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct OutsideTypeImpl {
    /// The trait as the implementing file reaches it: `Tr`, `crate::a::Tr`, or `a::Tr` for one an inline module of
    /// the file declares.
    pub interface: String,
    /// The root-relative path of the file `interface` is read from, where it is not the implementing file.
    pub interface_file: Option<String>,
    /// The one-based line the impl starts on, or for an impl a macro makes, the line of the name the invocation binds.
    pub line: u32,
}

impl OutsideTypeImpl {
    /// An impl of `interface` at `line` for a type no symbol stands for, the trait read from the implementing file.
    #[must_use]
    pub const fn new(interface: String, line: u32) -> Self {
        Self {
            interface,
            interface_file: None,
            line,
        }
    }
}

/// A class that a statement makes a virtual subclass of another, which neither class's declaration names.
///
/// Python's `Base.register(Cls)`, or `@Base.register` over `class Cls`, states one: `Cls` is a subclass of `Base` to
/// a subclass check, and inherits none of its members (`Doc/library/abc.rst:55-68` of cpython).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Registration {
    /// The symbol whose body states the registration, or [`FILE_SCOPE`](crate::FILE_SCOPE) at file scope: both names
    /// are read where it is written.
    pub site_of: SymbolId,
    /// The registered class as written: `Cls` or `mod.Cls`.
    pub type_name: String,
    /// The class it is registered with as written: `Base` or `abc.Base`.
    pub interface: String,
    /// The one-based line of the registration.
    pub line: u32,
}

impl Registration {
    /// A registration at `line` in the body of `site_of` of `type_name` with `interface`.
    #[must_use]
    pub const fn new(site_of: SymbolId, type_name: String, interface: String, line: u32) -> Self {
        Self {
            site_of,
            type_name,
            interface,
            line,
        }
    }
}

/// A name a module re-exports from another, as the bytes write it: `export { Foo } from './foo'`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct RawReExport {
    /// The name as re-exported, or `*` for all of them; for an export of a module that the file declares, past that
    /// module's name, `api.Client`.
    pub local_name: String,
    /// The name in the module it comes from.
    pub source_name: String,
    /// That module's specifier as written.
    pub source_path: String,
}

impl RawReExport {
    /// A re-export of `source_name`, from the module `source_path` spells, as `local_name`.
    #[inline]
    #[must_use]
    pub const fn new(local_name: String, source_name: String, source_path: String) -> Self {
        Self {
            local_name,
            source_name,
            source_path,
        }
    }
}

/// A re-export with the file its specifier names, which only the resolver can know.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ReExport {
    /// The name as re-exported, or `*` for all of them; for an export of a module that the file declares, past that
    /// module's name, `api.Client`.
    pub local_name: String,
    /// The name in the module it comes from.
    pub source_name: String,
    /// That module's specifier as written.
    pub source_path: String,
    /// The root-relative path of the file the specifier names, or `None` where it names no file of the repository.
    pub source_file: Option<String>,
}

impl From<RawReExport> for ReExport {
    fn from(raw: RawReExport) -> Self {
        let RawReExport {
            local_name,
            source_name,
            source_path,
        } = raw;
        Self {
            local_name,
            source_name,
            source_path,
            source_file: None,
        }
    }
}

/// The identity of a callable, established by the language without guessing: one record at most per symbol.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Callable {
    /// The callable's symbol.
    pub symbol: SymbolId,
    /// The language's identity for it, scope and overload included.
    pub key: String,
    /// Whether this occurrence declares the callable or defines it.
    pub role: CallableRole,
}

impl Callable {
    /// The identity `key` of `symbol`, the occurrence `role` says.
    #[inline]
    #[must_use]
    pub const fn new(symbol: SymbolId, key: String, role: CallableRole) -> Self {
        Self { symbol, key, role }
    }
}

/// Which occurrence of a callable a symbol is.
///
/// Exhaustive on purpose: an occurrence has a body or has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallableRole {
    /// A declaration, without a body.
    Declaration,
    /// An occurrence with a body.
    Definition,
}

/// An in-class declaration of a member that the language folds into the out-of-line definition of the same callable
/// in the same file, so the file keeps one symbol per callable.
///
/// Exhaustive on purpose: the two fields locate the declaration and the definition that replaces it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FoldedDeclaration {
    /// The out-of-line definition.
    pub definition: SymbolId,
    /// The one-based line of the folded declaration, in the class's body.
    pub line: u32,
}

/// A doctest is a crate of its own, so each of these fails to compile for as long as the record stays
/// `#[non_exhaustive]`: a field added in a minor release breaks no language crate.
///
/// ```compile_fail,E0639
/// use kartta_lang::{CallRef, SymbolId};
/// let _ = CallRef {
///     site_of: SymbolId(0),
///     callee: String::new(),
///     receiver: None,
///     line: 1,
///     binds_apart: false,
///     calls_a_method: false,
///     calls_a_value: false,
///     sends_a_message: false,
///     initializes_by_default: false,
///     made_by_a_container: false,
///     arguments: 0,
/// };
/// ```
///
/// ```compile_fail,E0639
/// use kartta_lang::{SymbolId, LocalCall};
/// let _ = LocalCall { site_of: SymbolId(0), local: SymbolId(1), line: 1 };
/// ```
///
/// ```compile_fail,E0639
/// use kartta_lang::{Access, Receiver, SymbolId, UseRef};
/// let _ = UseRef {
///     site_of: SymbolId(0),
///     name: String::new(),
///     receiver: Receiver::Bare,
///     access: Access::Read,
///     line: 1,
/// };
/// ```
///
/// ```compile_fail,E0639
/// let _ = kartta_lang::RawDirective { form: 0, spec: String::new(), names: Vec::new(), line: 1 };
/// ```
///
/// ```compile_fail,E0639
/// let _ = kartta_lang::IncludeRef { target: String::new() };
/// ```
///
/// ```compile_fail,E0639
/// let _ = kartta_lang::ImportRef { module: String::new(), names: Vec::new(), line: 1 };
/// ```
///
/// ```compile_fail,E0639
/// let _ = kartta_lang::ImportBinding { alias: None, target_dir: None, last_segment: String::new(), scope: None };
/// ```
///
/// ```compile_fail,E0639
/// let _ = kartta_lang::RawReExport {
///     local_name: String::new(),
///     source_name: String::new(),
///     source_path: String::new(),
/// };
/// ```
///
/// ```compile_fail,E0639
/// let _ = kartta_lang::ReExport {
///     local_name: String::new(),
///     source_name: String::new(),
///     source_path: String::new(),
///     source_file: None,
/// };
/// ```
///
/// ```compile_fail,E0639
/// use kartta_lang::{Callable, CallableRole, SymbolId};
/// let _ = Callable { symbol: SymbolId(0), key: String::new(), role: CallableRole::Definition };
/// ```
///
/// ```compile_fail,E0639
/// let _ = kartta_lang::ImplementsAssertion {
///     type_name: String::new(),
///     interface: String::new(),
///     type_file: None,
///     interface_file: None,
/// };
/// ```
#[cfg(doctest)]
struct OpenRecords;
