//! Java and Kotlin for the kartta code graph: the classes, interfaces, objects, enums, records, annotation interfaces,
//! functions, methods, properties and fields of their source, and the calls and uses between them.
//!
//! [`Java`] implements [`Language`] over the `tree-sitter-java` grammar, and claims every file whose extension is
//! `java`, in any case. [`Kotlin`] implements it over the `tree-sitter-kotlin-ng` grammar, and claims every file
//! whose extension is `kt` or `kts`. Their family is `jvm`, the languages that compile to one namespace of classes on
//! the Java virtual machine, so their files resolve against each other in one graph. Java is the family's first
//! language, whose resolver and conventions serve Kotlin's files too.
//!
//! # What a file extracts to
//!
//! A class, a record, an interface, an annotation interface, an enum, a method, a constructor, an annotation
//! interface's element, a field, a record component and an enum constant are symbols. A type is qualified by the
//! package its file declares, `fx.A`, a nested type by the types around it as well, `fx.A.Inner`, and a member by its
//! type, `fx.A.twice`, whose owner is the type's bare name, `A`. A constructor is a method named as its class. A
//! class, an interface or an enum is a class, an interface or an enum symbol, a record a class and an annotation
//! interface an interface. A member is exported when it is `public` or `protected`, or declared in an interface and
//! not `private`; a top-level type when it is `public`. A declaration inside a body of code, a local class or an
//! anonymous class's member, makes no symbol. A file whose opening comments hold a
//! [`Banner`](kartta_lang::Banner) is generated code.
//!
//! A Kotlin file's class, interface, object, enum class, annotation class, function, secondary constructor, property,
//! property a primary constructor declares with `val` or `var`, enum entry and type alias are symbols, qualified as a
//! Java file's are, and a top-level function or property by its package alone, `fx.kotlinTwice`. A companion object's
//! members are its class's, as code reaches them through the class's name, and an interface's are qualified through the
//! companion as well, `fx.Channel.Factory.BUFFERED`, and so is an extension function that any companion declares,
//! `fx.Media.Companion.toMedia`, as an import names it through the companion. An object is a class symbol, an enum
//! class an enum and an annotation class an interface; a top-level `const val` is a constant and another top-level
//! property a variable. A Kotlin declaration is exported unless it is `private` or `internal`.
//!
//! # Resolution
//!
//! An import of a type, `import fx.model.User;`, includes the file that declares the type: the one its package and
//! name place under the importing file's source root, the directory its own path and package leave, `src/main/java`
//! for `src/main/java/fx/app/App.java` in `fx.app`; else the one file whose path ends in the type's package directories
//! and name, the nearest the importing file of several; else, where the importing file's own directories do not follow
//! its package, the file of the type's name nearest it. A nested type's file is its top-level type's. A static import,
//! `import static fx.util.Strings.join;` or `import static fx.util.Strings.*;`, includes the file of the type it names,
//! and an import of a package, `import fx.service.*;`, the Java and Kotlin files of the package's directory under
//! the source root. An import that reaches no file of the repository is an import as written. A file under a `test` or
//! `androidTest` directory, or whose class name starts with `Test` or ends in `Test`, `Tests` or `TestCase`, is test
//! code.
//!
//! A Kotlin import is read by the naming convention: one whose last name starts in upper case, `import fx.model.User`,
//! names a type and includes its file, a `.kt` file of its name as well as a `.java` one, else the one nearest it that
//! declares the type under the package of its header, whatever the file's name; one whose last name starts in lower
//! case after a type, `import fx.util.Strings.join`, names an object's member and includes the type's file; and one
//! whose last name starts in lower case after a package, `import fx.util.twice`, names a top-level function or property
//! and includes, as `import fx.util.*` does, the Kotlin and Java files of the package's directory under the
//! source root. A call binds a function that either import brings in from any file whose header names the package, in
//! whatever directory: one that the import names ahead of one of a package imported whole. One of the file's own
//! package comes first where it stands in the file's directory or the call is on a value; elsewhere a bare call that a
//! package imported whole offers a function too binds neither. Of several files that offer an imported one, or a call
//! on a value an extension of its own package, those that the calling file includes come first, and of files of one
//! package the one that shares the most directories with the calling file answers. Where several are as near, or files
//! of two packages offer it and the calling file does not include exactly one of them, the call binds nothing. On a
//! value of a library's type, an extension of another library type that an import names and one of the value's type in
//! a package imported whole leave the call unbound too, whichever file the calling file includes. An import by name
//! offers the class of the name beside the function, where a constructor of it takes the call's count of arguments, and
//! the type alias of the name where no function has it. A call outside test code passes over a function of test code.
//! A renaming import, `import fx.model.Account as Profile`, binds the type under its new name. A Java import of a type
//! includes the type's `.kt` file where no `.java` one declares it.
//!
//! # Calls and uses
//!
//! A method invocation is a call of its method's name, a class instance creation, `new User()`, one of the class it
//! names, and `super(...)` and `this(...)` one of a constructor of the base class and of the caller's own class. A
//! call written on a type, `Strings.join(a)`, on a local, a parameter or a field the file declares with its type,
//! `user.save()`, or a bare call of a name a single-static import takes from a type, `join(a)`, binds a member of
//! that type or one it inherits, and one written on `this` or `super` a member of the caller's class or of its base.
//! A call on a field a base class declares `public` or `protected` in another file binds through the type that field is
//! declared as, except through `super` where the caller's class declares a field of that name, which hides the base's
//! and leaves the call no class. A call on a type outside the repository binds nothing, and one on any other value, a
//! call's result among them, binds only the one method of its name, as a guess where the caller shares that name, and
//! none where several classes declare it. A name that single-static imports take from two types records no call, since
//! the arguments' types pick the method. A call bound to a method reaches each method of a class below that overrides
//! it: one neither `private` nor `static`, marked `override` in Kotlin, whose parameters take the same types by their
//! simple names, a Kotlin name of a Java class read as the Java one, a Kotlin primitive type as a Java primitive or its
//! box and a Kotlin function type as `FunctionN` of its count of parameters, a receiver counted. A parent's type named
//! with no lower case letter reads as a type variable of its class and takes a type of as many array dimensions or
//! more, but no Java primitive type of as many, and a type variable a method declares reads as its erasure, its first
//! bound or `Object`.
//!
//! A field read or written by its bare name, through `this` or `super`, or on a value whose type the file names, and a
//! type named in a declaration, a cast, an `instanceof`, a class literal or an annotation, are uses. A use binds by its
//! simple name, so a type written from its package, `okhttp3.Call`, is one only where the file's package holds it or a
//! single-type import names it.
//!
//! A Kotlin call reads as a Java one, with what Kotlin writes in place of Java's forms: a call of a name in upper
//! case, `User()`, constructs the class of that name, as Kotlin writes no `new`; a supertype written with arguments,
//! `: Base(name)`, calls a constructor of the base class; and an infix call, `owner to user`, calls its function on
//! its left side. A call that passes one type argument, `check<User>(owner)`, is a call though the grammar reads it as
//! two comparisons. A call of a local function, and a read of a local, a parameter or a lambda's `it`, record nothing;
//! a property read or written and a type named are uses, as a Java field and type are, and a use that runs an accessor
//! with a body is a call of the property, whose signature ends in its accessors. An extension function or property,
//! `fun String.shout()`, names the type it extends as its parent, and after a type parameter its bound, which a bare
//! call alone reads. A call on a value that no member of the value's type answers, `s.shout()`, binds the top-level
//! extension function of its name that the file sees nearest, its own, its package's or one it imports, one marked
//! `private` in its own file alone, whose type is the value's or one above it, and one of any type, as a guess, on a
//! value whose type the walk cannot name. On a value of a library's type, which no indexed file declares, it binds one
//! of another library type of the same package, as a guess. Where the file sees only ones of library types of other
//! packages, the call binds nothing, and the usages of each count it as one that may run it. An extension function that
//! a class, an interface or an object declares as its member comes ahead of those, where a value in scope declares or
//! inherits it: an instance of a class around the call, a companion object of one, or the value the caller extends. One
//! that the call's file imports by its path, `import fx.Media.Companion.toMedia`, comes next. An import that renames
//! it, `import p.Tools.cut as snip`, is not followed: `text.snip()` binds nothing or a namesake. One that no value in
//! scope offers and the call's file does not import binds only where a value that the walk does not record may be in
//! scope, as in a lambda, an object expression or a declaration local to a body, and only where it is exported or in
//! the call's own file. One marked `private` answers only a call in the code of the class that declares it, and a
//! companion object's in the class around it too. A bare call, `shout()`, binds an extension function only of a type
//! that a class around it, or the type its own function or property extends, is or derives from, and one of a type no
//! indexed file declares in any class and any extension. It binds one of any type in a script and where it may run on a
//! value no declaration around it names, as in a lambda, an object expression or an extension local to a body.
//!
//! In Kotlin, a `this` with a label is the value of the class, the object, the companion object, the extension or the
//! anonymous function that the label names. One without a label in an extension, or in an anonymous function with a
//! receiver type, is a value of the type it extends. So a call, a read or a write on it binds as one on a value of that
//! type. A value of a type parameter binds by its first bound alone, by `Any` where it has none, and a bound that names
//! another type parameter is followed.
//!
//! In Kotlin, a type alias stands for the type it names, through each alias on the way. So a call, a read or a write on
//! a value of the alias, or on the alias itself, `Lens.make()`, binds what one on that type binds, and an extension of
//! either is one of both. An alias of a function type names no class.
//!
//! A call written with its package, `fx.util.twice(a)`, binds a function at the top level of that package alone. The
//! names before the function are a package's where the file's package, an import or the standard library is that
//! package or directly under it. For several names it is enough that one of these starts with the first. No local,
//! property or import may have the first name. A call on the name of a class, `Media.parse(s)`, binds a member of the
//! class's companion object first, then an extension function of the companion object, and then one of the class.
//!
//! # Fingerprint
//!
//! [`Java::fingerprint`] identifies this crate's name and version, a digest of its manifest, of the versions its
//! build's lock resolves for its `[dependencies]` and of its source, and the grammar: its version, ABI version, node
//! types, and the counts of its node kinds, parse states and fields. A change to `kartta-lang` is covered by
//! `kartta_lang::FINGERPRINT`, which a cache keys beside it.
//!
//! # Examples
//!
//! ```
//! use kartta_lang::Language;
//! use kartta_lang_jvm::Java;
//!
//! let java = Java::new();
//! assert!(java.claims("src/main/java/fx/A.java"));
//!
//! let raw = java.extract(b"package fx;\n\npublic class A {\n    public int twice(int x) { return x * 2; }\n}\n");
//! let names: Vec<&str> = raw.symbols.iter().map(|symbol| symbol.qualified_name.as_str()).collect();
//! assert_eq!(names, ["fx.A", "fx.A.twice"]);
//! ```

use kartta_lang::path::has_extension;
use kartta_lang::{
    BareExtensions, BareReceivers, CallsOnValues, Conventions, DeclaredTypes, DefaultImports,
    DocComments, ExtensionCallers, FreeFunctions, Implements, InheritedMembers, Language,
    MemberCalls, MemberExtensions, MemberScopes, NamespaceTypes, OwnMembers, ParentSpelling,
    RawExtraction, ReceiverMembers, Receivers, Repository, Resolver, SameMethod, Twins,
    TypeArguments, ValueUses,
};

pub use crate::kotlin::Kotlin;
use crate::resolve::Packages;

mod arguments;
mod kotlin;
mod overrides;
mod resolve;
mod walk;

// constraint: `DefaultImportsProvider.kt`:11-20 of Kotlin 2.4.21 lists the first eight for every platform, and the
// platforms' own providers add the package of each platform
/// The packages with functions that the Kotlin compiler imports into every Kotlin file, on any platform.
const IMPORTED_BY_DEFAULT: &[&str] = &[
    "kotlin",
    "kotlin.annotation",
    "kotlin.collections",
    "kotlin.ranges",
    "kotlin.sequences",
    "kotlin.text",
    "kotlin.io",
    "kotlin.comparisons",
    "kotlin.js",
    "kotlin.jvm",
    "kotlin.native",
    "kotlin.wasm",
];

const CONVENTIONS: Conventions = {
    let mut conventions = Conventions::DEFAULT;
    // constraint: a simple method name is looked up in the innermost class around the call, its inherited members
    // included, JLS 15.12.1
    conventions.own_members = OwnMembers::First;
    conventions.inherited_members = InheritedMembers::Found;
    // constraint: a method invocation names a method, never a field, a local or a type, JLS 6.5.7.1 and 15.12
    conventions.values_are_call_targets = false;
    // constraint: a call with an explicit receiver calls a member of the receiver's type, else an extension function
    // of that type or a type above it, Kotlin specification overload-resolution.md:186-208
    conventions.member_calls = MemberCalls::MembersOrExtensions(ExtensionCallers(calls_extensions));
    // constraint: the class of a value the extraction cannot name, a call's result or a library's object, is most
    // often declared far from the call, so the nearest namesake of its method is most often not the one it runs
    conventions.calls_on_values = CallsOnValues::NoNearestGuess;
    conventions.parent_spelling = ParentSpelling::FromRoot;
    conventions.receivers = Receivers::InheritedFields;
    conventions.receiver_members = ReceiverMembers::Inherited;
    conventions.own_type_receivers = Some(&["this"]);
    conventions.base_receivers = &["super"];
    conventions.bare_receivers = BareReceivers::Classes(&["super", "this"]);
    conventions.value_uses = ValueUses::Imported;
    // constraint: a simple type name reaches the types of the file's own package, whichever files declare them, and no
    // other package's without an import, javac `Resolve.java`:2438 (`findType`) and Kotlin specification
    // `packages.md`:22-24
    conventions.namespace_types = NamespaceTypes::Package;
    conventions.free_functions = FreeFunctions::Imported(DefaultImports(imported_by_default));
    // constraint: a bare Kotlin call takes its extension receiver from the implicit receivers in scope, Kotlin
    // specification `overload-resolution.md`:312-324
    conventions.bare_extensions =
        BareExtensions::OfReceiversInScope(ExtensionCallers(shows_its_receivers));
    conventions.member_extensions = MemberExtensions::OfReceiversInScope(MemberScopes {
        has_the_outer_instance: kotlin::has_the_outer_instance,
        is_private: kotlin::is_private,
    });
    // constraint: javac picks the most specific applicable method by its parameters' types, `Resolve.java`:1678
    // (`mostSpecific`), and Kotlin the most specific candidate, Kotlin specification `overload-resolution.md`:389
    conventions.twins = Twins::Overloads;
    // constraint: a class type is a subtype of another only through the supertype of that class its declarations
    // name, javac `Types.java`:1185-1192 (`asSuper`), and Kotlin subtyping is nominal, Kotlin specification
    // `type-system.md`:107
    conventions.declared_types =
        DeclaredTypes::Nominal(TypeArguments(|declared, mut writers, arguments, _| {
            Iterator::any(&mut writers, |writer| {
                arguments::rule_out(declared, writer, arguments)
            })
        }));
    conventions.implements = Implements::Overrides(SameMethod(overrides::overrides));
    // constraint: a read of a Kotlin property calls its getter and a write its setter (Kotlin specification
    // `declarations.md`:1438); an accessor with no body is the default one (:1411), which runs no code of the
    // repository, and a Java signature opens none, as Java has no properties
    conventions.accessor_words = Some(("get(", &["set("]));
    conventions.includers = Some(
        "the files whose import names a type this file declares, or a static member of one, those whose import of a \
         package, or of a function or a property at its top level, names the package of this file's directory, and \
         the Kotlin files whose import names a definition of this file, in whatever directory it stands",
    );
    conventions
};

// constraint: a Java method invocation on a value looks the method up among the members of the value's type and of
// the types above it alone, JLS 15.12.1 and javac `Resolve.java`:1874-1897 (`findMethod`)
/// Whether a member call in the file at `path` can call an extension function: a Kotlin file's can, a Java file's
/// cannot.
fn calls_extensions(path: &str) -> bool {
    Kotlin.claims(path)
}

// constraint: a script's host gives it a base class and implicit receivers that its file does not name,
// `scriptCompilation.kt`:97 and :114 of Kotlin 2.4.21
/// Whether the file at `path` names each value that its bare calls run on where no function literal does: a `.kt` file
/// does, and a script does not.
fn shows_its_receivers(path: &str) -> bool {
    has_extension(path, &["kt"])
}

// constraint: every compilation unit imports the types of `java.lang` and no method, JLS 7.3
/// The packages whose functions the file at `path` holds with no import written: a Kotlin file's are the default
/// imports', a Java file's none.
fn imported_by_default(path: &str) -> &'static [&'static str] {
    if Kotlin.claims(path) {
        IMPORTED_BY_DEFAULT
    } else {
        &[]
    }
}

/// The Java language.
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct Java;

impl Java {
    /// The Java language.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Language for Java {
    fn name(&self) -> &'static str {
        "java"
    }

    fn family(&self) -> &'static str {
        "jvm"
    }

    fn claims(&self, path: &str) -> bool {
        has_extension(path, &["java"])
    }

    fn fingerprint(&self) -> &[u8] {
        kartta_lang::tree_sitter_fingerprint!(grammar(), tree_sitter_java::NODE_TYPES)
    }

    fn conventions(&self) -> Conventions {
        CONVENTIONS
    }

    fn doc_comments(&self) -> DocComments {
        DocComments::C_LIKE
    }

    fn extract(&self, source: &[u8]) -> RawExtraction {
        kartta_lang::tree::extract(&grammar(), source, walk::raw_walk)
    }

    fn resolver(&self, _repository: &dyn Repository) -> Box<dyn Resolver> {
        Box::new(Packages)
    }
}

fn grammar() -> tree_sitter::Language {
    tree_sitter_java::LANGUAGE.into()
}
