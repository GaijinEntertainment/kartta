//! The types of a call's arguments and of a definition's parameters, as a language that sets
//! [`Conventions::argument_conversions`](crate::Conventions::argument_conversions) writes them.
//!
//! [`CallRef::argument_types`](crate::CallRef) and [`Symbol::parameter_types`](crate::Symbol) carry them from an
//! extraction to the graph as text. A type is a name that the graph holds a type under, then the types it is
//! constructed with, if any, between `<` and `>` and after a `,` each but the first, `` List`1<Item> ``. A type
//! parameter is written after a `$`, and an array of a type as that type and its brackets, with a `,` in them for each
//! dimension past the first, so an array of arrays ends in the brackets of the outer one. A word before a type and a
//! space say how it is passed, `out Item`. The type of a member of a type's value, or of the type, is that type, a `.`
//! and the member's name, `Item.Owner.Name`, which the graph reads through the members it holds. Whatever else a
//! language writes, only its own [`ArgumentConversions`](crate::ArgumentConversions) reads.

/// How an argument converts to the type of a parameter, or a value of one type to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Conversion {
    /// Its type is that type.
    Identity,
    /// The language converts it with no cast.
    Implicit,
    /// The language has no such conversion, so the parameter does not take the argument.
    None,
    /// The language cannot tell from the two texts.
    Unknown,
}

/// The text of an argument whose type the extraction cannot tell.
pub const UNKNOWN: &str = "?";

/// The text of a null, which converts to a type and tells none.
pub const NULL: &str = "#null";

/// The text of an argument that names its parameter, whose place its own does not tell.
pub const NAMED: &str = ":";

/// What a call passes: the types a [`CallRef::argument_types`](crate::CallRef) text writes.
///
/// The text holds each argument's type after a `;` but the first, [`UNKNOWN`] or [`NAMED`], after the type arguments
/// the call writes, each after a `;` but the first, and a `|`, where it writes some. A constant's type is followed by a
/// `=` and what its value is known by.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Arguments<'t> {
    /// The type arguments the call writes.
    pub type_arguments: Vec<&'t str>,
    /// The type of each argument.
    pub types: Vec<&'t str>,
}

impl<'t> Arguments<'t> {
    /// Reads a call's text; `None` where an argument names its parameter, so the place of each is not its own.
    #[must_use]
    pub fn parse(text: &'t str) -> Option<Self> {
        let (type_arguments, types) = text.split_once('|').unwrap_or(("", text));
        let types: Vec<&str> = entries(types).collect();
        (!types.contains(&NAMED)).then(|| Self {
            type_arguments: entries(type_arguments).collect(),
            types,
        })
    }

    /// The `count` arguments of a call that records no text, none of a type the extraction can tell.
    #[must_use]
    pub fn untyped(count: usize) -> Self {
        Self {
            type_arguments: Vec::new(),
            types: vec![UNKNOWN; count],
        }
    }
}

/// What a definition takes: the parameters a [`Symbol::parameter_types`](crate::Symbol) text writes.
///
/// The text holds each [`Parameter`] after a `;` but the first, after the type parameters the definition declares, each
/// after a `;` but the first, and a `|`, where it declares some. A type parameter is its name, then after a `:` the
/// types it is constrained to, each after a `&` but the first. A `^` leads the text of a definition a call takes only
/// where no other of its type does.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Overload<'t> {
    /// Whether each other overload of its type that takes a call is preferred to it, as C# prefers one a class declares
    /// to one it overrides.
    pub is_last: bool,
    /// Each type parameter the definition declares, without the `$` its uses have, and the types that constrain it.
    pub type_parameters: Vec<(&'t str, Vec<&'t str>)>,
    /// The parameters, in order.
    pub parameters: Vec<Parameter<'t>>,
}

/// One parameter of a definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Parameter<'t> {
    /// Its type, or that of one element where it is [`variadic`](Self::variadic).
    pub ty: &'t str,
    /// Whether a call may leave it out, written `=` before the type.
    pub defaulted: bool,
    /// Whether it takes any number of arguments, or an array of them, written `*` before the type.
    pub variadic: bool,
    /// Whether it takes the value a call is written on, written `.` before the type.
    pub extended: bool,
}

impl<'t> Overload<'t> {
    /// Reads a definition's text.
    #[must_use]
    pub fn parse(text: &'t str) -> Self {
        let own = text.strip_prefix('^');
        let text = own.unwrap_or(text);
        let (type_parameters, parameters) = text.split_once('|').unwrap_or(("", text));
        Self {
            is_last: own.is_some(),
            type_parameters: entries(type_parameters)
                .map(|entry| {
                    let (name, constraints) = entry.split_once(':').unwrap_or((entry, ""));
                    let constraints = constraints.split('&').filter(|ty| !ty.is_empty());
                    (name, constraints.collect())
                })
                .collect(),
            parameters: entries(parameters).map(Parameter::parse).collect(),
        }
    }
}

impl<'t> Parameter<'t> {
    fn parse(entry: &'t str) -> Self {
        let mark = |mark| entry.strip_prefix(mark);
        Self {
            ty: entry.trim_start_matches(['=', '*', '.']),
            defaulted: mark('=').is_some(),
            variadic: mark('*').is_some(),
            extended: mark('.').is_some(),
        }
    }
}

fn entries(text: &str) -> impl Iterator<Item = &str> {
    text.split(';').filter(|entry| !entry.is_empty())
}

/// The types that `text`, the types a type is constructed with, holds, split at each `,` outside `<` and `>`, `(` and
/// `)`, `[` and `]`.
pub fn constructed_with(text: &str) -> impl Iterator<Item = &str> {
    let mut depth = 0_usize;
    text.split(move |c| {
        match c {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth = depth.saturating_sub(1),
            _ => {}
        }
        c == ',' && depth == 0
    })
}

/// The name `ty` spells and the types it is constructed with, `` List`1 `` and `Item` for `` List`1<Item> ``; no types
/// for one that ends in none, as an array does.
#[must_use]
pub fn construction(ty: &str) -> (&str, &str) {
    (ty.strip_suffix('>'))
        .and_then(|inner| inner.split_once('<'))
        .unwrap_or((ty, ""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_s_text_reads_each_type_argument_and_each_argument() {
        assert_eq!(
            Arguments::parse("Item;Map`2<Key,Item>|String;?;Int32=5"),
            Some(Arguments {
                type_arguments: vec!["Item", "Map`2<Key,Item>"],
                types: vec!["String", UNKNOWN, "Int32=5"],
            })
        );
        assert_eq!(Arguments::parse("String;:"), None);
    }

    #[test]
    fn a_definition_s_text_reads_each_type_parameter_and_each_parameter() {
        let read = Overload::parse("^T:class&IItem;U|.List`1<$T>;out Int32;=String;*$U[]");
        assert_eq!(
            read.type_parameters,
            [("T", vec!["class", "IItem"]), ("U", vec![])]
        );
        assert!(read.is_last && !Overload::parse("T|$T").is_last);
        let marks: Vec<_> = (read.parameters.iter())
            .map(|taken| (taken.ty, taken.extended, taken.defaulted, taken.variadic))
            .collect();
        assert_eq!(
            marks,
            [
                ("List`1<$T>", true, false, false),
                ("out Int32", false, false, false),
                ("String", false, true, false),
                ("$U[]", false, false, true),
            ]
        );
    }

    #[test]
    fn a_type_reads_its_name_and_the_types_it_is_constructed_with() {
        let (name, with) = construction("Map`2<Pair`2<A,B>,(A,B)>");
        assert_eq!(name, "Map`2");
        assert_eq!(
            constructed_with(with).collect::<Vec<_>>(),
            ["Pair`2<A,B>", "(A,B)"]
        );
        assert_eq!(construction("List`1<A>[]"), ("List`1<A>[]", ""));
    }
}
