//! Whether a method or a property overrides or implements a parent's member of its name, read from the two
//! declarations' signatures.

// constraint: only a method declared `override` overrides a class's method, and one of the same signature without it
// hides the inherited method, C# standard `classes.md`:3092; `override` is a keyword, `lexical-structure.md`:612; a
// property overrides one of its name, `classes.md`:4553, and may narrow its type, :4557, which Roslyn's
// `CSharpOverrideComparer` does not compare, `MemberSignatureComparer.cs`:178-181
/// Whether the member `member` spells is declared `override` and stands for the class's member `parent` spells: a
/// property for a property, whatever their types, and a method for one of its signature, as [`implements`] reads the
/// two, each of the access an override of the other keeps. An explicit implementation of an interface's member is no
/// parent.
pub(crate) fn overrides(member: &str, parent: &str) -> bool {
    is_declared(member, "override")
        && stands_for(member, parent, |_, _| true)
        && keeps_access(member, parent)
}

// constraint: an override has the access of the member it overrides, but for a `protected internal` one of another
// assembly, which it overrides as `protected`, C# standard `classes.md`:2981 and 4557; a `private` member, a class's
// where it writes no access, is overridden by none, nor an `internal` one by another assembly's, :2967
/// Whether an override may declare the access of `member` where the member it overrides declares that of `parent`.
fn keeps_access(member: &str, parent: &str) -> bool {
    let access = |signature| {
        let head = declared_head(signature).unwrap_or_default();
        ["public", "protected", "internal", "private"].map(|word| word_at(head, word).is_some())
    };
    let (own, parent) = (access(member), access(parent));
    let is_private = matches!(parent, [false, false, false, _]);
    let (protected, protected_internal) = ([false, true, false, false], [false, true, true, false]);
    (own == parent && !is_private) || (own == protected && parent == protected_internal)
}

/// Whether `member` and `other`, two members of one name, have as many type parameters and write the passing modes and
/// the types of their parameters alike. [`overrides`] and [`implements`] read two signatures as one where these differ
/// by a type parameter, a namespace or a `?`, and so may be two.
pub(crate) fn are_written_alike(member: &str, other: &str) -> bool {
    match (signature(member), signature(other)) {
        (Some((own_arity, own)), Some((arity, list))) => {
            own_arity == arity && listed(own).map(parameter).eq(listed(list).map(parameter))
        }
        (None, None) => true,
        _ => false,
    }
}

/// Whether the declaration `signature` spells carries the modifier `modifier`, a word of its head after its
/// attributes and before its parameter list or, for a property, before its accessors.
pub(crate) fn is_declared(signature: &str, modifier: &str) -> bool {
    declared_head(signature).is_some_and(|declared| word_at(declared, modifier).is_some())
}

/// The byte offset of the first `word` of `text` that is a word of its own, not a part of one nor `@word`.
fn word_at(text: &str, word: &str) -> Option<usize> {
    let is_part = |c: char| is_name_char(c) || c == '@';
    (text.match_indices(word).map(|(at, _)| at))
        .find(|&at| !text[..at].ends_with(is_part) && !text[at + word.len()..].starts_with(is_part))
}

/// The text of the declaration `signature` spells after its attributes and before its parameter list or, for a
/// property, before its accessors.
fn declared_head(signature: &str) -> Option<&str> {
    let head = without_attributes(signature);
    property_head(head).or_else(|| opener(head).map(|open| &head[..open]))
}

// constraint: an event implements only an event of its name and type, and a property a property, C# standard
// `interfaces.md`:1153-1154; `event` is a keyword, `lexical-structure.md`:607
/// The type of the property `signature` spells, or `None` where it spells a method, a field or an event.
fn property_type(signature: &str) -> Option<&str> {
    let head = property_head(without_attributes(signature))
        .filter(|_| !is_declared(signature, "event"))?;
    type_before_name(head)
}

/// The type of the field, the property or the event `signature` spells.
pub(crate) fn type_declared(signature: &str) -> Option<&str> {
    let head = without_attributes(signature);
    let head = property_head(head).unwrap_or_else(|| head.split('=').next().unwrap_or(head));
    type_before_name(head)
}

/// The type a declaration `head` writes before its name.
fn type_before_name(head: &str) -> Option<&str> {
    let words = split_top_level(head, char::is_whitespace).filter(|word| !word.is_empty());
    let (ty, _name) = words.fold((None, None), |(_, last), word| (last, Some(word)));
    ty
}

/// The modifiers, the type and the name of the property `head` declares: the text before its accessors' `{` or its
/// `=>`, where no parameter list and no field's `=` comes first.
fn property_head(head: &str) -> Option<&str> {
    let end = head.find('{').into_iter().chain(head.find("=>")).min()?;
    let declared = &head[..end];
    let is_a_property = opener(head).is_none_or(|open| open > end) && !declared.contains('=');
    is_a_property.then_some(declared)
}

// constraint: a method overrides, or implements, a parent's method of its name only with the same signature: the
// number of type parameters and the type and passing mode of each parameter, not the return type, the parameter
// names, the `params`, `scoped` or `this` modifiers or a default value, C# standard `basic-concepts.md` 7.6 and
// `classes.md` 15.6.5
/// Whether the method `member` spells has the signature of the parent's method `parent` spells: the same count of
/// type parameters and parameters, each of one passing mode and of one type, a type read without its spaces, its
/// namespace qualifiers and its nullable `?` and a predefined type's keyword read as its `System` type, `int` as
/// `Int32`, and a name of the parent's that reads as a type parameter, `T`, or `T` and a word, `TItem`, standing for
/// any type, both or neither declared `static` and `member` not declared `protected`. A property implements a property
/// of its type, read as a parameter's is. An explicit implementation, `object ISlot.Value`, implements a member of an
/// interface of the name it writes alone, `interface` being the name of `parent`'s. A signature this cannot read
/// implements nothing.
pub(crate) fn implements(member: &str, parent: &str, interface: &str) -> bool {
    // constraint: interface mapping takes no member that is not public, C# standard `interfaces.md`:1124 and 1160 and
    // Roslyn `src/Compilers/CSharp/Portable/Symbols/TypeSymbol.cs`:2268; of the members the walk marks as exported,
    // `protected` alone tells one that is not
    !is_declared(member, "protected")
        && explicit_interface(member).is_none_or(|written| names(written, interface))
        && stands_for(member, parent, same_type)
}

// constraint: an explicit interface member implementation names the interface that declares the member it implements,
// not one that inherits it, C# standard `interfaces.md`:814 and 937, and implements that member alone, :1123, as
// Roslyn's `FindExplicitlyImplementedMember` looks the member up in that interface,
// `src/Compilers/CSharp/Portable/Symbols/Source/ExplicitInterfaceHelpers.cs`:260
/// The text that ends in the interface the explicit implementation `signature` spells names before its member's name,
/// `object Fx.ISlot<int>` for `object Fx.ISlot<int>.Value` and `T IAdd<T>` for `T IAdd<T>.operator +`, or `None` for
/// any other member.
fn explicit_interface(signature: &str) -> Option<&str> {
    let declared = declared_head(signature)?;
    let before_name = word_at(declared, "operator").map_or_else(
        || {
            let (named, _) = without_type_arguments(declared);
            named.trim_end_matches(|c| is_name_char(c) || c == '@')
        },
        |operator| &declared[..operator],
    );
    before_name.trim_end().strip_suffix('.')
}

/// Whether `signature` spells an explicit implementation, which names the interface that declares its member.
pub(crate) fn is_explicit(signature: &str) -> bool {
    explicit_interface(signature).is_some()
}

/// Whether the text `written` ends in a type of the name `interface`, as the walk names a type: its last name, and
/// after a backtick the count of its type arguments where it writes some.
fn names(written: &str, interface: &str) -> bool {
    let (written, arguments) = without_type_arguments(written);
    let last = written
        .rsplit(|c: char| !is_name_char(c) && c != '@')
        .next();
    let (name, arity) = interface.split_once('`').unwrap_or((interface, "0"));
    last.map(|last| last.trim_start_matches('@')) == Some(name.trim_start_matches('@'))
        && arity.parse() == Ok(arguments)
}

/// Whether `member` stands for `parent` as [`implements`] reads two methods, two properties taken by whether
/// `takes_type` takes their types.
fn stands_for(member: &str, parent: &str, takes_type: impl Fn(&str, &str) -> bool) -> bool {
    // constraint: a member implements an interface's member only where both or neither are static, Roslyn
    // `src/Compilers/CSharp/Portable/Symbols/TypeSymbol.cs`:2268, since a static abstract interface member takes a
    // static implementation; `static` is a keyword, C# standard `lexical-structure.md`:614
    if is_declared(member, "static") != is_declared(parent, "static") {
        return false;
    }
    if let Some((own, parent)) = property_type(member).zip(property_type(parent)) {
        return takes_type(own, parent);
    }
    let (Some((own_arity, own)), Some((parent_arity, parents))) =
        (signature(member), signature(parent))
    else {
        return false;
    };
    if own_arity != parent_arity {
        return false;
    }
    let (mut own, mut parents) = (listed(own), listed(parents));
    loop {
        match (own.next().map(parameter), parents.next().map(parameter)) {
            (None, None) => return true,
            (Some(Some((own_mode, own))), Some(Some((parent_mode, parent))))
                if own_mode == parent_mode && same_type(own, parent) => {}
            _ => return false,
        }
    }
}

/// The parameters of the parameter list `list`.
fn listed(list: &str) -> impl Iterator<Item = &str> {
    top_level(list).filter(|parameter| !parameter.trim().is_empty())
}

// constraint: a parent's method is overridden by the signature it has after substitution of the type arguments the
// overriding class gives its parent, C# standard `classes.md` 15.6.5; a method's signature does not name its class's
// type parameters, which are most often `T` or `T` and a word, `TKey`, a shape no type declared in jellyfin,
// Newtonsoft.Json or dagor has
/// Whether the type `own` is the type `parent`, a type parameter of `parent` taking a name and its type arguments.
fn same_type(own: &str, parent: &str) -> bool {
    let (mut own, mut parent) = (tokens(own), tokens(parent));
    loop {
        match (own.next(), parent.next()) {
            (None, None) => return true,
            (Some(own_token), Some(parent_token)) if own_token == parent_token => {}
            (Some(own_token), Some(parent_token))
                if is_type_parameter(parent_token) && is_name(own_token) =>
            {
                if own.peek() == Some(&"<") {
                    skip_type_arguments(&mut own);
                }
            }
            _ => return false,
        }
    }
}

/// Takes the type arguments, `<` to its `>`, that open `tokens`.
fn skip_type_arguments<'t>(tokens: &mut impl Iterator<Item = &'t str>) {
    let mut depth = 0_usize;
    for token in tokens {
        match token {
            "<" => depth += 1,
            ">" => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 {
            return;
        }
    }
}

/// The names and the punctuation of a type as a signature reads it: without spaces, the nullable `?`, the prefix `@` of
/// a name, and the namespace or the alias that qualifies one, `System.` or `global::`, and a predefined type's keyword
/// read as the `System` type it stands for.
pub(crate) fn tokens(text: &str) -> std::iter::Peekable<impl Iterator<Item = &str>> {
    let is_part = |c: char| is_name_char(c) || c == '@';
    let mut rest = text;
    std::iter::from_fn(move || {
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '?');
            let first = rest.chars().next()?;
            if !is_part(first) {
                let (token, after) = rest.split_at(first.len_utf8());
                rest = after;
                return Some(token);
            }
            let (name, after) =
                rest.split_at(rest.find(|c: char| !is_part(c)).unwrap_or(rest.len()));
            let after_qualifier = after.trim_start();
            if let Some(qualified) = after_qualifier
                .strip_prefix("::")
                .or_else(|| after_qualifier.strip_prefix('.'))
            {
                rest = qualified;
            } else {
                rest = after;
                return Some(system_type(name).trim_start_matches('@'));
            }
        }
    })
    .peekable()
}

// constraint: a predefined type's keyword is an alias of its `System` type, and `object` and `dynamic` are one type
// in a signature, C# standard `types.md` 8.2.3, 8.2.5 and 8.3.5, `basic-concepts.md` 7.5 and `conversions.md` 10.2.2
/// The name of the `System` type that the keyword `name` stands for, `Int32` for `int`, or `name` where it is none.
pub(crate) fn system_type(name: &str) -> &str {
    match name {
        "object" | "dynamic" => "Object",
        "string" => "String",
        "sbyte" => "SByte",
        "byte" => "Byte",
        "short" => "Int16",
        "ushort" => "UInt16",
        "int" => "Int32",
        "uint" => "UInt32",
        "nint" => "IntPtr",
        "nuint" => "UIntPtr",
        "long" => "Int64",
        "ulong" => "UInt64",
        "char" => "Char",
        "float" => "Single",
        "double" => "Double",
        "bool" => "Boolean",
        "decimal" => "Decimal",
        _ => name,
    }
}

pub(crate) fn is_type_parameter(name: &str) -> bool {
    let mut rest = name.chars().skip(1);
    name.starts_with('T')
        && match (rest.next(), rest.next()) {
            (None, _) => true,
            (Some(capital), Some(small)) => capital.is_uppercase() && small.is_lowercase(),
            (Some(_), None) => false,
        }
}

fn is_name(token: &str) -> bool {
    token.chars().next().is_some_and(is_name_char)
}

pub(crate) fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The count of type parameters `signature` declares and the text of its parameter list.
fn signature(signature: &str) -> Option<(usize, &str)> {
    let head = without_attributes(signature);
    let open = opener(head)?;
    let close = open + closer(&head[open..])?;
    let (_, type_parameters) = without_type_arguments(&head[..open]);
    Some((type_parameters, &head[open + 1..close]))
}

/// `text` without the type parameters or arguments, `<K, V>`, that end it, and their count.
pub(crate) fn without_type_arguments(text: &str) -> (&str, usize) {
    let text = text.trim_end();
    (text.strip_suffix('>'))
        .and_then(|before| {
            let start = opener_of_angles(before)?;
            Some((
                before[..start].trim_end(),
                top_level(&before[start + 1..]).count(),
            ))
        })
        .unwrap_or((text, 0))
}

/// The text after the attribute sections that open `text`.
fn without_attributes(text: &str) -> &str {
    let mut rest = text.trim_start();
    while rest.starts_with('[') {
        let Some(end) = closer(rest) else {
            return rest;
        };
        rest = rest[end + 1..].trim_start();
    }
    rest
}

/// The byte offset of the `(` or the indexer's `[` that opens the parameter list: the first bracket outside angle
/// brackets that ends the declaration's head, since a tuple or an array the method returns is followed by more of it.
fn opener(head: &str) -> Option<usize> {
    let mut angles = 0_usize;
    let mut at = 0;
    while let Some(c) = head[at..].chars().next() {
        match c {
            '<' => angles += 1,
            '>' => angles = angles.saturating_sub(1),
            '(' | '[' if angles == 0 => {
                let close = at + closer(&head[at..])?;
                if ends_the_head(&head[close + 1..]) {
                    return Some(at);
                }
                at = close + 1;
                continue;
            }
            _ => {}
        }
        at += c.len_utf8();
    }
    None
}

/// Whether `rest`, the text after a bracket, ends a declaration's head: nothing, a constraint clause, a constructor
/// initializer or an arrow, and no name, bracket, `?`, `*` or `.` of a type the bracket is part of.
fn ends_the_head(rest: &str) -> bool {
    let rest = rest.trim_start();
    rest.strip_prefix("where")
        .is_some_and(|after| !after.starts_with(is_name_char))
        || rest
            .chars()
            .next()
            .is_none_or(|c| !is_name_char(c) && !matches!(c, '[' | '(' | '?' | '*' | '.'))
}

/// The byte offset of the `<` that the `>` ending `text` closes.
fn opener_of_angles(text: &str) -> Option<usize> {
    let mut depth = 1_usize;
    for (at, c) in text.char_indices().rev() {
        match c {
            '>' => depth += 1,
            '<' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// The byte offset of the bracket that closes the one opening `text`.
fn closer(text: &str) -> Option<usize> {
    let mut depth = 0_usize;
    for (at, c) in text.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// The parts of `list` its top-level commas part.
pub(crate) fn top_level(list: &str) -> impl Iterator<Item = &str> {
    split_top_level(list, |c| c == ',')
}

/// The parts of `text` that each character outside brackets that `separates` parts.
fn split_top_level(text: &str, separates: impl Fn(char) -> bool) -> impl Iterator<Item = &str> {
    let mut depth = 0_usize;
    text.split(move |c: char| {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth == 0 && separates(c)
    })
}

/// The passing mode of `parameter`, `ref`, `out`, `in` or empty, and its type, read without its name and its default
/// value.
fn parameter(parameter: &str) -> Option<(&str, &str)> {
    let parameter = without_attributes(parameter);
    let parameter = top_level_before(parameter, '=').trim_end();
    let mut mode = "";
    let mut rest = parameter;
    while let Some((word, after)) = rest.split_once(char::is_whitespace) {
        match word {
            "ref" | "out" | "in" => mode = word,
            "this" | "params" | "scoped" | "readonly" => {}
            _ => break,
        }
        rest = after.trim_start();
    }
    let name_at = rest.rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == '@'))?;
    Some((mode, &rest[..=name_at]))
}

/// The text of `text` before its first top-level `separator`.
fn top_level_before(text: &str, separator: char) -> &str {
    let mut depth = 0_usize;
    for (at, c) in text.char_indices() {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth = depth.saturating_sub(1),
            _ if c == separator && depth == 0 => return &text[..at],
            _ => {}
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::{are_written_alike, is_explicit, overrides};

    /// Whether `member` implements `parent`, a member of the interface `IRunner`.
    fn implements(member: &str, parent: &str) -> bool {
        super::implements(member, parent, "IRunner")
    }

    #[test]
    fn only_a_method_declared_override_overrides_a_class_s_method_of_its_signature() {
        let parent = "public virtual void Run(int at)";

        assert!(overrides("public override void Run(int at)", parent));
        assert!(overrides(
            "[Note(\"x\")]\npublic sealed override void Run(Int32 step)",
            parent
        ));
        assert!(!overrides("public override void Run(string at)", parent));
        assert!(!overrides(
            "public void @override(int at)",
            "public virtual void @override(int at)"
        ));
        for hiding in [
            "public void Run(int at)",
            "public new void Run(int at)",
            "public new virtual void Run(int at)",
            "[Note(\"override\")] public void Run(int at)",
            "void IRunner.Run(int at)",
        ] {
            assert!(!overrides(hiding, parent), "{hiding} hides Run");
            assert!(implements(hiding, parent), "{hiding} has Run's signature");
        }
        assert!(!overrides(
            "public override void Run(int at)",
            "void IRunner.Run(int at)"
        ));
        for hiding in [
            "public static void Run(int at)",
            "public new static void Run(int at)",
        ] {
            assert!(!overrides(hiding, parent), "{hiding} hides Run");
        }
    }

    #[test]
    fn two_members_are_written_alike_where_their_type_parameters_and_parameters_are() {
        let member = "public virtual void Go(ref Fx.Key key, List<int> of)";
        for alike in [
            "public new virtual void Go(ref Fx.Key other, List<int> all = null)",
            "void IRunner.Go(ref Fx.Key key, List<int> of)",
        ] {
            assert!(are_written_alike(alike, member), "{alike}");
        }
        for other in [
            "public virtual void Go(ref Key key, List<int> of)",
            "public virtual void Go(ref Fx.Key? key, List<int> of)",
            "public virtual void Go(ref T key, List<int> of)",
            "public virtual void Go(Fx.Key key, List<int> of)",
            "public virtual void Go<T>(ref Fx.Key key, List<int> of)",
        ] {
            assert!(!are_written_alike(other, member), "{other}");
        }
        assert!(are_written_alike(
            "public new virtual long Size => …",
            "public virtual int Size { get; }"
        ));
    }

    #[test]
    fn an_explicit_implementation_writes_its_interface_before_its_name() {
        for explicit in [
            "void IRunner.Go(int at)",
            "Fx.Size Fx.IBox<Fx.Key>.Size => …",
            "static T IAdd<T>.operator +(T a, T b)",
        ] {
            assert!(is_explicit(explicit), "{explicit}");
        }
        for other in [
            "public Fx.Size Go(Fx.Key at)",
            "Fx.Size Size => IRunner.Size",
        ] {
            assert!(!is_explicit(other), "{other}");
        }
    }

    #[test]
    fn an_override_keeps_the_access_of_the_member_it_overrides() {
        for (own, parent, keeps) in [
            ("public", "public", true),
            ("public", "internal", false),
            ("public", "protected", false),
            ("public", "", false),
            ("internal", "internal", true),
            ("internal", "public", false),
            ("internal", "private", false),
            ("internal", "", false),
            ("protected", "protected", true),
            ("protected", "protected internal", true),
            ("protected internal", "internal protected", true),
            ("protected internal", "protected", false),
            ("private", "private", false),
            ("", "", false),
            ("protected", "internal", false),
            ("protected", "private protected", false),
            ("private protected", "protected private", true),
        ] {
            let overrides = |spelled: &str| {
                overrides(
                    &format!("{own} override {spelled}"),
                    &format!("{parent} new virtual {spelled}"),
                )
            };
            assert_eq!(overrides("void Go(int at)"), keeps, "{own} over {parent}");
            assert_eq!(overrides("int Size => …"), keeps, "{own} over {parent}");
        }
    }

    #[test]
    fn an_explicit_implementation_implements_a_member_of_the_interface_it_names_alone() {
        let go = "void Go(int at)";
        for (own, interface) in [
            ("void ILeft.Go(int at)", "ILeft"),
            ("async void global::Fx.App.ILeft.Go(int at)", "ILeft"),
            ("void @ILeft . Go (int at)", "ILeft"),
            ("void Outer<int>.ILeft.Go(int at)", "ILeft"),
            ("void ILeft<Fx.Key, List<Fx.Item>>.Go(int at)", "ILeft`2"),
        ] {
            assert!(super::implements(own, go, interface), "{own}");
            for other in ["IRight", "ILeft`1", "Left", "Go"] {
                assert!(!super::implements(own, go, other), "{own} of {other}");
            }
        }
        assert!(super::implements(
            "Fx.Result<T> ILeft<T>.Load<U>(U key) where U : Fx.IKey",
            "Fx.Result<T> Load<U>(U key)",
            "ILeft`1"
        ));
        assert!(super::implements(
            "(int, Fx.B) ILeft.this[int at] { get {…} }",
            "(int, Fx.B) this[int at] { get; }",
            "ILeft"
        ));
        let size = "Fx.Size Size { get; }";
        let own = "Fx.Size Fx.ILeft.Size => …";
        assert!(super::implements(own, size, "ILeft"));
        assert!(!super::implements(own, size, "IRight"));
        for (own, parent) in [
            (
                "static T ILeft<T>.operator +(T a, T b)",
                "static abstract T operator +(T a, T b)",
            ),
            (
                "static explicit ILeft<T>.operator Fx.Key(T a)",
                "static abstract explicit operator Fx.Key(T a)",
            ),
        ] {
            assert!(super::implements(own, parent, "ILeft`1"), "{own}");
            assert!(!super::implements(own, parent, "IRight`1"), "{own}");
        }
        for implicit in [
            "public Fx.Result<Fx.Item> Go(int at)",
            "public Fx.Item[] Go(int at)",
            "public void Go(int at)",
        ] {
            assert!(super::implements(implicit, go, "IRight"), "{implicit}");
        }
    }

    #[test]
    fn a_protected_member_implements_nothing() {
        for own in ["protected", "protected internal", "protected virtual"] {
            assert!(
                !implements(&format!("{own} void Go(int at)"), "void Go(int at)"),
                "{own}"
            );
            assert!(
                !implements(&format!("{own} int Size => …"), "int Size { get; }"),
                "{own}"
            );
        }
    }

    #[test]
    fn a_static_method_implements_only_a_static_interface_method() {
        assert!(!implements(
            "public static void Go(int at)",
            "void Go(int at)"
        ));
        assert!(!implements(
            "public void Go(int at)",
            "static abstract void Go(int at)"
        ));
        assert!(implements(
            "public static void Go(int at)",
            "static abstract void Go(int at)"
        ));
        assert!(implements(
            "[Fast] static public void Go(int at)",
            "public static virtual void Go(int at)"
        ));
    }

    #[test]
    fn a_method_overrides_the_parent_s_method_of_its_parameter_types_and_no_other_overload() {
        let parent_int = "public virtual void WriteValue(int value)";
        let parent_string = "public virtual void WriteValue(string? value)";

        assert!(implements(
            "public override void WriteValue(int v)",
            parent_int
        ));
        assert!(implements(
            "[CLSCompliant(false)]\npublic override void WriteValue(string value)",
            parent_string
        ));
        assert!(!implements(
            "public override void WriteValue(int value)",
            parent_string
        ));
    }

    #[test]
    fn names_defaults_modifiers_and_qualifiers_are_no_part_of_a_signature() {
        assert!(implements(
            "public Task<T> Load<T>(System.IO.Stream input, params object[] rest)",
            "Task<T> Load<U>(Stream stream, object[] values = null)",
        ));
        assert!(implements(
            "void Fx.IRunner.Read(ref int at)",
            "void Read(ref int position)"
        ));
        assert!(!implements(
            "void Read(out int at)",
            "void Read(int position)"
        ));
        assert!(!implements("void Read<T>(int at)", "void Read(int at)"));
        assert!(!implements(
            "void Read(Dictionary<string, int> map)",
            "void Read(Dictionary<int, int> map)"
        ));
    }

    #[test]
    fn the_prefix_of_a_verbatim_identifier_is_no_part_of_a_type_s_name() {
        assert!(implements(
            "public void Take(@Key key, List<Fx.@Item> items)",
            "void Take(Fx.Key @key, List<Item> items)"
        ));
        assert!(!implements(
            "public void Take(@string value)",
            "void Take(string value)"
        ));
    }

    #[test]
    fn a_type_parameter_of_the_parent_stands_for_the_type_argument_that_takes_its_place() {
        assert!(!implements(
            "void Show(Guide guide)",
            "void Show(TVGuide guide)"
        ));
        let parent =
            "protected virtual void Merge(Result<TItemType> source, TItemType[] items, T one)";

        assert!(overrides(
            "protected override void Merge(Result<Book> source, Book[] items, List<int> one)",
            parent
        ));
        assert!(!overrides(
            "protected override void Merge(Outcome<Book> source, Book[] items, List<int> one)",
            parent
        ));
        assert!(!implements(
            "void Take(Tree tree)",
            "void Take(Track track)"
        ));
    }

    #[test]
    fn a_predefined_type_s_keyword_is_the_system_type_it_stands_for() {
        assert!(implements(
            "public async Task Drop(string key)",
            "Task Drop(String key)"
        ));
        assert!(implements(
            "public void Note(Int32 count, Single at, ref Point point)",
            "void Note(int count, float at, ref Point point)"
        ));
        assert!(implements(
            "Task<Dictionary<String, Int32>> Load(ICollection<string> ids, System.Boolean all, Object? tag)",
            "Task<Dictionary<string, int>> Load(ICollection<String> ids, bool all, dynamic tag)"
        ));
        assert!(!implements(
            "void Take(int value)",
            "void Take(Int64 value)"
        ));
        assert!(!implements(
            "void Take(string value)",
            "void Take(Object value)"
        ));
        for (keyword, system) in [
            ("object", "Object"),
            ("dynamic", "Object"),
            ("string", "String"),
            ("sbyte", "SByte"),
            ("byte", "Byte"),
            ("short", "Int16"),
            ("ushort", "UInt16"),
            ("int", "Int32"),
            ("uint", "UInt32"),
            ("nint", "IntPtr"),
            ("nuint", "UIntPtr"),
            ("long", "Int64"),
            ("ulong", "UInt64"),
            ("char", "Char"),
            ("float", "Single"),
            ("double", "Double"),
            ("bool", "Boolean"),
            ("decimal", "Decimal"),
        ] {
            assert!(
                implements(
                    &format!("void Take({keyword} value)"),
                    &format!("void Take(System.{system} value)")
                ),
                "{keyword} is System.{system}"
            );
        }
    }

    #[test]
    fn only_a_property_declared_override_overrides_a_class_s_property() {
        let parent = "public virtual object Value { get {…} set {…} }";

        assert!(overrides("public override object Value => …", parent));
        assert!(overrides(
            "[Note(\"x\")] public sealed override string Value { get {…} }",
            parent
        ));
        for hiding in [
            "public object Value => …",
            "public new virtual object Value { get {…} }",
            "[Note(\"override\")] public object Value { get {…} }",
            "public object @override { get {…} }",
        ] {
            assert!(!overrides(hiding, parent), "{hiding} hides Value");
        }
        assert!(!overrides(
            "public override object Value => …",
            "object IRunner.Value => …"
        ));
        assert!(!overrides(
            "public override object Value()",
            "public object Value { get; }"
        ));
    }

    #[test]
    fn a_property_implements_an_interface_s_property_of_its_type() {
        let parent = "Dictionary<string, int>? Sizes { get; }";

        for own in [
            "public Dictionary<String, Int32> Sizes => …",
            "public Dictionary<string, int> Sizes { get; } = new();",
            "Dictionary<string, int> IRunner.Sizes { get {…} }",
            "public virtual System.Collections.Generic.Dictionary<string,int> Sizes\n{\n    get;\n}",
        ] {
            assert!(implements(own, parent), "{own}");
        }
        for own in [
            "public Dictionary<string, long> Sizes => …",
            "public static Dictionary<string, int> Sizes => …",
            "public Dictionary<string, int> Sizes = …",
            "public Dictionary<string, int> Sizes() => …",
        ] {
            assert!(!implements(own, parent), "{own}");
        }
        assert!(implements(
            "public (int X, int Y)[] Points { get {…} }",
            "(int X, int Y)[] Points { get; }"
        ));
        assert!(implements(
            "public static int Count => …",
            "static abstract int Count { get; }"
        ));
        assert!(implements(
            "public string Value => …",
            "T Value { get; set; }"
        ));
        assert!(
            !implements("public Box Test = new Box { Size = 1 };", "T Test { get; }"),
            "a field implements no property"
        );
        let event = "public event Action Changed { add {…} remove {…} }";
        let property = "public Action Changed { get {…} }";
        assert!(!implements(event, property) && !implements(property, event));
    }

    #[test]
    fn a_tuple_or_an_array_the_method_returns_is_no_part_of_its_parameters() {
        let parent = "public virtual (int x, int y) Move(int by)";

        assert!(implements(
            "public override (int x, int y) Move(int step)",
            parent
        ));
        assert!(!implements(
            "public new (int x, int y) Move(string by)",
            parent
        ));
        assert!(!implements(
            "public override byte[] Read(string path)",
            "public virtual byte[] Read(int at)"
        ));
        assert!(implements(
            "public override T[]? Read<T>(int at) where T : new()",
            "public virtual T[]? Read<T>(int index) where T : new()"
        ));
        assert!(implements(
            "public override int this[int at]",
            "public virtual int this[int index]"
        ));
    }
}
