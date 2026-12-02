//! Whether a Java or Kotlin method overrides a parent's method of its name, read from the two declarations'
//! signatures.

use crate::arguments::{KOTLIN_NAMES, named_as_a_variable};

/// Java's primitive types, each beside the class that boxes it.
const BOXED: &[(&str, &str)] = &[
    ("int", "Integer"),
    ("long", "Long"),
    ("short", "Short"),
    ("byte", "Byte"),
    ("char", "Character"),
    ("boolean", "Boolean"),
    ("float", "Float"),
    ("double", "Double"),
];

/// Kotlin's arrays of a primitive type, each beside the Java primitive type of an element.
const PRIMITIVE_ARRAYS: &[(&str, &str)] = &[
    ("IntArray", "int"),
    ("LongArray", "long"),
    ("ShortArray", "short"),
    ("ByteArray", "byte"),
    ("CharArray", "char"),
    ("BooleanArray", "boolean"),
    ("FloatArray", "float"),
    ("DoubleArray", "double"),
];

/// Kotlin's primitive types, each read as either the Java primitive or its box, since the Kotlin specification names no
/// Java type for them.
const KOTLIN_PRIMITIVES: &[&str] = &[
    "Int", "Long", "Short", "Byte", "Char", "Boolean", "Float", "Double",
];

/// The names of Kotlin's function types by their count of parameters, a receiver among them, Kotlin specification
/// `type-system.md`:808-828; a function type of more parameters reads as `FunctionN`.
const FUNCTIONS: [&str; 23] = [
    "Function0",
    "Function1",
    "Function2",
    "Function3",
    "Function4",
    "Function5",
    "Function6",
    "Function7",
    "Function8",
    "Function9",
    "Function10",
    "Function11",
    "Function12",
    "Function13",
    "Function14",
    "Function15",
    "Function16",
    "Function17",
    "Function18",
    "Function19",
    "Function20",
    "Function21",
    "Function22",
];

/// The words after which a `<` opens a method's type parameters rather than a type's arguments.
const MODIFIERS: &[&str] = &[
    "public",
    "protected",
    "private",
    "static",
    "final",
    "abstract",
    "synchronized",
    "native",
    "strictfp",
    "default",
    "fun",
];

// constraint: a method overrides a parent's only where the parent is neither private nor static and the method is not
// static, javac `Symbol.java`:2148-2187 (`overrides`, `isOverridableIn`) and `Check.java`:1774-1791, with parameter
// types equal to the parent's or to their erasure, `Types.java`:2822 (`isSubSignature`), a type variable's erasure
// being its upper bound's and an intersection's its first bound's, `Types.java`:2476-2477 and :2531-2533; a Kotlin
// function overrides only when it is marked `override` and its parameter types equal the parent's, Kotlin specification
// `inheritance.md`:52-61 and :88-92 and `declarations.md`:1023-1036
/// Whether the method `method` spells overrides the parent's method `parent` spells: neither is `private` or
/// `static`, a Kotlin function is marked `override`, and the two take as many parameters, an extension's receiver
/// first, each of one type read by its simple name without type arguments, Kotlin's name of a Java class read as the
/// Java class's, a Kotlin primitive type as a Java primitive or its box, a Kotlin function type as `FunctionN` of its
/// count of parameters and `Array<*>` as `Array<Any>`, the star standing for `out Any?` (Kotlin specification
/// `type-system.md`:501). A name of the parent's that holds no lower case letter reads as a type variable of a type
/// around it, by the convention of JLS 6.1, and stands for a type of as many array dimensions or more, but for no Java
/// primitive type of as many; a type variable a method declares reads as its erasure, its first bound or `Object`. A
/// pair whose parameter list this cannot find counts as overriding.
pub(crate) fn overrides(method: &str, parent: &str) -> bool {
    let (own, parent) = (tokens(method), tokens(parent));
    let (Some(own), Some(parent)) = (Declaration::read(&own), Declaration::read(&parent)) else {
        return true;
    };
    own.overridable
        && parent.overridable
        && !own.unmarked
        && own.parameters.len() == parent.parameters.len()
        && (own.parameters.iter().zip(&parent.parameters)).all(|(own, parent)| {
            (parent.variable
                && own.dimensions >= parent.dimensions
                && !(own.dimensions == parent.dimensions && own.is_of_a_java_primitive()))
                || own.dimensions == parent.dimensions
                    && parent.erasure.map_or_else(
                        || {
                            own.name == parent.name
                                || own.boxes(parent.name)
                                || parent.boxes(own.name)
                        },
                        |erasure| own.erasure.unwrap_or(own.name) == erasure,
                    )
        })
}

/// What [`overrides`] reads of a method's signature.
struct Declaration<'s> {
    /// Whether it is neither `private` nor `static`.
    overridable: bool,
    /// Whether it declares a Kotlin function, with `fun`, not marked `override`.
    unmarked: bool,
    /// The types of its parameters, an extension's receiver first.
    parameters: Vec<Erased<'s>>,
}

/// A parameter's type by its simple name, without its type arguments.
struct Erased<'s> {
    name: &'s str,
    dimensions: usize,
    /// Whether the name reads as a type variable of a type around the method, by the convention of JLS 6.1.
    variable: bool,
    /// The erasure of the type variable the method declares by the name: its first bound's simple name, or `Object`.
    erasure: Option<&'s str>,
    /// Whether a Kotlin declaration spells it as one of [`KOTLIN_PRIMITIVES`], which the name boxes.
    kotlin_primitive: bool,
}

impl Erased<'_> {
    /// Whether it, or each element where it is an array, is of a Java primitive type.
    fn is_of_a_java_primitive(&self) -> bool {
        !self.kotlin_primitive && BOXED.iter().any(|&(java, _)| java == self.name)
    }

    /// Whether this is a Kotlin primitive type that may stand for the Java primitive `primitive`.
    fn boxes(&self, primitive: &str) -> bool {
        self.kotlin_primitive && BOXED.contains(&(primitive, self.name))
    }
}

impl<'s> Declaration<'s> {
    /// The declaration `tokens` spell, `None` where they hold no parameter list.
    fn read(tokens: &[&'s str]) -> Option<Self> {
        let head = without_annotations(tokens);
        let mut angles = 0_usize;
        let open = head.iter().position(|&token| {
            match token {
                "<" => angles += 1,
                ">" => angles = angles.saturating_sub(1),
                _ => {}
            }
            token == "(" && angles == 0
        })?;
        let close = open + past_group(&head[open..])?;
        let variables: Vec<(&str, &str)> = (0..open)
            .filter(|&at| {
                head[at] == "<"
                    && at
                        .checked_sub(1)
                        .is_none_or(|before| MODIFIERS.contains(&head[before]))
            })
            .filter_map(|at| past_group(&head[at..]).map(|length| &head[at + 1..at + length - 1]))
            .flat_map(type_parameters)
            .collect();
        let words = &head[..open];
        let fun = words.iter().position(|&token| token == "fun");
        let receiver = fun
            .map(|fun| {
                let after = (head[fun + 1] == "<").then(|| past_group(&head[fun + 1..]));
                fun + 1 + after.flatten().unwrap_or(0)
            })
            .zip(open.checked_sub(2))
            .filter(|&(start, dot)| start < dot && head[dot] == ".")
            .map(|(start, dot)| &head[start..dot]);
        let parameters = receiver
            .into_iter()
            .chain(top_level(&head[open + 1..close - 1]).filter(|parameter| !parameter.is_empty()))
            .map(|parameter| erased(parameter, &variables, fun.is_some()))
            .collect();
        Some(Self {
            overridable: !words.contains(&"private") && !words.contains(&"static"),
            unmarked: fun.is_some() && !words.contains(&"override"),
            parameters,
        })
    }
}

/// The type parameters `list`, without its `<` and `>`, declares, each by its name beside its erasure: its first
/// bound's simple name, or `Object` where it writes none.
fn type_parameters<'s>(list: &[&'s str]) -> impl Iterator<Item = (&'s str, &'s str)> {
    top_level(list).filter_map(|parameter| {
        let at = (parameter.iter()).position(|word| {
            word.starts_with(is_word) && !matches!(*word, "in" | "out" | "reified")
        })?;
        let bound = (parameter
            .get(at + 1)
            .is_some_and(|&word| matches!(word, "extends" | ":")))
        .then(|| {
            (parameter[at + 2..].iter())
                .take_while(|&&token| !matches!(token, "<" | "&"))
                .filter(|token| token.starts_with(is_word))
                .last()
        })
        .flatten()
        .map_or("Object", |&bound| {
            (KOTLIN_NAMES.iter())
                .find(|&&(spelled, _)| spelled == bound)
                .map_or(bound, |&(_, java)| java)
        });
        Some((parameter[at], bound))
    })
}

/// The type a parameter `parameter` declares, Kotlin's `name: Type` or Java's `Type name`, as [`Erased`] reads it,
/// in a Kotlin declaration where `kotlin` says so.
fn erased<'s>(parameter: &[&'s str], variables: &[(&str, &'s str)], kotlin: bool) -> Erased<'s> {
    let parameter = &parameter[..at_top_level(parameter, "=").unwrap_or(parameter.len())];
    let (ty, dimensions) = at_top_level(parameter, ":").map_or_else(
        || java_parameter(parameter),
        |colon| {
            (
                &parameter[colon + 1..],
                usize::from(parameter[..colon].contains(&"vararg")),
            )
        },
    );
    erased_type(ty, dimensions, variables, kotlin)
}

/// The type a Java parameter `parameter`, `Type name`, declares, and the count of array dimensions it adds: a variable
/// arity parameter's, `Type... name`, and those written after its name, `Type name[]`.
fn java_parameter<'t, 's>(parameter: &'t [&'s str]) -> (&'t [&'s str], usize) {
    let name = (parameter.iter())
        .rposition(|token| token.starts_with(is_word))
        .filter(|&name| name > 0)
        .unwrap_or(parameter.len());
    let after = (parameter[name..].iter())
        .filter(|&&token| token == "[")
        .count();
    let ty = &parameter[..name];
    ty.strip_suffix(&[".", ".", "."])
        .map_or((ty, after), |ty| (ty, after + 1))
}

/// The type `ty` spells, with `dimensions` more than it writes, in a Kotlin declaration where `kotlin` says so.
fn erased_type<'s>(
    mut ty: &[&'s str],
    mut dimensions: usize,
    variables: &[(&str, &'s str)],
    kotlin: bool,
) -> Erased<'s> {
    while let Some(inner) = ty.strip_suffix(&["?"]).or_else(|| {
        (ty.first() == Some(&"(") && past_group(ty) == Some(ty.len())).then(|| &ty[1..ty.len() - 1])
    }) {
        ty = inner;
    }
    if let Some(name) = function_type(ty) {
        return Erased {
            name,
            dimensions,
            variable: false,
            erasure: None,
            kotlin_primitive: false,
        };
    }
    let mut name = "";
    let mut arguments: &[&str] = &[];
    let mut at = 0;
    while let Some(&token) = ty.get(at) {
        match token {
            "<" => {
                let end = at + past_group(&ty[at..]).unwrap_or(ty.len() - at);
                arguments = &ty[at + 1..end.saturating_sub(1).max(at + 1)];
                at = end;
                continue;
            }
            "[" => dimensions += 1,
            _ if token.starts_with(is_word) => name = token,
            _ => {}
        }
        at += 1;
    }
    if name == "Array" {
        let element = top_level(arguments).next().unwrap_or_default();
        let element = (element.iter())
            .position(|&token| !matches!(token, "in" | "out"))
            .map_or(element, |start| &element[start..]);
        let element = if element == ["*"] {
            &["Any"][..]
        } else {
            element
        };
        return erased_type(element, dimensions + 1, variables, false);
    }
    if let Some(&(_, element)) = PRIMITIVE_ARRAYS.iter().find(|&&(array, _)| array == name) {
        return Erased {
            name: element,
            dimensions: dimensions + 1,
            variable: false,
            erasure: None,
            kotlin_primitive: false,
        };
    }
    let erasure = (variables.iter())
        .find(|&&(variable, _)| variable == name)
        .map(|&(_, erasure)| erasure);
    let java = (KOTLIN_NAMES.iter())
        .find(|&&(spelled, _)| spelled == name)
        .map_or(name, |&(_, java)| java);
    Erased {
        name: java,
        dimensions,
        variable: erasure.is_none() && named_as_a_variable(name),
        erasure,
        kotlin_primitive: kotlin && KOTLIN_PRIMITIVES.contains(&name),
    }
}

/// The name of the Kotlin function type `ty` spells, `FunctionN` of its count of parameters, a receiver counted; `None`
/// where `ty` spells no function type.
fn function_type(ty: &[&str]) -> Option<&'static str> {
    let ty = ty.strip_prefix(&["suspend"]).unwrap_or(ty);
    let inputs = &ty[..at_top_level(ty, "-").filter(|&at| ty.get(at + 1) == Some(&">"))?];
    let open = (0..inputs.len())
        .find(|&at| inputs[at] == "(" && past_group(&inputs[at..]) == Some(inputs.len() - at))
        .unwrap_or_default();
    let parameters = (inputs.get(open + 1..inputs.len().saturating_sub(1))).map_or(0, |list| {
        top_level(list)
            .filter(|parameter| !parameter.is_empty())
            .count()
    });
    Some((FUNCTIONS.get(parameters + usize::from(open > 0)).copied()).unwrap_or("FunctionN"))
}

/// The parts of `tokens` that its commas outside brackets part.
fn top_level<'s, 't>(tokens: &'t [&'s str]) -> impl Iterator<Item = &'t [&'s str]> {
    let mut depth = 0_usize;
    let mut previous = "";
    tokens.split(move |&token| {
        let after = std::mem::replace(&mut previous, token);
        match token {
            "<" | "(" | "[" | "{" => depth += 1,
            ">" if after != "-" => depth = depth.saturating_sub(1),
            ")" | "]" | "}" => depth = depth.saturating_sub(1),
            "," => return depth == 0,
            _ => {}
        }
        false
    })
}

/// The index of the first `separator` of `tokens` outside brackets.
fn at_top_level(tokens: &[&str], separator: &str) -> Option<usize> {
    let mut depth = 0_usize;
    let mut previous = "";
    for (at, &token) in tokens.iter().enumerate() {
        let after = std::mem::replace(&mut previous, token);
        match token {
            "<" | "(" | "[" | "{" => depth += 1,
            ">" if after != "-" => depth = depth.saturating_sub(1),
            ")" | "]" | "}" => depth = depth.saturating_sub(1),
            _ if token == separator && depth == 0 => return Some(at),
            _ => {}
        }
    }
    None
}

/// `tokens` without the annotations outside brackets, `@Nullable` or `@field:Named("x")`.
fn without_annotations<'s>(tokens: &[&'s str]) -> Vec<&'s str> {
    let mut kept = Vec::with_capacity(tokens.len());
    let mut at = 0;
    while let Some(&token) = tokens.get(at) {
        if token == "@" {
            at = past_annotation(tokens, at);
        } else {
            kept.push(token);
            at += 1;
        }
    }
    kept
}

/// The index past the annotation whose `@` is at `at`: its name, qualified or after a use-site target, and its
/// arguments.
fn past_annotation(tokens: &[&str], at: usize) -> usize {
    let mut at = at + 1;
    while let Some(&token) = tokens.get(at) {
        let next = tokens.get(at + 1).copied().unwrap_or_default();
        if token.starts_with(is_word) && matches!(next, "." | ":") {
            at += 2;
        } else {
            if token.starts_with(is_word) {
                at += 1;
            }
            break;
        }
    }
    if matches!(tokens.get(at), Some(&("(" | "["))) {
        at += past_group(&tokens[at..]).unwrap_or(tokens.len() - at);
    }
    at
}

/// The count of `tokens` up to and with the bracket that closes the one they open with: `(`, `[`, `{` or `<`.
fn past_group(tokens: &[&str]) -> Option<usize> {
    let mut depth = 0_usize;
    let mut previous = "";
    for (at, &token) in tokens.iter().enumerate() {
        let after = std::mem::replace(&mut previous, token);
        match token {
            "<" | "(" | "[" | "{" => depth += 1,
            ">" if after == "-" => {}
            ">" | ")" | "]" | "}" => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// The words, the string and character literals and the other characters of `text`, each whole, without the white
/// space between them.
fn tokens(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        let length = match first {
            '"' if rest.starts_with("\"\"\"") => {
                rest[3..].find("\"\"\"").map_or(rest.len(), |end| end + 6)
            }
            '"' | '\'' => literal_length(rest, first),
            _ if is_word(first) => rest.find(|c: char| !is_word(c)).unwrap_or(rest.len()),
            _ => first.len_utf8(),
        };
        tokens.push(&rest[..length]);
        rest = rest[length..].trim_start();
    }
    tokens
}

/// The length of the literal `text` opens with its `quote`, through the quote that closes it.
fn literal_length(text: &str, quote: char) -> usize {
    let mut escaped = false;
    for (at, c) in text.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            _ if c == quote => return at + c.len_utf8(),
            _ => {}
        }
    }
    text.len()
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

#[cfg(test)]
mod tests {
    use super::overrides;

    #[test]
    fn a_method_overrides_the_parent_s_method_of_its_parameter_types_and_no_other_overload() {
        let parent = "public void write(String text)";

        assert!(overrides(
            "@Override\npublic void write(final @Nullable String s)",
            parent
        ));
        assert!(overrides("public void write(java.lang.String s)", parent));
        assert!(!overrides("public void write(int s)", parent));
        assert!(!overrides("public void write(String s, int at)", parent));
        assert!(overrides(
            "public void put(Map<Integer, String> map, int... rest)",
            "void put(Map<K, V> m, int[] values)"
        ));
        assert!(overrides(
            "void put(int values[])",
            "void put(int[] values)"
        ));
        assert!(!overrides(
            "void put(int[][] values)",
            "void put(int[] values)"
        ));
    }

    #[test]
    fn a_static_or_private_method_overrides_nothing_and_none_overrides_one() {
        assert!(!overrides("static void m()", "public void m()"));
        assert!(!overrides("public void m()", "public static void m()"));
        assert!(!overrides("private void h()", "private void h()"));
        assert!(!overrides("void h()", "private void h()"));
        assert!(!overrides("private fun h()", "private fun h()"));
        assert!(overrides("void h()", "void h()"));
    }

    #[test]
    fn a_kotlin_function_overrides_only_when_marked_override() {
        assert!(!overrides("fun k()", "protected open fun k()"));
        assert!(overrides("override fun k()", "protected open fun k()"));
        assert!(!overrides(
            "override fun k(n: Int)",
            "protected open fun k()"
        ));
        assert!(overrides(
            "@JvmStatic override fun k(n: Int)",
            "public void k(int n)"
        ));
    }

    #[test]
    fn kotlin_and_java_types_read_alike() {
        assert!(overrides(
            "override fun put(n: Int, xs: MutableList<String>, any: Any?)",
            "void put(int n, List<String> xs, Object any)"
        ));
        assert!(overrides(
            "override fun put(vararg names: String, flags: IntArray)",
            "public void put(String[] names, int... flags)"
        ));
        assert!(overrides(
            "override fun put(names: Array<out String>)",
            "void put(String[] names)"
        ));
        assert!(overrides(
            "override fun on(callback: ((Int) -> Unit)?)",
            "void on(Function1<? super Integer, Unit> callback)"
        ));
        assert!(overrides(
            "override fun on(callback: suspend String.(Int) -> Unit)",
            "fun on(callback: (String, Int) -> Unit)"
        ));
        assert!(!overrides(
            "override fun on(callback: (Int) -> Unit)",
            "fun on(callback: () -> Unit)"
        ));
        assert!(!overrides(
            "override fun on(callback: () -> Unit)",
            "void on(Function1<? super Integer, Unit> callback)"
        ));
        assert!(!overrides("override fun put(n: Long)", "void put(int n)"));
        assert!(overrides(
            "override fun put(n: Int?)",
            "void put(Integer n)"
        ));
        assert!(!overrides(
            "override fun put(xs: Array<Int>)",
            "void put(int[] xs)"
        ));
        assert!(overrides(
            "override fun f(a: Array<*>)",
            "fun f(a: Array<*>)"
        ));
        assert!(overrides("void f(Object[] a)", "fun f(a: Array<*>)"));
        assert!(!overrides(
            "override fun f(a: Array<Array<String>>)",
            "fun f(a: Array<*>)"
        ));
        assert!(!overrides(
            "override fun f(a: Array<String>)",
            "fun f(a: Array<*>)"
        ));
    }

    #[test]
    fn a_java_primitive_and_its_box_are_two_types() {
        assert!(!overrides(
            "public void m(int n)",
            "public void m(Integer n)"
        ));
        assert!(!overrides(
            "public void m(Integer n)",
            "public void m(int n)"
        ));
        assert!(!overrides("public void m(int n)", "public void m(T value)"));
        assert!(overrides(
            "public void m(int[] n)",
            "public void m(T value)"
        ));
        assert!(overrides("void m(String[] x)", "void m(T[] x)"));
        assert!(overrides("void m(int[][] x)", "void m(T[] x)"));
        assert!(!overrides("void m(int[] x)", "void m(T[] x)"));
        assert!(!overrides("void m(String x)", "void m(T[] x)"));
    }

    #[test]
    fn a_type_variable_of_the_parent_s_class_stands_for_any_type_and_one_of_its_method_for_its_erasure()
     {
        assert!(overrides(
            "public void accept(String value)",
            "void accept(T value)"
        ));
        assert!(overrides(
            "public <R> Object map(R item)",
            "<Item> Object map(Item item)"
        ));
        assert!(overrides(
            "public Object map(Object item)",
            "<Item> Object map(Item item)"
        ));
        assert!(!overrides(
            "public Object map(String item)",
            "<Item> Object map(Item item)"
        ));
        assert!(overrides(
            "public void m(Number value)",
            "<T extends java.lang.Number & Comparable<T>> void m(T value)"
        ));
        assert!(!overrides(
            "public void m(Object value)",
            "<T extends Number> void m(T value)"
        ));
        assert!(!overrides(
            "public <U> void m(U value)",
            "<T extends Number> void m(T value)"
        ));
        assert!(overrides(
            "override fun <U : Number?> m(value: U)",
            "fun <T : Number> m(value: T)"
        ));
        assert!(overrides(
            "override fun <T : Any> map(item: T)",
            "fun <Item : Any> map(item: Item)"
        ));
        assert!(!overrides(
            "override fun map(item: String)",
            "fun <Item : Any> map(item: Item)"
        ));
    }

    #[test]
    fn an_extension_s_receiver_is_its_first_parameter() {
        assert!(overrides(
            "override fun String.render(width: Int)",
            "abstract fun String.render(width: Int)"
        ));
        assert!(!overrides(
            "override fun Int.render(width: Int)",
            "abstract fun String.render(width: Int)"
        ));
        assert!(!overrides(
            "override fun render(width: Int)",
            "abstract fun String.render(width: Int)"
        ));
        assert!(overrides(
            "override fun <T> List<T>.render(width: Int)",
            "abstract fun <T> List<T>.render(width: Int)"
        ));
    }

    #[test]
    fn defaults_and_annotations_with_strings_part_no_parameters() {
        assert!(overrides(
            "override fun join(separator: String, prefix: String)",
            "open fun join(separator: String = \", (\", @Named(\"a,b\") prefix: String = \"\")"
        ));
        assert!(overrides(
            "@SuppressWarnings(\"unchecked\") public void join(String separator)",
            "@Deprecated(message = \"use join(a, b)\") void join(String separator)"
        ));
    }

    #[test]
    fn a_signature_without_a_parameter_list_counts_as_overriding() {
        assert!(overrides("void m()", "%%TEMPLATE%%"));
    }
}
