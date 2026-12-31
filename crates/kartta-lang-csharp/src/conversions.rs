//! The implicit conversions of C# between the types a call's arguments and a method's parameters are written as.

use kartta_lang::IsBelow;
use kartta_lang::arguments::{Conversion, NULL, UNKNOWN, construction};

use crate::overrides::{
    is_declared, is_type_parameter, system_type, tokens, top_level, type_declared,
    without_type_arguments,
};

/// The numeric types each numeric type converts to with no cast.
// constraint: the implicit numeric conversions, C# standard `conversions.md` 10.2.3
const NUMERIC: &[(&str, &[&str])] = &[
    (
        "SByte",
        &[
            "Int16", "Int32", "Int64", "IntPtr", "Single", "Double", "Decimal",
        ],
    ),
    (
        "Byte",
        &[
            "Int16", "UInt16", "Int32", "UInt32", "Int64", "UInt64", "IntPtr", "UIntPtr", "Single",
            "Double", "Decimal",
        ],
    ),
    (
        "Int16",
        &["Int32", "Int64", "IntPtr", "Single", "Double", "Decimal"],
    ),
    (
        "UInt16",
        &[
            "Int32", "UInt32", "Int64", "UInt64", "IntPtr", "UIntPtr", "Single", "Double",
            "Decimal",
        ],
    ),
    ("Int32", &["Int64", "IntPtr", "Single", "Double", "Decimal"]),
    (
        "UInt32",
        &["Int64", "UInt64", "UIntPtr", "Single", "Double", "Decimal"],
    ),
    ("Int64", &["Single", "Double", "Decimal"]),
    ("UInt64", &["Single", "Double", "Decimal"]),
    ("IntPtr", &["Int64", "Single", "Double", "Decimal"]),
    ("UIntPtr", &["UInt64", "Single", "Double", "Decimal"]),
    (
        "Char",
        &[
            "UInt16", "Int32", "UInt32", "Int64", "UInt64", "IntPtr", "UIntPtr", "Single",
            "Double", "Decimal",
        ],
    ),
    ("Single", &["Double"]),
    ("Double", &[]),
    ("Decimal", &[]),
    ("Boolean", &[]),
];

/// The greatest value of each type a constant of `int` converts to besides those every value of `int` does.
const CONSTANTS: &[(&str, u64)] = &[
    ("SByte", 0x7f),
    ("Byte", 0xff),
    ("Int16", 0x7fff),
    ("UInt16", 0xffff),
    ("UInt32", 0x7fff_ffff),
    ("UInt64", 0x7fff_ffff),
    ("UIntPtr", 0x7fff_ffff),
];

/// The conversion of an argument written as `argument`, or of a value of the type `argument`, to the type `parameter`.
pub(crate) fn conversion(argument: &str, parameter: &str, below: &IsBelow<'_>) -> Conversion {
    if parameter == UNKNOWN {
        return Conversion::Unknown;
    }
    let (mode, ty) = marked(argument);
    let (expected, parameter) = marked(parameter);
    // constraint: an argument passed with `ref` or `out` meets a parameter of that mode and of its own type, and one
    // passed with neither a parameter with neither or one with `in`, C# standard `expressions.md` 12.6.4.2; from C# 12
    // on one passed with `ref` meets one with `in` too, dotnet/csharplang
    // `proposals/csharp-12.0/ref-readonly-parameters.md` at a8849cab
    match (mode, expected) {
        ("", "" | "in") => converts(ty, parameter, below),
        ("ref", "in") => Conversion::Unknown,
        _ if mode != expected => Conversion::None,
        _ if ty == parameter => to_itself(ty, below),
        _ if ([ty, parameter].iter())
            .any(|ty| ty.contains(['?', '$']) || ty.contains("dynamic")) =>
        {
            Conversion::Unknown
        }
        _ => Conversion::None,
    }
}

/// The word that says how `text` is passed, empty where none does, and its type.
fn marked(text: &str) -> (&str, &str) {
    text.split_once(' ').unwrap_or(("", text))
}

fn converts(argument: &str, parameter: &str, below: &IsBelow<'_>) -> Conversion {
    let (ty, constant) = argument
        .split_once('=')
        .map_or((argument, None), |(ty, constant)| (ty, Some(constant)));
    if let Some(function) = ty.strip_prefix('#') {
        return if argument == NULL {
            from_null(parameter, below)
        } else {
            from_function(function, parameter)
        };
    }
    if [ty, parameter]
        .iter()
        .any(|ty| matches!(ty.trim_end_matches('?'), "" | "dynamic"))
    {
        return Conversion::Unknown;
    }
    if matches!(parameter, "class" | "struct" | "unmanaged") {
        return constrained(ty, parameter, below);
    }
    if ty == parameter {
        return to_itself(ty, below);
    }
    if parameter == "Object" {
        return if ty == "Object?" {
            Conversion::Identity
        } else {
            Conversion::Implicit
        };
    }
    if [ty, parameter].iter().any(|ty| ty.starts_with('$')) {
        return Conversion::Unknown;
    }
    if ty == "new" {
        return Conversion::None;
    }
    constant
        .and_then(|value| from_constant(ty, value, parameter, below))
        .unwrap_or_else(|| typed(ty, parameter, below))
}

// constraint: a constant of `int` converts to an integral type that holds its value, one of `long` to `ulong` unless it
// is negative, and a zero to every enumeration, C# standard `conversions.md` 10.2.11 and 10.2.4, in the compiler one of
// a real type too, Roslyn `ConversionsBase.cs`:1456-1480 at 35d9211b; an interpolated string converts to
// `FormattableString` and `IFormattable`, 10.2.5
/// The conversion of a constant of the type `ty` and of the value `value` to the type `parameter`, `None` where it
/// converts as any value of its type does.
fn from_constant(
    ty: &str,
    value: &str,
    parameter: &str,
    below: &IsBelow<'_>,
) -> Option<Conversion> {
    if value == "$" {
        return matches!(parameter, "FormattableString" | "IFormattable")
            .then_some(Conversion::Implicit);
    }
    let to = parameter.trim_end_matches('?');
    let value = value.parse::<i64>().ok();
    let may_be_a_zero = value.is_none_or(|value| value == 0);
    if may_be_a_zero && may_be_an_enumeration(to, below) {
        return Some(Conversion::Unknown);
    }
    let &(_, greatest) = (CONSTANTS.iter())
        .find(|(name, _)| *name == to && (ty == "Int32" || (ty, to) == ("Int64", "UInt64")))?;
    Some(match value {
        Some(..0) if to.starts_with('U') || to == "Byte" => Conversion::None,
        Some(value) if value.unsigned_abs() <= greatest => Conversion::Implicit,
        Some(0..) => Conversion::None,
        _ => Conversion::Unknown,
    })
}

/// The conversion of a value of the type `ty` to the type of the same text, which another type may have too.
fn to_itself(ty: &str, below: &IsBelow<'_>) -> Conversion {
    let is_one_type = (ty.split(['<', '>', '(', ')', '[', ']', ',', '?', '*']))
        .all(|name| name.is_empty() || is_simple(name) || below(name, name).is_some());
    if is_one_type {
        Conversion::Identity
    } else {
        Conversion::Unknown
    }
}

/// Whether the name `ty` is one of a delegate type of the library.
fn is_a_delegate(ty: &str) -> bool {
    let generic = ty.split('`').next().unwrap_or(ty);
    matches!(generic, "Action" | "Func")
        || matches!(
            ty,
            "Predicate`1"
                | "Comparison`1"
                | "Converter`2"
                | "EventHandler"
                | "EventHandler`1"
                | "AsyncCallback"
                | "TimerCallback"
                | "WaitCallback"
                | "ThreadStart"
        )
}

fn may_be_an_enumeration(ty: &str, below: &IsBelow<'_>) -> bool {
    !is_simple(ty)
        && !ty.ends_with([']', ')', '*'])
        && below(construction(ty).0, "Enum") != Some(false)
}

/// Whether `ty` is one of the types a keyword names.
pub(crate) fn is_simple(ty: &str) -> bool {
    matches!(ty, "String" | "Object") || NUMERIC.iter().any(|(name, _)| *name == ty)
}

// constraint: `System.ValueType` and `System.Enum`, the classes above every value type, are reference types themselves,
// C# standard `types.md` 8.3.2 and `enums.md` 20.5
fn is_a_value_type(ty: &str, below: &IsBelow<'_>) -> Option<bool> {
    if NUMERIC.iter().any(|(name, _)| *name == ty) {
        return Some(true);
    }
    if ty.ends_with(']') || matches!(ty, "String" | "Object" | "new" | "ValueType" | "Enum") {
        return Some(false);
    }
    below(construction(ty).0, "ValueType")
}

// constraint: a nullable value type satisfies neither `class` nor `struct`, C# standard `types.md` 8.4.5, and a struct
// satisfies `unmanaged` only where none of its fields holds a reference, 8.8, which the graph does not read
// shortcut: a type parameter of the caller counts as one that satisfies `class` or `struct`, since its text leaves out
// what constrains it; write that there when a call of an unconstrained one binds a wrong overload
/// Whether `ty` satisfies `constraint`, which is `class`, `struct` or `unmanaged`.
fn constrained(ty: &str, constraint: &str, below: &IsBelow<'_>) -> Conversion {
    let underlying = ty.trim_end_matches('?');
    match is_a_value_type(underlying, below) {
        None if !ty.starts_with('$') => Conversion::Unknown,
        Some(is_a_value)
            if is_a_value == (constraint == "class") || is_a_value && ty != underlying =>
        {
            Conversion::None
        }
        _ if constraint == "unmanaged" && !is_simple(ty) => Conversion::Unknown,
        _ => Conversion::Implicit,
    }
}

// constraint: `null` converts to every reference type and every nullable value type, C# standard `conversions.md`
// 10.2.7 and 10.2.8
fn from_null(parameter: &str, below: &IsBelow<'_>) -> Conversion {
    if parameter.ends_with('?') {
        return Conversion::Implicit;
    }
    match is_a_value_type(parameter, below) {
        Some(true) => Conversion::None,
        Some(false) => Conversion::Implicit,
        None => Conversion::Unknown,
    }
}

// constraint: an anonymous function converts to a delegate type of its count of parameters whose return its body
// suits, and to an `Expression` of one, C# standard `conversions.md` 10.7.1
fn from_function(function: &str, parameter: &str) -> Conversion {
    let parameter = parameter.trim_end_matches('?');
    let (name, taken) = construction(parameter);
    if name == "Expression`1" {
        return from_function(function, taken);
    }
    let body = function.trim_start_matches(|c: char| c.is_ascii_digit() || c == '_');
    let count: Option<usize> = function[..function.len() - body.len()].parse().ok();
    let (generic, arity) = name.split_once('`').unwrap_or((name, "0"));
    let arity: usize = arity.parse().unwrap_or(0);
    let expected = match generic {
        "Action" if body.ends_with('v') => return Conversion::None,
        "Action" => arity,
        "Func" if body == "s" => return Conversion::None,
        "Func" => arity.saturating_sub(1),
        _ if is_simple(parameter) && parameter != "Object" || parameter.ends_with(']') => {
            return Conversion::None;
        }
        _ => return Conversion::Unknown,
    };
    if count.is_some_and(|count| count != expected) {
        Conversion::None
    } else {
        Conversion::Unknown
    }
}

// constraint: a value type converts to its nullable type, and one that converts to another to that one's, C# standard
// `conversions.md` 10.2.6; the `?` of a reference type is an annotation, `types.md` 8.9.3
fn to_nullable(ty: &str, underlying: &str, below: &IsBelow<'_>) -> Conversion {
    let from = ty.strip_suffix('?').unwrap_or(ty);
    match typed_or_same(from, underlying, below) {
        Conversion::Identity if from == ty && is_a_value_type(from, below) != Some(false) => {
            Conversion::Implicit
        }
        other => other,
    }
}

// constraint: a nullable value type boxes to the reference types its value does, C# standard `conversions.md` 10.2.9
fn from_nullable(underlying: &str, parameter: &str, below: &IsBelow<'_>) -> Conversion {
    let conversion = typed_or_same(underlying, parameter, below);
    match (conversion, is_a_value_type(underlying, below)) {
        (Conversion::None, _) | (_, Some(false)) => conversion,
        (_, Some(true)) if is_a_value_type(parameter, below) == Some(true) => Conversion::None,
        (Conversion::Implicit, Some(true)) => conversion,
        _ => Conversion::Unknown,
    }
}

fn typed(ty: &str, parameter: &str, below: &IsBelow<'_>) -> Conversion {
    if let Some(underlying) = parameter.strip_suffix('?') {
        return to_nullable(ty, underlying, below);
    }
    if let Some(underlying) = ty.strip_suffix('?') {
        return from_nullable(underlying, parameter, below);
    }
    if let Some((_, to)) = NUMERIC.iter().find(|(name, _)| *name == ty) {
        if to.contains(&parameter) {
            return Conversion::Implicit;
        }
        if is_simple(parameter) {
            return Conversion::None;
        }
    }
    if let Some((element, rank)) = array(ty) {
        return from_array(element, rank, parameter, below);
    }
    if parameter.ends_with(']') {
        return if is_simple(ty) || ty.starts_with('(') {
            Conversion::None
        } else {
            to_known(below(construction(ty).0, "Array"))
        };
    }
    if [ty, parameter]
        .iter()
        .any(|ty| ty.starts_with('(') || ty.ends_with('*'))
    {
        return if is_simple(ty) || is_simple(parameter) {
            Conversion::None
        } else {
            Conversion::Unknown
        };
    }
    between_named(construction(ty), construction(parameter), below)
}

/// The conversion of a type to another, each its name and the types it is constructed with.
fn between_named(
    (name, taken): (&str, &str),
    (other, given): (&str, &str),
    below: &IsBelow<'_>,
) -> Conversion {
    // constraint: a delegate type is sealed and derives from `System.MulticastDelegate` alone, C# standard
    // `delegates.md` 21.1 and 21.2
    if name != other && [name, other].into_iter().any(is_a_delegate) {
        let is_a_base = matches!(
            other,
            "Delegate" | "MulticastDelegate" | "ICloneable" | "ISerializable"
        );
        return if is_a_base && is_a_delegate(name) {
            Conversion::Implicit
        } else {
            Conversion::None
        };
    }
    if name == other {
        // constraint: a construction converts to another of its generic type only through the variance of its type
        // parameters, C# standard `conversions.md` 10.2.8, which the texts do not tell
        return if taken.is_empty() {
            to_itself(name, below)
        } else {
            Conversion::Unknown
        };
    }
    match below(name, other) {
        Some(true) if given.is_empty() || given == taken => Conversion::Implicit,
        Some(false)
            if name == "Object" || !matches!(other, "Enum" | "Delegate" | "MulticastDelegate") =>
        {
            Conversion::None
        }
        _ => Conversion::Unknown,
    }
}

const fn to_known(is_below: Option<bool>) -> Conversion {
    match is_below {
        Some(false) => Conversion::None,
        _ => Conversion::Unknown,
    }
}

fn typed_or_same(ty: &str, parameter: &str, below: &IsBelow<'_>) -> Conversion {
    if ty == parameter {
        to_itself(ty, below)
    } else if parameter == "Object" {
        Conversion::Implicit
    } else {
        typed(ty, parameter, below)
    }
}

/// The type of the elements of `ty` and its rank, as the commas between its brackets, where it is one of an array.
pub(crate) fn array(ty: &str) -> Option<(&str, &str)> {
    ty.strip_suffix(']')?.rsplit_once('[')
}

// constraint: an array converts to an array of its rank and of a type its elements convert to by reference, to
// `System.Array` and the interfaces that implements, and one of a single dimension to those `IList<T>` does, C#
// standard `conversions.md` 10.2.8
fn from_array(element: &str, rank: &str, parameter: &str, below: &IsBelow<'_>) -> Conversion {
    if let Some((other, other_rank)) = array(parameter) {
        if element.contains('$') || other.contains('$') {
            return Conversion::Unknown;
        }
        if rank != other_rank {
            return Conversion::None;
        }
        let conversion = typed_or_same(element, other, below);
        let is_a_value = is_a_value_type(element.trim_end_matches('?'), below);
        return match (conversion, is_a_value) {
            (Conversion::Implicit, Some(true)) => Conversion::None,
            (Conversion::Implicit, None) => Conversion::Unknown,
            _ => conversion,
        };
    }
    let (name, given) = construction(parameter);
    match below("Array", name) {
        Some(true) if !given.is_empty() && !rank.is_empty() => Conversion::None,
        Some(true) if given.is_empty() || given == element => Conversion::Implicit,
        Some(false) => Conversion::None,
        _ => Conversion::Unknown,
    }
}

/// The type `ty`, a type as the source writes it, as [`crate::arguments::whole`] writes one, a tuple, a pointer
/// or `dynamic` as [`UNKNOWN`].
fn spelled(ty: &str) -> String {
    let ty = ty.trim();
    if let Some(inner) = ty.strip_suffix('?') {
        return spelled(inner) + "?";
    }
    if ty.ends_with(']') {
        let (mut of, mut ranks) = (ty, String::new());
        while let Some((element, rank)) = array(of) {
            of = element.trim_end();
            ranks = ranks + "[" + rank.trim() + "]";
        }
        return spelled(of) + &ranks;
    }
    if ty.starts_with('(') || ty.ends_with('*') || ty == "dynamic" {
        return UNKNOWN.to_owned();
    }
    let (written, count) = without_type_arguments(ty);
    let name = written.rsplit(['.', ':']).next().unwrap_or(written).trim();
    let name = system_type(name).trim_start_matches('@');
    if count == 0 {
        return name.to_owned();
    }
    let taken = ty[written.len()..].trim().trim_start_matches('<');
    let taken = taken.strip_suffix('>').unwrap_or(taken);
    let taken: Vec<String> = top_level(taken).map(spelled).collect();
    let taken = taken.join(",");
    if name == "Nullable" {
        taken + "?"
    } else {
        format!("{name}`{count}<{taken}>")
    }
}

// constraint: `Value` and `HasValue` of a nullable value type are members of `Nullable<T>`, C# standard `types.md`
// 8.3.12, and a `?` does not tell it from an annotated reference type
/// The type of the field or the property `member` that `signature` spells, read of a value of the type `of`; `None`
/// where its type names what reads as a type parameter.
pub(crate) fn member_type(of: &str, member: &str, signature: &str) -> Option<String> {
    if of.ends_with('?') && matches!(member, "Value" | "HasValue") {
        return None;
    }
    let ty = type_declared(signature)?;
    if tokens(ty).any(is_type_parameter) {
        return None;
    }
    let is_constant = signature.split_whitespace().any(|word| word == "const");
    Some(if is_constant {
        of_a_constant(spelled(ty))
    } else {
        spelled(ty)
    })
}

/// `ty`, the type of a constant whose value the text does not tell, marked where another type may take that value.
pub(crate) fn of_a_constant(ty: String) -> String {
    if !matches!(ty.as_str(), "Boolean" | "Char") && NUMERIC.iter().any(|(name, _)| *name == ty) {
        ty + "=" + UNKNOWN
    } else {
        ty
    }
}

// constraint: a type declares an implicit conversion of its own as an operator of the modifier `implicit`, C# standard
// `classes.md` 15.10.4
/// The name of the type that the implicit conversion `signature` spells converts to, `None` for any other member.
pub(crate) fn converts_to(signature: &str) -> Option<String> {
    let (_, operator) = signature.split_once(" operator ")?;
    if !is_declared(signature, "implicit") {
        return None;
    }
    let mut target = spelled(operator.split('(').next()?);
    target.truncate(construction(&target).0.len());
    Some(target)
}

// constraint: a signed integral type is a better conversion target than an unsigned one, C# standard `expressions.md`
// 12.6.4.7, which counts where a constant converts to both, as `1` does to `long` and to `ulong`
/// Whether a parameter of the type `one` is better for an argument than one of the type `other`, neither of which
/// converts to the other.
pub(crate) fn is_preferred(one: &str, other: &str) -> bool {
    let is_one_of = |ty: &str, of: &[&str]| of.contains(&ty.trim_end_matches('?'));
    is_one_of(one, &["SByte", "Int16", "Int32", "IntPtr", "Int64"])
        && is_one_of(other, &["Byte", "UInt16", "UInt32", "UIntPtr", "UInt64"])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Circle` is a `Shape` and an `IShape`, `Color` an enumeration, `Size` a structure, and nothing is known of
    /// `Other`.
    fn below(one: &str, other: &str) -> Option<bool> {
        let above: &[&str] = match one {
            "Circle" => &["Shape", "IShape"],
            "Shape" => &["IShape"],
            "Color" => &["Enum", "ValueType"],
            "Size" => &["ValueType"],
            "Array" => &["IEnumerable", "IEnumerable`1"],
            "Other" => return None,
            _ => &[],
        };
        (other != "Other").then(|| above.contains(&other))
    }

    fn converted(argument: &str, parameters: &[&str]) -> Vec<Conversion> {
        (parameters.iter())
            .map(|parameter| conversion(argument, parameter, &below))
            .collect()
    }

    #[test]
    fn a_number_converts_to_the_wider_types_and_a_constant_to_each_that_holds_it() {
        use Conversion::{Identity, Implicit, None, Unknown};

        let to = [
            "Int32", "Int64", "Byte", "SByte", "String", "Color", "Object",
        ];
        assert_eq!(
            converted("Int32", &to),
            [Identity, Implicit, None, None, None, None, Implicit]
        );
        assert_eq!(
            converted("Int32=255", &to),
            [Identity, Implicit, Implicit, None, None, None, Implicit]
        );
        for zero in ["Int32=0", "Int64=?", "Single=?"] {
            assert_eq!(
                converted(zero, &["Color", "Other", "Shape"]),
                [Unknown, Unknown, None]
            );
        }
        assert_eq!(
            converted("Int32=?", &to),
            [
                Identity, Implicit, Unknown, Unknown, None, Unknown, Implicit
            ]
        );
        assert_eq!(
            converted("Int32=-127", &["SByte", "Byte", "UInt64", "Color"]),
            [Implicit, None, None, None]
        );
        assert_eq!(
            converted("Int32=-255", &["SByte", "Int16"]),
            [Unknown, Implicit]
        );
        assert_eq!(
            converted("Int64=?", &["UInt64", "UInt32", "Double"]),
            [Unknown, None, Implicit]
        );
        assert_eq!(converted("Char", &["Int32", "Byte"]), [Implicit, None]);
    }

    #[test]
    fn a_null_converts_to_each_type_that_is_not_a_value_type() {
        use Conversion::{Implicit, None, Unknown};

        assert_eq!(
            converted(
                NULL,
                &["String", "Int32?", "Shape", "Int32", "Size", "Other"]
            ),
            [Implicit, Implicit, Implicit, None, None, Unknown]
        );
    }

    #[test]
    fn a_nullable_value_converts_to_no_value_type_of_its_own() {
        use Conversion::{Identity, Implicit, None};

        assert_eq!(
            converted("Int32?", &["Int32?", "Int64?", "Int32", "Object"]),
            [Identity, Implicit, None, Implicit]
        );
        assert_eq!(
            converted("Int32", &["Int32?", "Int64?"]),
            [Implicit, Implicit]
        );
        assert_eq!(
            converted("Color?", &["ValueType", "Enum"]),
            [Implicit, Implicit]
        );
        assert_eq!(converted("String?", &["String"]), [Identity]);
        assert_eq!(converted("Object?", &["Object"]), [Identity]);
    }

    #[test]
    fn a_reference_converts_to_the_types_above_its_own_and_an_array_by_its_elements() {
        use Conversion::{Identity, Implicit, None, Unknown};

        assert_eq!(
            converted("Circle", &["Circle", "IShape", "Size", "Other", "$T"]),
            [Identity, Implicit, None, Unknown, Unknown]
        );
        assert_eq!(
            converted(
                "Circle[]",
                &["Shape[]", "Object[]", "IEnumerable`1<Circle>", "Shape"]
            ),
            [Implicit, Implicit, Implicit, None]
        );
        assert_eq!(converted("Size[]", &["Object[]", "Size[,]"]), [None, None]);
        assert_eq!(
            converted(
                "String[,]",
                &[
                    "Object[,]",
                    "Object[]",
                    "IEnumerable`1<String>",
                    "IEnumerable"
                ]
            ),
            [Implicit, None, None, Implicit]
        );
        assert_eq!(
            converted("Size?[]", &["Object[]", "Size?[]"]),
            [None, Identity]
        );
        assert_eq!(converted("Other[]", &["Object[]"]), [Unknown]);
        assert_eq!(
            converted("Size[,][]", &["Object[]", "Object[,]"]),
            [Implicit, None]
        );
        assert_eq!(
            converted("List`1<Shape>", &["List`1<Shape>", "List`1<Circle>"]),
            [Identity, Unknown]
        );
        assert_eq!(
            converted("List`1<Other>", &["List`1<Other>", "Object"]),
            [Unknown, Implicit]
        );
    }

    #[test]
    fn an_argument_meets_a_parameter_of_its_mode_and_of_its_own_type() {
        use Conversion::{Identity, None, Unknown};

        assert_eq!(
            converted(
                "out Int32",
                &["out Int32", "out Int64", "Int32", "out $T", "?"]
            ),
            [Identity, None, None, Unknown, Unknown]
        );
        assert_eq!(
            converted("Int32", &["in Int32", "ref Int32"]),
            [Identity, None]
        );
        assert_eq!(converted("ref Int32", &["in Int32"]), [Unknown]);
    }

    #[test]
    fn an_anonymous_function_converts_to_no_delegate_of_another_count_or_result() {
        use Conversion::{None, Unknown};

        let to = [
            "Action",
            "Action`1<Int32>",
            "Func`2<Int32,Int32>",
            "Predicate`1<Int32>",
            "Int32",
        ];
        assert_eq!(
            converted("#1", &to),
            [None, Unknown, Unknown, Unknown, None]
        );
        assert_eq!(converted("#1s", &to), [None, Unknown, None, Unknown, None]);
        assert_eq!(converted("#1v", &to), [None, None, Unknown, Unknown, None]);
        assert_eq!(
            converted("#_", &["Expression`1<Func`1<Int32>>", "Shape"]),
            [Unknown, Unknown]
        );
    }

    #[test]
    fn an_implicit_operator_converts_to_the_type_it_names_and_an_explicit_one_to_none() {
        assert_eq!(
            converts_to("public static implicit operator Fx.Token(bool value)").as_deref(),
            Some("Token")
        );
        assert_eq!(
            converts_to("public static implicit operator Box<int>(Token token)").as_deref(),
            Some("Box`1")
        );
        assert_eq!(
            converts_to("public static explicit operator int(Token token)"),
            None
        );
        assert_eq!(converts_to("public int Implicit(Token token)"), None);
    }

    #[test]
    fn a_member_s_type_is_read_from_its_signature() {
        let read = |of, member, signature| member_type(of, member, signature);

        assert_eq!(
            read(
                "Fx",
                "All",
                "public Dictionary<string, Models.Item[]> All { get; }"
            )
            .as_deref(),
            Some("Dictionary`2<String,Item[]>")
        );
        assert_eq!(read("Fx", "Rank", "int? Rank").as_deref(), Some("Int32?"));
        assert_eq!(
            read("Fx", "Grids", "int[][,] Grids").as_deref(),
            Some("Int32[,][]")
        );
        assert_eq!(read("Fx`1", "Item", "public T Item"), None);
        assert_eq!(read("Size?", "Value", "int Value"), None);
        assert_eq!(
            read("Fx", "Most", "public const int Most").as_deref(),
            Some("Int32=?")
        );
    }
}
