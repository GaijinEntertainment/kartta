//! The builtin arithmetic types of a C++ call's arguments and of a function's parameters.
//!
//! [`CallRef::argument_types`](crate::CallRef) and [`Symbol::parameter_types`](crate::Symbol) carry them from an
//! extraction to the graph as text.

/// A builtin arithmetic type of C++, as a declaration or a literal spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Scalar {
    /// `bool`.
    Bool,
    /// `char`.
    Char,
    /// `signed char`.
    SignedChar,
    /// `unsigned char`.
    UnsignedChar,
    /// `short`.
    Short,
    /// `unsigned short`.
    UnsignedShort,
    /// `int`.
    Int,
    /// `unsigned int`.
    Unsigned,
    /// `long`.
    Long,
    /// `unsigned long`.
    UnsignedLong,
    /// `long long`.
    LongLong,
    /// `unsigned long long`.
    UnsignedLongLong,
    /// `float`.
    Float,
    /// `double`.
    Double,
    /// `long double`.
    LongDouble,
}

const CODES: [(Scalar, char); 15] = [
    (Scalar::Bool, 'b'),
    (Scalar::Char, 'c'),
    (Scalar::SignedChar, 'a'),
    (Scalar::UnsignedChar, 'h'),
    (Scalar::Short, 's'),
    (Scalar::UnsignedShort, 't'),
    (Scalar::Int, 'i'),
    (Scalar::Unsigned, 'j'),
    (Scalar::Long, 'l'),
    (Scalar::UnsignedLong, 'm'),
    (Scalar::LongLong, 'x'),
    (Scalar::UnsignedLongLong, 'y'),
    (Scalar::Float, 'f'),
    (Scalar::Double, 'd'),
    (Scalar::LongDouble, 'e'),
];

// constraint: the fixed-width names whose type every data model the tree builds for agrees on; `int64_t`, `size_t` and
// their kin are `long` on one and `long long` on another, so they name no type here
const FIXED_WIDTH: [(&str, Scalar); 8] = [
    ("int8_t", Scalar::SignedChar),
    ("uint8_t", Scalar::UnsignedChar),
    ("int16_t", Scalar::Short),
    ("uint16_t", Scalar::UnsignedShort),
    ("int32_t", Scalar::Int),
    ("uint32_t", Scalar::Unsigned),
    ("uint", Scalar::Unsigned),
    ("uchar", Scalar::UnsignedChar),
];

impl Scalar {
    /// The one character that stands for the type in an argument's or a parameter's text.
    #[must_use]
    pub fn code(self) -> char {
        CODES
            .iter()
            .find(|&&(scalar, _)| scalar == self)
            .map_or('?', |&(_, code)| code)
    }

    /// The type `code` stands for.
    #[must_use]
    pub fn of_code(code: char) -> Option<Self> {
        CODES
            .iter()
            .find(|&&(_, written)| written == code)
            .map(|&(scalar, _)| scalar)
    }

    /// The type a declaration's words name, `unsigned int`, `const float` or `uint32_t`, with `const` and `volatile`
    /// set aside; `None` for any other spelling.
    #[must_use]
    pub fn of_words(written: &str) -> Option<Self> {
        let words: Vec<&str> = written
            .split_whitespace()
            .filter(|word| !matches!(*word, "const" | "volatile" | "signed"))
            .collect();
        let signed = written.split_whitespace().any(|word| word == "signed");
        let unsigned = words.contains(&"unsigned");
        let rest: Vec<&str> = words
            .iter()
            .copied()
            .filter(|&word| word != "unsigned" && word != "int")
            .collect();
        let has_int = words.contains(&"int");
        let scalar = match (unsigned, rest.as_slice()) {
            (false, ["bool"]) if !has_int && !signed => Self::Bool,
            (false, ["char"]) if !has_int => {
                if signed {
                    Self::SignedChar
                } else {
                    Self::Char
                }
            }
            (true, ["char"]) if !has_int => Self::UnsignedChar,
            (false, ["short"]) => Self::Short,
            (true, ["short"]) => Self::UnsignedShort,
            (false, []) if has_int || signed => Self::Int,
            (true, []) => Self::Unsigned,
            (false, ["long"]) => Self::Long,
            (true, ["long"]) => Self::UnsignedLong,
            (false, ["long", "long"]) => Self::LongLong,
            (true, ["long", "long"]) => Self::UnsignedLongLong,
            (false, ["float"]) if !has_int && !signed => Self::Float,
            (false, ["double"]) if !has_int && !signed => Self::Double,
            (false, ["long", "double"] | ["double", "long"]) if !has_int && !signed => {
                Self::LongDouble
            }
            (false, [name]) if !has_int && !signed => {
                return FIXED_WIDTH
                    .iter()
                    .find(|&&(spelled, _)| spelled == *name)
                    .map(|&(_, scalar)| scalar);
            }
            _ => return None,
        };
        Some(scalar)
    }
}

/// What [`ScalarCall::parse`] reads from a call's [`argument_types`](crate::CallRef).
///
/// The text is one [`Scalar::code`] per argument, then, after a `|`, the namespaces a bare call's name is looked up in,
/// each after a `;`: an enclosing namespace or a scope of the caller's own name, which also opens every namespace that
/// holds it, or after a `=`, a namespace a `using namespace` before the call names, which opens that one alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScalarCall<'t> {
    /// The type of each argument, in order.
    pub arguments: Vec<Scalar>,
    /// The namespaces the call sits in, whose enclosing namespaces it also sees.
    pub enclosing: Vec<&'t str>,
    /// The namespaces a `using namespace` opens to the call.
    pub used: Vec<&'t str>,
}

impl<'t> ScalarCall<'t> {
    /// Reads a call's text; `None` where it is not one this module writes.
    #[must_use]
    pub fn parse(text: &'t str) -> Option<Self> {
        let (codes, scopes) = text.split_once('|').unwrap_or((text, ""));
        let arguments = codes
            .chars()
            .map(Scalar::of_code)
            .collect::<Option<Vec<_>>>()?;
        let mut call = Self {
            arguments,
            enclosing: Vec::new(),
            used: Vec::new(),
        };
        for scope in scopes.split(';').filter(|scope| !scope.is_empty()) {
            match scope.strip_prefix('=') {
                Some(used) => call.used.push(used),
                None => call.enclosing.push(scope),
            }
        }
        (!call.arguments.is_empty()).then_some(call)
    }

    /// Writes a call's text.
    #[must_use]
    pub fn write(arguments: &[Scalar], enclosing: &[&str], used: &[&str]) -> String {
        let mut text: String = arguments.iter().map(|scalar| scalar.code()).collect();
        if !enclosing.is_empty() || !used.is_empty() {
            text.push('|');
            for scope in enclosing {
                text.push(';');
                text.push_str(scope);
            }
            for scope in used {
                text.push_str(";=");
                text.push_str(scope);
            }
        }
        text
    }

    /// The depth, in namespaces below the global one, of the scope in which an unqualified search from the call
    /// finds a function of the namespace `namespace`, empty for the global one; `None` where the call does not find it
    /// by its name alone. A namespace a `using namespace` opens is found as if it were declared in the nearest
    /// namespace that holds both it and the call.
    #[must_use]
    pub fn found_at(&self, namespace: &str) -> Option<usize> {
        if namespace.is_empty() {
            return Some(0);
        }
        if self
            .enclosing
            .iter()
            .any(|&scope| is_within(scope, namespace))
        {
            return Some(depth(namespace));
        }
        self.used.contains(&namespace).then(|| {
            (self.enclosing.iter())
                .map(|&scope| shared_depth(scope, namespace))
                .max()
                .unwrap_or(0)
        })
    }
}

/// Whether `scope` is the namespace `outer` or lies inside it.
fn is_within(scope: &str, outer: &str) -> bool {
    scope
        .strip_prefix(outer)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
}

fn depth(namespace: &str) -> usize {
    namespace.split("::").count()
}

/// The depth of the innermost namespace that holds both `a` and `b`.
fn shared_depth(a: &str, b: &str) -> usize {
    a.split("::")
        .zip(b.split("::"))
        .take_while(|(left, right)| left == right)
        .count()
}

/// One parameter of a function, as [`parse_parameters`] reads a [`Symbol::parameter_types`](crate::Symbol) text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parameter<'t> {
    /// A builtin arithmetic type, by value or by `const` reference.
    Scalar(Scalar),
    /// The function's own template parameter of this index, by value or by `const` reference.
    Template(u8),
    /// A type its name alone spells, by value or by reference, which the graph tells apart as a class or an alias.
    Named(&'t str),
    /// Any other type: a pointer, an array, a template's specialization, a type the parameter spells in another way.
    Unknown,
}

/// The parameters a [`Symbol::parameter_types`](crate::Symbol) text writes, each with whether it has a default
/// argument; `None` where the text is not one this module writes.
///
/// The text holds one entry per parameter, after a `,` each but the first: a [`Scalar::code`], a `$` and a template
/// parameter's index, a `@` and a type's name, or `?`, each after a `=` where the parameter has a default argument.
#[must_use]
pub fn parse_parameters(text: &str) -> Option<Vec<(Parameter<'_>, bool)>> {
    if text.is_empty() {
        return Some(Vec::new());
    }
    text.split(',')
        .map(|entry| {
            let (entry, defaulted) = entry
                .strip_prefix('=')
                .map_or((entry, false), |rest| (rest, true));
            let parameter = if let Some(index) = entry.strip_prefix('$') {
                Parameter::Template(index.parse().ok()?)
            } else if let Some(name) = entry.strip_prefix('@') {
                Parameter::Named(name)
            } else if entry == "?" {
                Parameter::Unknown
            } else {
                let mut codes = entry.chars();
                let scalar = Scalar::of_code(codes.next()?)?;
                if codes.next().is_some() {
                    return None;
                }
                Parameter::Scalar(scalar)
            };
            Some((parameter, defaulted))
        })
        .collect()
}

/// The mark that leads a call's [`ScalarCall`] text where its file holds no construct only C++ writes, so it compiles
/// as C unless its name says it is C++ source.
pub const READ_AS_C: char = '~';

// constraint: the extensions clang reads as C++ or Objective-C++ whatever the file holds, where `.c` and `.h` are C
// (`lib/Driver/Types.cpp`:311-365, `llvmorg-21.1.8`)
const CPP_EXTENSIONS: [&str; 9] = ["cc", "cp", "cpp", "cxx", "c++", "hh", "hpp", "hxx", "mm"];

/// Whether a compiler reads the file at `path` as C++ by its extension alone, whatever the file holds.
#[must_use]
pub fn names_cpp_source(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    CPP_EXTENSIONS
        .iter()
        .any(|known| known.eq_ignore_ascii_case(extension))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_words_name_their_scalar() {
        let cases = [
            ("float", Some(Scalar::Float)),
            ("const float", Some(Scalar::Float)),
            ("unsigned int", Some(Scalar::Unsigned)),
            ("unsigned", Some(Scalar::Unsigned)),
            ("signed", Some(Scalar::Int)),
            ("long long int", Some(Scalar::LongLong)),
            ("unsigned long long", Some(Scalar::UnsignedLongLong)),
            ("long double", Some(Scalar::LongDouble)),
            ("signed char", Some(Scalar::SignedChar)),
            ("uint32_t", Some(Scalar::Unsigned)),
            ("int64_t", None),
            ("size_t", None),
            ("Point2", None),
        ];
        for (written, scalar) in cases {
            assert_eq!(Scalar::of_words(written), scalar, "{written}");
        }
    }

    #[test]
    fn a_call_s_text_reads_back_and_finds_each_namespace_at_its_depth() {
        let text = ScalarCall::write(&[Scalar::Float, Scalar::Int], &["a::b"], &["eastl", "a::c"]);
        let call = ScalarCall::parse(&text).unwrap_or_else(|| panic!("{text}"));
        assert_eq!(call.arguments, [Scalar::Float, Scalar::Int]);
        for (namespace, found) in [
            ("", Some(0)),
            ("a", Some(1)),
            ("a::b", Some(2)),
            ("a::b::c", None),
            ("eastl", Some(0)),
            ("a::c", Some(1)),
            ("ab", None),
        ] {
            assert_eq!(call.found_at(namespace), found, "{namespace}");
        }
    }

    #[test]
    fn a_parameter_text_reads_each_entry() {
        assert_eq!(
            parse_parameters("f,$0,@Point2,=?"),
            Some(vec![
                (Parameter::Scalar(Scalar::Float), false),
                (Parameter::Template(0), false),
                (Parameter::Named("Point2"), false),
                (Parameter::Unknown, true),
            ])
        );
        assert_eq!(parse_parameters("z"), None);
    }
}
