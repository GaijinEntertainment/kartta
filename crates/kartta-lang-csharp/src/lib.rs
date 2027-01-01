//! C# for the kartta code graph: the classes, structs, interfaces, enums, records, delegates, methods, properties,
//! events and fields of C# source.
//!
//! [`CSharp`] implements [`Language`] over the `tree-sitter-c-sharp` grammar. It claims every file whose extension is
//! `cs`, in any case. Its family is `csharp`, which no other language joins.
//!
//! # What a file extracts to
//!
//! A class, a struct, an interface, an enum, a record, a delegate, a method, a constructor, a finalizer, an operator,
//! an indexer, a property, an event, a field, a constant, an enum member and a record's positional parameter are
//! symbols. A type is qualified by the namespaces around it, `Fx.App.C`, a nested type by the types around it as well,
//! `Fx.App.C.Inner`, and a member by its type, `Fx.App.C.Twice`, whose owner is the type's bare name, `C`. A
//! namespace qualifies what it declares and makes no symbol of its own, and the file's first namespace is its package.
//! A class, a record and a delegate are class symbols, a struct and a record struct struct symbols, an interface an
//! interface and an enum an enum; a property, an event, a field and a constant are fields, and a record's positional
//! parameter is a field too, since it declares a public property. A constructor is a method named as its class, a
//! finalizer one named `~` and its class, an operator one named `operator` and its operator or its target type, and
//! an indexer one named `this`. Each part of a `partial` type is a symbol of the type's one qualified name. A generic
//! type's name ends in a backtick and its count of type parameters, ``Fx.Box`1`` for `Box<T>`, as its documentation ID
//! writes it, and so does each name of a type written with type arguments, so `Box` and `Box<T>` are two types. A
//! name is recorded without the prefix `@`, `class` for `@class`, but for `@_`, `@this`, `@base` and `@nameof`, which
//! mean something else without it, and a signature keeps the prefix. A member is exported when it is `public` or
//! `protected`, declared in an interface and not `private`, an enum member, or an explicit implementation of an
//! interface's member; a top-level type when it is `public`. A declaration inside a
//! body of code, a local function among them, makes no symbol. A declaration that a branch of `#if`, `#elif` or `#else`
//! holds is declared where the conditional stands, whichever branch holds it. A file is read with its `#if`, `#elif`,
//! `#else` and `#endif` lines blanked, so that a construct the branches split, as a method head in each before one
//! body, parses as the code of every branch at once, and a conditional's symbols are no uses; a directive line that
//! holds `"` or `*/` stays, since it may stand inside a string or a comment that it closes, and only the first
//! branch of its conditional is read. A file whose opening comments hold a
//! [`Banner`](kartta_lang::Banner) is generated code.
//!
//! # Resolution
//!
//! A using directive of a namespace, `using Fx.Core.Models;`, includes the C# files of the directories that hold the
//! namespace: those under the directory of the project file its leading segments name, `src/Fx.Core` for
//! `Fx.Core.csproj`, the longest such name first, and those under the importing file's namespace root, the directory
//! its own path and namespace leave, `src` for `src/Fx/Web/App.cs` in `Fx.Web`. Each remaining segment names a
//! directory or a dotted part of one, so `Fx.Core.Data.Sql` is `Data/Sql` or `Data.Sql` under `src/Fx.Core`. The types
//! of those directories are in the file's scope, as those of its own directory are. A static using directive, `using
//! static Fx.Core.Util.Strings;`, and an alias, `using Mailer = Fx.Mail.Sender;`, include the file of the type's name
//! in a directory of its namespace, `Strings.cs`, or for a type of the global namespace in the importing file's
//! directory or one above it; an alias of a namespace includes the namespace's files. A directive inside a namespace
//! names what the innermost namespace around it holds under that name, `using Models;` in `Fx.Core` the namespace
//! `Fx.Core.Models`, and one written with `global::` what the global namespace holds. A directive
//! that reaches no file of the repository is an import as written. A file under a `test` or `tests` directory, or one
//! whose name ends in `Test` or `Tests`, as `Fx.Tests` does, or whose own name does, is test code.
//!
//! # Calls and uses
//!
//! A method invocation is a call of its method's name, an object creation, `new User()`, and a base class written with
//! arguments after a primary constructor one of the class it names, and `base(...)` and `this(...)` one of a
//! constructor of the base class or of the caller's own class. A call written on a type, `Strings.Join(a)`, or on a
//! local, a parameter, a primary constructor's parameter, a field or a property the file declares with its type,
//! `user.Save()`, binds a member of that
//! type or one it inherits; one written on `this` or `base` a member of the caller's class or of its base, and one on a
//! field or a property of another name, written in lower case or after `_`, a member of the type a base class declares
//! it as. A capitalized name that no local and no member of a type of the file takes reads as a type, an inherited
//! property's among them. A call on any other value, a call's result among them, and one of a method the class of its
//! receiver neither declares nor inherits bind only the one method of their name, as a guess where the caller shares
//! that name, or the one method of the name the files its using directives import declare, which is how an extension
//! method of an imported namespace binds. A value of a predefined type, `string` or `int`, or of an array is of a class
//! outside the repository, `string`, `int` or `Array`, as a library's object is of its class's last name, ``ILogger`1``
//! for `ILogger<T>`. A call no member answers on a value of a class outside the repository binds the extension method
//! of its name whose `this` parameter's type names that class, the nearest the file sees, its own, its namespace's or
//! one its using directives include: `s.Twice()` binds `Twice(this string s)`, and `s.StartsWith(p)` binds no
//! method of the repository. An extension method called through its class, `Strings.Twice(s)`, or bare in it, takes
//! its `this` parameter's value as an argument, and a method of its name beside it that extends no type and takes the
//! call binds ahead of it.
//!
//! A call that several overloads of a method in one declaration of its type take by its count of arguments binds the
//! one that the types of its arguments select: the only one that no argument rules out, else the one better than each
//! other. The file states the type of a literal, a creation, a cast, `typeof`, `nameof`, `this`, a comparison, a string
//! concatenation or a negation of values whose types keywords name, and a local, a parameter, a field or a property
//! declared with its type; of a lambda it states the count of its parameters and whether it gives a value. The graph
//! reads the type of an inherited member and of a member of a typed value through the members it holds. An argument of
//! no known type, or of one the graph cannot tell to convert, rules no overload out, and a constant that may be zero
//! rules out no enumeration. Where the arguments leave several and none is better than each other, where they leave
//! none, and where one names its parameter, the call binds the first overload that takes its count, as likely. A
//! construction that names its type reaches, beside its class, the constructor that the types of its arguments select
//! in the same way, none where that is the class's primary constructor, and where they select none each that takes its
//! count of arguments, as likely where several do.
//!
//! A call bound to a method reaches each method of a class below that overrides or implements it, one whose parameters
//! take the same types, a name that reads as a type parameter of the base, `T` or `T` and a word, `TKey`, taking any
//! type. Of an interface's methods, a method implements one only where it is `public` or an explicit implementation,
//! the latter one of the interface it names alone, which no bare name binds. A call written on a value of a generic
//! type declared with its type arguments, `IBox<Item>`, reaches no method of a class whose base types give that type
//! another argument: at a type parameter declared `out`, a type of the repository that is not the receiver's argument
//! or below it, at one declared `in`, one that the receiver's argument is not and is not below, and at any other,
//! another type; a nullable value type's argument reads as its underlying type, `bool?` as `Boolean`. The signature of
//! a type writes, in its base list, the type a using alias of its own file stands for in the alias's place. A call of a
//! local, of a field or a property of a type around the call, which holds a delegate, or of a local function, and
//! `nameof`, record no call. A type names a class by its last name, `User` for `Fx.Models.User`, a using alias by the
//! type it stands for; only the receiver of a use keeps the namespaces and the types that qualify it, which tell the
//! class from its namesakes. A base is the type that the innermost namespace or type around the class declares by that
//! name, or that a using directive brings there. A bare name binds the member that the class around it declares in any
//! of its parts, else the one that the nearest base declares, wherever its file sits.
//!
//! A field or a property read or written by its simple name, through `this` or `base`, or on a value whose type the
//! file names, and a type named in a declaration, a base list, a type argument, a cast, `as`, `typeof` or an attribute,
//! are uses; an attribute names its class with the `Attribute` suffix, and one written `[@Note]` the class `Note`. An
//! assignment in an object initializer, `new User { Name = n }`, writes the member of the class created. A type whose
//! name a type around it gives a field or a
//! property, `Color` beside `public Color Color`, records no use. A member read
//! or written on any other value, a lambda's parameter or a call's result among them, binds only the one field or
//! property of its name its own file declares, as likely where the repository holds no other of the name and else as a
//! guess.
//!
//! # Fingerprint
//!
//! [`CSharp::fingerprint`] identifies this crate's name and version, a digest of its manifest, of the versions its
//! build's lock resolves for its `[dependencies]` and of its source, and the grammar: its version, ABI version, node
//! types, and the counts of its node kinds, parse states and fields. A change to `kartta-lang` is covered by
//! `kartta_lang::FINGERPRINT`, which a cache keys beside it.
//!
//! # Examples
//!
//! ```
//! use kartta_lang::Language;
//! use kartta_lang_csharp::CSharp;
//!
//! let csharp = CSharp::new();
//! assert!(csharp.claims("src/Fx/C.cs"));
//!
//! let raw = csharp.extract(b"namespace Fx;\n\npublic class C {\n    public int Twice(int x) { return x * 2; }\n}\n");
//! let names: Vec<&str> = raw.symbols.iter().map(|symbol| symbol.qualified_name.as_str()).collect();
//! assert_eq!(names, ["Fx.C", "Fx.C.Twice"]);
//! ```

use kartta_lang::path::has_extension;
use kartta_lang::{
    ArgumentConversions, BareReceivers, CallsOnValues, Conventions, DeclaredTypes, DocComments,
    ExplicitMember, ExtensionCallers, Implements, ImplementsMember, InheritedMembers, Language,
    LibraryTypes, MemberCalls, NamespaceTypes, OwnMembers, RawExtraction, ReceiverMembers,
    Receivers, Repository, Resolver, SameMethod, SymbolKind, Twins, TypeArguments, TypeParts,
    UntypedMembers,
};

use crate::resolve::Namespaces;

mod arguments;
mod conversions;
mod library;
mod overrides;
mod resolve;
mod walk;

const CONVENTIONS: Conventions = {
    let mut conventions = Conventions::DEFAULT;
    // constraint: a simple name is looked up in the members of the types around it, their inherited members included,
    // before the namespaces, C# standard `expressions.md` 12.8.4
    conventions.own_members = OwnMembers::First;
    conventions.inherited_members = InheritedMembers::Found;
    // constraint: an invocation names a method group, C# standard `expressions.md` 12.8.10.2, and a delegate a local
    // holds records no call
    conventions.values_are_call_targets = false;
    // constraint: a call on a value whose type has no applicable method of its name calls an extension method whose
    // first parameter takes the value, the nearest scope's first, C# standard `expressions.md`:2438-2465
    conventions.member_calls = MemberCalls::MembersOrTypedExtensions(ExtensionCallers(every_file));
    // constraint: a lookup of a method on a value or a type finds the methods its type declares and inherits, those of
    // `object` among them, C# standard `expressions.md` 12.5.1, and an extension method takes a value that converts to
    // its `this` parameter's type, 12.8.10.3; the .NET library declares its types outside every repository
    // constraint: a struct derives from `System.ValueType` and an enumeration from `System.Enum`, C# standard
    // `structs.md` 16.4.3 and `enums.md` 20.1, and no class names those, `System.Array` or `System.Delegate` as its
    // base, `classes.md` 15.2.4.2
    conventions.library_types = Some(
        LibraryTypes::new("Object", library::LIBRARY_TYPES)
            .with_implied(&[
                (SymbolKind::Struct, "ValueType"),
                (SymbolKind::Enum, "Enum"),
            ])
            .with_never_a_base(&["Array", "Delegate", "Enum", "ValueType"]),
    );
    // constraint: the class of a value the extraction cannot name, a call's result or a library's object, is most
    // often declared far from the call, so the nearest namesake of its method is most often not the one it runs
    conventions.calls_on_values = CallsOnValues::NoNearestGuess;
    // constraint: a member access names a member of the type its expression has, C# standard `expressions.md`:2089 and
    // Roslyn's `BindInstanceMemberAccess`, `Binder_Expressions.cs`:8313, so on a value whose type the extraction cannot
    // name, any type's member of the name may be the one it reads, not only the one its file declares
    conventions.untyped_members = UntypedMembers::FileFieldByName;
    conventions.receivers = Receivers::InheritedFields;
    conventions.receiver_members = ReceiverMembers::Inherited;
    conventions.own_type_receivers = Some(&["this"]);
    conventions.base_receivers = &["base"];
    conventions.bare_receivers = BareReceivers::Classes(&["base", "this"]);
    // constraint: a class or a struct is a subtype of an interface only through the base types its declarations name,
    // C# standard `classes.md` 15.2.4 and `interfaces.md` 19.2.4
    conventions.declared_types = DeclaredTypes::Nominal(TypeArguments(arguments::rule_out));
    // constraint: a method overrides a class's method only where it is declared `override`, C# standard
    // `classes.md`:3092, and implements an interface's where it is public, by its signature and its `static`
    // modifier, `interfaces.md`:1121-1124 and Roslyn's `TypeSymbol.cs`:2268, an explicit implementation the member of
    // the interface it names alone, `interfaces.md`:1123, and so does a property, `classes.md`:4553 and
    // `interfaces.md`:1153
    conventions.implements = Implements::ClassOrInterface {
        class: SameMethod(overrides::overrides),
        alike: SameMethod(overrides::are_written_alike),
        interface: ImplementsMember(overrides::implements),
        explicit: ExplicitMember(overrides::is_explicit),
    };
    // constraint: overload resolution keeps the applicable candidates and picks the best by the conversions of the
    // arguments' types, C# standard `expressions.md` 12.6.4
    conventions.twins = Twins::Overloads;
    // constraint: an overload is applicable where each argument converts to its parameter with no cast, by a standard
    // conversion or by one a type declares, C# standard `expressions.md` 12.6.4.2 and `conversions.md` 10.2
    conventions.argument_conversions = Some(ArgumentConversions::new(
        conversions::conversion,
        conversions::converts_to,
        conversions::member_type,
        conversions::is_preferred,
    ));
    // constraint: a property referenced in an expression invokes its get accessor, and as an assignment's target its
    // set or init accessor, C# standard `classes.md`:3787, :3818 and :3872, which Roslyn lowers to a call of the
    // accessor (`MakePropertyGetAccess`, `LocalRewriter_PropertyAccess.cs`:68, `MakePropertyAssignment`,
    // `LocalRewriter_AssignmentOperator.cs`:297); an accessor whose body is a `;`, an auto or an abstract one, runs
    // no code of the repository, `classes.md`:3773 and Roslyn's `GetAccessorDeclarations`,
    // `SourcePropertySymbol.cs`:228
    conventions.accessor_words = Some(("get", &["set", "init"]));
    // constraint: the declarations of a partial type make one type, whose base types and members are those of every
    // part, C# standard `classes.md`:240, 396 and 991
    conventions.type_parts = TypeParts::OneType;
    // constraint: a namespace holds the types of every file that declares it, wherever the file sits, C# standard
    // `basic-concepts.md`:156, and a type name is looked up in the namespace it occurs in, then in each enclosing one
    // up to the global namespace, :1007
    conventions.namespace_types = NamespaceTypes::Enclosing;
    conventions.includers = Some(
        "the files whose using directive names the namespace of this file's directory, and those whose static or \
         alias using directive names a type of this file's name",
    );
    conventions.unrecorded_definitions = Some("namespace");
    conventions
};

/// The C# language.
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct CSharp;

impl CSharp {
    /// The C# language.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Language for CSharp {
    fn name(&self) -> &'static str {
        "csharp"
    }

    fn claims(&self, path: &str) -> bool {
        has_extension(path, &["cs"])
    }

    fn fingerprint(&self) -> &[u8] {
        kartta_lang::tree_sitter_fingerprint!(grammar(), tree_sitter_c_sharp::NODE_TYPES)
    }

    fn conventions(&self) -> Conventions {
        CONVENTIONS
    }

    fn doc_comments(&self) -> DocComments {
        DocComments::C_LIKE
    }

    fn extract(&self, source: &[u8]) -> RawExtraction {
        let generated = walk::BANNER.opens(source);
        let sections = every_section(source);
        kartta_lang::tree::extract(
            &grammar(),
            sections.as_deref().unwrap_or(source),
            |tree, text| walk::raw_walk(tree, text, generated),
        )
    }

    fn resolver(&self, _repository: &dyn Repository) -> Box<dyn Resolver> {
        Box::new(Namespaces)
    }
}

/// Admits a call of an extension method in every C# file.
const fn every_file(_path: &str) -> bool {
    true
}

// constraint: a conditional's directives make no tokens, nor does a section the build does not select, C# standard
// `lexical-structure.md`:1496-1498, so a construct the branches split, a method head in each before one body, is whole
// only once the directives are out of the text, and with every section kept each branch's declarations stand where a
// build that selects it finds them. A directive line inside a verbatim string or a block comment is no directive,
// `lexical-structure.md`:1548, so a line that holds `"` or `*/`, which may close the string or the comment it stands
// in, stays as written; a directive holds either only in a trailing comment, and tree-sitter-c-sharp 0.25.1 then parses
// only the first branch of its conditional, its `grammar.js`:2644-2650
/// `source` with each `#if`, `#elif`, `#else` and `#endif` line turned to spaces, or `None` when it holds none.
fn every_section(source: &[u8]) -> Option<Vec<u8>> {
    let mut sections: Option<Vec<u8>> = None;
    let mut start = 0;
    for line in source.split(|&byte| byte == b'\n') {
        if is_conditional(line) {
            sections.get_or_insert_with(|| source.to_vec())[start..start + line.len()].fill(b' ');
        }
        start += line.len() + 1;
    }
    sections
}

/// Whether `line` is an `#if`, `#elif`, `#else` or `#endif` directive that closes no string or comment.
fn is_conditional(line: &[u8]) -> bool {
    let Some(directive) = line.trim_ascii_start().strip_prefix(b"#") else {
        return false;
    };
    let directive = directive.trim_ascii_start();
    let word = directive
        .iter()
        .take_while(|byte| byte.is_ascii_alphabetic())
        .count();
    matches!(&directive[..word], b"if" | b"elif" | b"else" | b"endif")
        && !directive.contains(&b'"')
        && !directive.windows(2).any(|pair| pair == b"*/")
}

fn grammar() -> tree_sitter::Language {
    tree_sitter_c_sharp::LANGUAGE.into()
}

#[cfg(test)]
mod tests {
    use super::every_section;

    #[test]
    fn each_conditional_directive_line_turns_to_spaces_and_every_other_line_stays() {
        let source = "#if A\n  # elif B\r\n#else // c\n\t#endif\n#region R\n#ifdef X\n#if C */\n#endif\";\nx\n";
        let expected = [
            " ".repeat(5),
            " ".repeat(11),
            " ".repeat(10),
            " ".repeat(7),
            "#region R".to_owned(),
            "#ifdef X".to_owned(),
            "#if C */".to_owned(),
            "#endif\";".to_owned(),
            "x".to_owned(),
            String::new(),
        ]
        .join("\n");

        assert_eq!(
            every_section(source.as_bytes()),
            Some(expected.into_bytes())
        );
    }

    #[test]
    fn a_source_without_a_conditional_directive_is_not_copied() {
        assert_eq!(every_section(b"#region R\nclass A {}\n#endregion\n"), None);
    }
}
