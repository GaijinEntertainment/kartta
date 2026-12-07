use kartta_lang::scalar::{Scalar, ScalarCall};
use kartta_lang::tree::text;
use tree_sitter::Node;

use super::Replayer;
use super::declarator::real_function_declarator;

// constraint: a call of more arguments than this records no types, and a function of more parameters than this
// records none, so a call that records them binds no function that records none
const MOST_ARGUMENTS: usize = 4;
const MOST_PARAMETERS: usize = 8;

impl Replayer<'_, '_> {
    /// The [`ScalarCall`] text of a bare call whose every argument reads as a builtin arithmetic type: a literal, a
    /// cast to one, or a local or a parameter declared as one; `None` for any other call.
    pub(super) fn argument_types(&self, call: Node<'_>) -> Option<String> {
        let arguments = call.child_by_field_name("arguments")?;
        let mut cursor = arguments.walk();
        let written: Vec<Node<'_>> = arguments
            .named_children(&mut cursor)
            .filter(|argument| argument.kind() != "comment")
            .collect();
        if written.is_empty() || written.len() > MOST_ARGUMENTS {
            return None;
        }
        let scalars = written
            .into_iter()
            .map(|argument| self.argument_scalar(argument))
            .collect::<Option<Vec<_>>>()?;
        let (enclosing, used) = self.lookup_scopes();
        let enclosing: Vec<&str> = enclosing.iter().map(String::as_str).collect();
        Some(ScalarCall::write(&scalars, &enclosing, &used))
    }

    /// The builtin arithmetic type a declaration's type names: a keyword, `unsigned int`, or a fixed-width name.
    pub(super) fn declared_scalar(&self, written: Node<'_>) -> Option<Scalar> {
        matches!(
            written.kind(),
            "primitive_type" | "sized_type_specifier" | "type_identifier"
        )
        .then(|| Scalar::of_words(&text(written, self.source)))?
    }

    fn argument_scalar(&self, mut argument: Node<'_>) -> Option<Scalar> {
        while argument.kind() == "parenthesized_expression" {
            argument = argument.named_child(0)?;
        }
        match argument.kind() {
            "number_literal" => literal_scalar(&text(argument, self.source)),
            "true" | "false" => Some(Scalar::Bool),
            "char_literal" => text(argument, self.source)
                .starts_with('\'')
                .then_some(Scalar::Char),
            "identifier" => self.locals.scalar(&text(argument, self.source)),
            "unary_expression" => {
                let operator = argument.child_by_field_name("operator")?;
                let operand = argument.child_by_field_name("argument")?;
                (matches!(operator.kind(), "-" | "+") && operand.kind() == "number_literal")
                    .then(|| literal_scalar(&text(operand, self.source)))?
            }
            "cast_expression" => written_scalar(argument.child_by_field_name("type")?, self.source),
            "call_expression" => {
                let function = argument.child_by_field_name("function")?;
                match function.kind() {
                    "primitive_type" | "sized_type_specifier" => {
                        Scalar::of_words(&text(function, self.source))
                    }
                    "template_function"
                        if function
                            .child_by_field_name("name")
                            .is_some_and(|name| text(name, self.source) == "static_cast") =>
                    {
                        let written = function.child_by_field_name("arguments")?.named_child(0)?;
                        written_scalar(written, self.source)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The namespaces a bare call's name is looked up in where the walk stands: the namespace it is in, the scope its
    /// function's name is written in, and the namespaces a `using namespace` before it opens.
    fn lookup_scopes(&self) -> (Vec<String>, Vec<&str>) {
        let at = self.namespaces.last().and_then(|scope| scope.path);
        let path = at.map(|path| self.namespace_paths[path].as_str());
        let mut enclosing: Vec<String> = path.map(str::to_owned).into_iter().collect();
        if let Some(function) = self.functions.last() {
            enclosing.extend(self.function_scopes(function.id.0 as usize, path));
        }
        let used = (self.used_namespaces.iter())
            .filter(|(used_at, _)| {
                used_at.is_none_or(|used_at| {
                    path.is_some_and(|path| is_within(path, &self.namespace_paths[used_at]))
                })
            })
            .map(|(_, used)| used.trim_start_matches("::"))
            .collect();
        let mut seen = std::collections::HashSet::new();
        enclosing.retain(|scope| seen.insert(scope.clone()));
        (enclosing, used)
    }

    /// The scopes the name of the function at `index` is written in, where the walk stands in the namespace `path`.
    fn function_scopes(&self, index: usize, path: Option<&str>) -> Vec<String> {
        let qualified = &self.raw.symbols[index].qualified_name;
        let mut scopes: Vec<String> = (qualified.rsplit_once("::"))
            .map(|(scope, _)| scope.to_owned())
            .into_iter()
            .collect();
        let nested =
            (self.written_scopes.get(&index)).and_then(|written| written.nested.as_deref());
        if let Some(nested) = nested {
            scopes.push(nested.to_owned());
            scopes.extend(path.map(|path| format!("{path}::{nested}")));
        }
        scopes
    }

    /// The [`parse_parameters`](kartta_lang::scalar::parse_parameters) text of a function's parameters: a builtin
    /// arithmetic type or the function's own template parameter, each taken by value or by `const` reference, a type a
    /// name alone spells, or `?`; `None` for a function of variadic or of too many parameters.
    pub(super) fn parameter_types(&self, function: Node<'_>) -> Option<String> {
        let declarator = real_function_declarator(function, self.source)?;
        let parameters = declarator.child_by_field_name("parameters")?;
        let own = self
            .ancestors
            .last()
            .filter(|parent| parent.kind() == "template_declaration")
            .and_then(|parent| {
                (self.templates.last()).filter(|scope| scope.end == parent.end_byte())
            })
            .map_or(&[][..], |scope| scope.parameters.as_slice());
        let mut cursor = parameters.walk();
        let mut entries = Vec::new();
        for parameter in parameters.children(&mut cursor) {
            if parameter.kind() == "..." {
                return None;
            }
            if !parameter.is_named() {
                continue;
            }
            let defaulted = match parameter.kind() {
                "parameter_declaration" => false,
                "optional_parameter_declaration" => true,
                "comment" => continue,
                _ => return None,
            };
            let entry = self.parameter_entry(parameter, own)?;
            entries.push(if defaulted {
                format!("={entry}")
            } else {
                entry
            });
        }
        if entries.len() > MOST_PARAMETERS {
            return None;
        }
        if entries.len() == 1 && entries[0] == "@void" {
            entries.clear();
        }
        Some(entries.join(","))
    }

    fn parameter_entry(&self, parameter: Node<'_>, own: &[String]) -> Option<String> {
        let written = parameter.child_by_field_name("type")?;
        if written.kind() == "primitive_type" && text(written, self.source) == "void" {
            return parameter
                .child_by_field_name("declarator")
                .is_none()
                .then(|| "@void".to_owned());
        }
        let by_reference = (parameter.child_by_field_name("declarator"))
            .map_or(Some(false), |declarator| passing(declarator, self.source));
        let Some(by_reference) = by_reference else {
            return Some("?".to_owned());
        };
        let constant = (0..parameter.child_count())
            .filter_map(|at| parameter.child(at))
            .any(|child| child.kind() == "type_qualifier" && text(child, self.source) == "const");
        // constraint: a non-const lvalue reference binds no literal and no value of another type, so only a by-value or
        // `const &` parameter is an exact match for every argument of its type
        let exact_capable = !by_reference || constant;
        let entry = match written.kind() {
            "primitive_type" | "sized_type_specifier" if exact_capable => {
                Scalar::of_words(&text(written, self.source))
                    .map(|scalar| scalar.code().to_string())
            }
            "type_identifier" => {
                let name = text(written, self.source);
                match own.iter().position(|parameter| *parameter == name) {
                    Some(index) if exact_capable => Some(format!("${index}")),
                    Some(_) => None,
                    None => match Scalar::of_words(&name) {
                        Some(scalar) if exact_capable => Some(scalar.code().to_string()),
                        Some(_) => None,
                        None => Some(format!("@{name}")),
                    },
                }
            }
            "qualified_identifier" => {
                let name = text(written, self.source);
                (!name.contains('<')).then(|| format!("@{name}"))
            }
            _ => None,
        };
        Some(entry.unwrap_or_else(|| "?".to_owned()))
    }
}

fn is_within(path: &str, opened: &str) -> bool {
    path == opened
        || path
            .strip_prefix(opened)
            .is_some_and(|rest| rest.starts_with("::"))
}

/// Whether a parameter's declarator takes its value by reference, `Some(false)` by value; `None` for a pointer, an
/// array, a function, a pack or an rvalue reference.
fn passing(mut declarator: Node<'_>, source: &[u8]) -> Option<bool> {
    let mut by_reference = false;
    loop {
        match declarator.kind() {
            "identifier" => return Some(by_reference),
            "reference_declarator" => {
                if text(declarator, source).trim_start().starts_with("&&") {
                    return None;
                }
                by_reference = true;
                declarator = declarator.named_child(0)?;
            }
            "abstract_reference_declarator" => {
                return (!text(declarator, source).trim_start().starts_with("&&")).then_some(true);
            }
            _ => return None,
        }
    }
}

/// The builtin arithmetic type a cast's type names, where it names one with no declarator.
fn written_scalar(written: Node<'_>, source: &[u8]) -> Option<Scalar> {
    if written.kind() == "type_descriptor" {
        if written.child_by_field_name("declarator").is_some() {
            return None;
        }
        return Scalar::of_words(&text(written, source));
    }
    None
}

/// The type of a number literal: an integer's by its suffix where its value fits an `int` or, with a `u`, an
/// `unsigned int`, and a floating literal's by its suffix; `None` for any literal whose type the data model decides.
pub(super) fn literal_scalar(written: &str) -> Option<Scalar> {
    let written: String = written.chars().filter(|&c| c != '\'').collect();
    let lower = written.to_ascii_lowercase();
    let hex = lower.starts_with("0x");
    let floating = if hex {
        lower.contains('p')
    } else {
        lower.contains('.') || lower.contains('e')
    };
    if floating {
        return match lower.chars().last()? {
            'f' => Some(Scalar::Float),
            'l' => Some(Scalar::LongDouble),
            c if c.is_ascii_hexdigit() || c == '.' => Some(Scalar::Double),
            _ => None,
        };
    }
    let digits_end = lower
        .char_indices()
        .rev()
        .find(|&(_, c)| !matches!(c, 'u' | 'l'))
        .map_or(0, |(at, c)| at + c.len_utf8());
    let (digits, suffix) = lower.split_at(digits_end);
    let value = if hex {
        u64::from_str_radix(&digits[2..], 16).ok()?
    } else if let Some(binary) = digits.strip_prefix("0b") {
        u64::from_str_radix(binary, 2).ok()?
    } else if digits.len() > 1 && digits.starts_with('0') {
        u64::from_str_radix(&digits[1..], 8).ok()?
    } else {
        digits.parse().ok()?
    };
    let fits_int = value <= u64::from(i32::MAX.unsigned_abs());
    let fits_unsigned = u32::try_from(value).is_ok();
    match suffix {
        "" if fits_int => Some(Scalar::Int),
        "u" if fits_unsigned => Some(Scalar::Unsigned),
        "l" if fits_int => Some(Scalar::Long),
        "ul" | "lu" if fits_unsigned => Some(Scalar::UnsignedLong),
        "ll" => Some(Scalar::LongLong),
        "ull" | "llu" => Some(Scalar::UnsignedLongLong),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use kartta_lang::{Language, RawExtraction};

    use super::*;
    use crate::Cpp;

    fn extract(source: &str) -> RawExtraction {
        Cpp::new().extract(source.as_bytes())
    }

    fn parameters<'r>(raw: &'r RawExtraction, name: &str) -> Vec<Option<&'r str>> {
        (raw.symbols.iter())
            .filter(|symbol| symbol.name == name)
            .map(|symbol| symbol.parameter_types.as_deref())
            .collect()
    }

    fn arguments<'r>(raw: &'r RawExtraction, callee: &str) -> Vec<Option<&'r str>> {
        (raw.calls.iter())
            .filter(|call| call.callee == callee)
            .map(|call| call.argument_types.as_deref())
            .collect()
    }

    #[test]
    fn a_free_function_records_its_parameter_types() {
        let raw = extract(
            "struct Point2 { float x, y; };\n\
             template <class T> inline T lo(const T a, const T &b) { return a < b ? a : b; }\n\
             Point2 lo(const Point2 &a, const Point2 &b);\n\
             float lo(float a, unsigned int b = 0u);\n\
             int lo(int *a, float &b, T &&c);\n\
             int none(void);\n\
             int many(int, ...);\n\
             struct S { static int lo(int a); void m(); };\n\
             void S::m() {}\n",
        );
        assert_eq!(
            parameters(&raw, "lo"),
            [
                Some("$0,$0"),
                Some("@Point2,@Point2"),
                Some("f,=j"),
                Some("?,?,?"),
                None
            ]
        );
        assert_eq!(parameters(&raw, "none"), [Some("")]);
        assert_eq!(parameters(&raw, "many"), [None]);
        assert_eq!(parameters(&raw, "m"), [None]);
    }

    #[test]
    fn a_bare_call_records_the_types_of_its_scalar_arguments_and_its_scopes() {
        let raw = extract(
            "namespace eastl {}\n\
             namespace render {\n\
             using namespace eastl;\n\
             void f(float scale, int count, Point2 p) {\n\
               float other = 2.f;\n\
               const unsigned &ref = count;\n\
               float *ptr = nullptr;\n\
               lo(scale, other);\n\
               lo(count, 1);\n\
               lo(ref, (int)scale);\n\
               lo(-1.0, float(count));\n\
               lo(scale, p);\n\
               lo(ptr, scale);\n\
               lo(scale, field);\n\
               ns::lo(scale, other);\n\
               p.lo(scale, other);\n\
             }\n\
             }\n",
        );
        assert_eq!(
            arguments(&raw, "lo"),
            [
                Some("ff|;render;=eastl"),
                Some("ii|;render;=eastl"),
                Some("ji|;render;=eastl"),
                Some("df|;render;=eastl"),
                None,
                None,
                None,
                None,
            ]
        );
        assert_eq!(arguments(&raw, "ns::lo"), [None]);
    }

    #[test]
    fn a_literal_reads_as_the_type_its_suffix_and_value_give() {
        let cases = [
            ("1", Some(Scalar::Int)),
            ("1u", Some(Scalar::Unsigned)),
            ("1'000", Some(Scalar::Int)),
            ("0x10", Some(Scalar::Int)),
            ("0xFFFFFFFF", None),
            ("0xFFFFFFFFu", Some(Scalar::Unsigned)),
            ("10ULL", Some(Scalar::UnsignedLongLong)),
            ("3000000000", None),
            ("1.0", Some(Scalar::Double)),
            ("1.f", Some(Scalar::Float)),
            ("1e3", Some(Scalar::Double)),
            ("2.5L", Some(Scalar::LongDouble)),
            ("0x1p3", Some(Scalar::Double)),
            ("017", Some(Scalar::Int)),
        ];
        for (written, scalar) in cases {
            assert_eq!(literal_scalar(written), scalar, "{written}");
        }
    }
}
