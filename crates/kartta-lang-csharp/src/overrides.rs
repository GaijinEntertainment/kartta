//! Whether a method overrides or implements a parent's method of its name, read from the two declarations' signatures.

// constraint: only a method declared `override` overrides a class's method, and one of the same signature without it
// hides the inherited method, C# standard `classes.md`:3092; `override` is a keyword, `lexical-structure.md`:612
/// Whether the method `method` spells is declared `override` and has the signature of the class's method `parent`
/// spells, as [`implements`] reads the two.
pub(crate) fn overrides(method: &str, parent: &str) -> bool {
    is_declared(method, "override") && implements(method, parent)
}

/// Whether the declaration `signature` spells carries the modifier `modifier`, a word of its head before its
/// parameter list and after its attributes.
fn is_declared(signature: &str, modifier: &str) -> bool {
    let head = without_attributes(signature);
    opener(head).is_some_and(|open| {
        head[..open]
            .split(|c: char| !is_name_char(c) && c != '@')
            .any(|word| word == modifier)
    })
}

// constraint: a method overrides, or implements, a parent's method of its name only with the same signature: the
// number of type parameters and the type and passing mode of each parameter, not the return type, the parameter
// names, the `params`, `scoped` or `this` modifiers or a default value, C# standard `basic-concepts.md` 7.6 and
// `classes.md` 15.6.5
/// Whether the method `method` spells has the signature of the parent's method `parent` spells: the same count of
/// type parameters and parameters, each of one passing mode and of one type, a type read without its spaces, its
/// namespace qualifiers and its nullable `?` and a predefined type's keyword read as its `System` type, `int` as
/// `Int32`, and a name of the parent's that reads as a type parameter, `T`, or `T` and a word, `TItem`, standing for
/// any type, and both or neither declared `static`. A signature this cannot read implements nothing.
pub(crate) fn implements(method: &str, parent: &str) -> bool {
    // constraint: a member implements an interface's member only where both or neither are static, Roslyn
    // `src/Compilers/CSharp/Portable/Symbols/TypeSymbol.cs`:2268, since a static abstract interface member takes a
    // static implementation; `static` is a keyword, C# standard `lexical-structure.md`:614
    if is_declared(method, "static") != is_declared(parent, "static") {
        return false;
    }
    let (Some((own_arity, own)), Some((parent_arity, parents))) =
        (signature(method), signature(parent))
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

/// The names and the punctuation of a type as a signature reads it: without spaces, the nullable `?`, and the
/// namespace or the alias that qualifies a name, `System.` or `global::`, and a predefined type's keyword read as the
/// `System` type it stands for.
pub(crate) fn tokens(text: &str) -> std::iter::Peekable<impl Iterator<Item = &str>> {
    let mut rest = text;
    std::iter::from_fn(move || {
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '?');
            let first = rest.chars().next()?;
            if !is_name_char(first) {
                let (token, after) = rest.split_at(first.len_utf8());
                rest = after;
                return Some(token);
            }
            let (name, after) =
                rest.split_at(rest.find(|c: char| !is_name_char(c)).unwrap_or(rest.len()));
            let after_qualifier = after.trim_start();
            if let Some(qualified) = after_qualifier
                .strip_prefix("::")
                .or_else(|| after_qualifier.strip_prefix('.'))
            {
                rest = qualified;
            } else {
                rest = after;
                return Some(system_type(name));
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

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The count of type parameters `signature` declares and the text of its parameter list.
fn signature(signature: &str) -> Option<(usize, &str)> {
    let head = without_attributes(signature);
    let open = opener(head)?;
    let close = open + closer(&head[open..])?;
    let type_parameters = head[..open]
        .trim_end()
        .strip_suffix('>')
        .and_then(|before| {
            let start = opener_of_angles(before)?;
            Some(top_level(&before[start + 1..]).count())
        })
        .unwrap_or(0);
    Some((type_parameters, &head[open + 1..close]))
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
    let mut depth = 0_usize;
    list.split(move |c: char| {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth = depth.saturating_sub(1),
            _ => {}
        }
        c == ',' && depth == 0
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
    use super::{implements, overrides};

    #[test]
    fn only_a_method_declared_override_overrides_a_class_s_method_of_its_signature() {
        let parent = "public virtual void Run(int at)";

        assert!(overrides("public override void Run(int at)", parent));
        assert!(overrides(
            "[Note(\"x\")]\nprotected sealed override void Run(Int32 step)",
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
        for hiding in [
            "public static void Run(int at)",
            "public new static void Run(int at)",
        ] {
            assert!(!overrides(hiding, parent), "{hiding} hides Run");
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
            "void Fx.IReader.Read(ref int at)",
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
    fn a_type_parameter_of_the_parent_stands_for_the_type_argument_that_takes_its_place() {
        assert!(!implements(
            "void Show(Guide guide)",
            "void Show(TVGuide guide)"
        ));
        let parent =
            "protected virtual void Merge(Result<TItemType> source, TItemType[] items, T one)";

        assert!(implements(
            "protected override void Merge(Result<Book> source, Book[] items, List<int> one)",
            parent
        ));
        assert!(!implements(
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
