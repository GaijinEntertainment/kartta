//! The type arguments a C# type writes, read from a receiver's declared type and from a type declaration's signature.

use std::borrow::Cow;

use kartta_lang::IsBelow;
use kartta_lang::arguments::UNKNOWN;
use kartta_lang::tree::{named_child_nodes, preorder, text, uncommented};
use tree_sitter::Node;

use crate::overrides::{is_type_parameter, system_type, tokens, top_level, without_type_arguments};
use crate::walk::names::Names;
use crate::walk::{name_text, with_arity};

/// The declarations that may declare type parameters a type written inside them names.
const DECLARES_TYPE_PARAMETERS: &[&str] = &[
    "class_declaration",
    "struct_declaration",
    "interface_declaration",
    "record_declaration",
    "delegate_declaration",
    "method_declaration",
    "local_function_statement",
];

/// The keywords that open a type declaration, `record struct` and `record class` among them.
const DECLARES_A_TYPE: &[&str] = &["class", "struct", "interface", "record", "enum"];

/// The arguments the type `node` writes for its last name, `<Dictionary<String,Int32>>` for
/// `Fx.Box<Dictionary<string, int>>`, each read as [`tokens`] reads a type: by its last name, so `Left.Item` and
/// `Right.Item` spell alike, and a nullable value type as its underlying type. Each is written without spaces, or `?`
/// where it is an array, a tuple, a pointer or a function pointer, and a type parameter of a declaration around `node`
/// is written `?` wherever it stands, `<List<?>>`; a name `names` reads as a using alias is read as the type it stands
/// for. `None` for a type that writes no arguments, or none but `?`.
pub(crate) fn written(node: Node<'_>, source: &[u8], names: &Names<'_>) -> Option<String> {
    let arguments = match node.kind() {
        "generic_name" => {
            named_child_nodes(node).find(|part| part.kind() == "type_argument_list")?
        }
        "qualified_name" | "alias_qualified_name" => {
            return written(node.child_by_field_name("name")?, source, names);
        }
        "nullable_type" => return written(node.child_by_field_name("type")?, source, names),
        _ => return None,
    };
    let variables = type_parameters_around(node, source);
    let mut spelled = String::from("<");
    let mut known = false;
    for (at, argument) in named_child_nodes(arguments).enumerate() {
        if at > 0 {
            spelled.push(',');
        }
        let written = match argument.kind() {
            "array_type" | "tuple_type" | "pointer_type" | "function_pointer_type" => {
                Cow::Borrowed("")
            }
            _ => unaliased(argument, source, names).map_or_else(
                || String::from_utf8_lossy(&source[argument.byte_range()]),
                Cow::Owned,
            ),
        };
        let start = spelled.len();
        for token in tokens(&written) {
            let is_variable = variables.contains(&token.as_bytes());
            spelled.push_str(if is_variable { "?" } else { token });
        }
        if spelled.len() == start {
            spelled.push('?');
        }
        known |= &spelled[start..] != "?";
    }
    spelled.push('>');
    known.then_some(spelled)
}

/// The type `node` writes, as [`kartta_lang::arguments`] writes one: by the name the graph holds each of its types
/// under, a predefined type's keyword read as its `System` type and a using alias as what it stands for, with its type
/// arguments, its array ranks and its `?`, and a name `is_variable` takes as a type parameter; [`UNKNOWN`] for `var`.
pub(crate) fn whole(
    node: Node<'_>,
    source: &[u8],
    names: &Names<'_>,
    is_variable: &dyn Fn(&str) -> bool,
) -> String {
    let mut writer = Writer {
        source,
        names,
        is_variable,
        written: String::new(),
    };
    writer.ty(node);
    writer.written
}

struct Writer<'w> {
    source: &'w [u8],
    names: &'w Names<'w>,
    is_variable: &'w dyn Fn(&str) -> bool,
    written: String,
}

impl Writer<'_> {
    fn ty(&mut self, node: Node<'_>) {
        match node.kind() {
            "predefined_type" => self.written += system_type(&text(node, self.source)),
            "identifier" => {
                let name = name_text(node, self.source);
                if (self.is_variable)(&name) {
                    self.written.push('$');
                    self.written += &name;
                } else {
                    self.written += self.names.aliased_type(&name).unwrap_or(&name);
                }
            }
            "generic_name" => {
                let mut parts = named_child_nodes(node);
                let name = parts.find(|part| part.kind() == "identifier");
                let arguments = parts.find(|part| part.kind() == "type_argument_list");
                let name = name.map_or_else(String::new, |name| name_text(name, self.source));
                // constraint: `T?` is shorthand for `System.Nullable<T>`, C# standard `types.md` 8.3.12
                let underlying = arguments.filter(|_| name == "Nullable");
                if let Some(ty) = underlying.and_then(|arguments| arguments.named_child(0)) {
                    self.ty(ty);
                    self.written.push('?');
                    return;
                }
                self.written += &with_arity(name, arguments);
                if let Some(arguments) = arguments {
                    self.list(arguments, ['<', '>']);
                }
            }
            "array_type" => self.array(node),
            "nullable_type" => {
                self.field(node, "type");
                self.written.push('?');
            }
            "pointer_type" => {
                self.field(node, "type");
                self.written.push('*');
            }
            "qualified_name" | "alias_qualified_name" => self.field(node, "name"),
            "ref_type" | "scoped_type" | "tuple_element" => self.field(node, "type"),
            "tuple_type" => self.list(node, ['(', ')']),
            _ => self.written += UNKNOWN,
        }
    }

    fn field(&mut self, node: Node<'_>, field: &str) {
        match node.child_by_field_name(field) {
            Some(ty) => self.ty(ty),
            None => self.written += UNKNOWN,
        }
    }

    fn list(&mut self, node: Node<'_>, [open, close]: [char; 2]) {
        self.written.push(open);
        for (at, part) in named_child_nodes(node).enumerate() {
            if at > 0 {
                self.written.push(',');
            }
            self.ty(part);
        }
        self.written.push(close);
    }

    // constraint: the first of several rank specifiers is the outermost array's, C# standard `arrays.md` 17.2.1, and
    // the text of a type writes it last
    fn array(&mut self, node: Node<'_>) {
        let mut ranks = String::new();
        let mut of = Some(node);
        while let Some(array) = of.filter(|of| of.kind() == "array_type") {
            let rank = (array.child_by_field_name("rank")).map(|rank| text(rank, self.source));
            ranks.push('[');
            ranks.extend(
                rank.iter()
                    .flat_map(|rank| rank.chars())
                    .filter(|&c| c == ','),
            );
            ranks.push(']');
            of = array.child_by_field_name("type");
        }
        match of {
            Some(ty) => self.ty(ty),
            None => self.written += UNKNOWN,
        }
        self.written += &ranks;
    }
}

/// The names of the type parameters that the declarations around `node` declare.
pub(crate) fn type_parameters_around<'s>(node: Node<'_>, source: &'s [u8]) -> Vec<&'s [u8]> {
    std::iter::successors(node.parent(), Node::parent)
        .filter(|at| DECLARES_TYPE_PARAMETERS.contains(&at.kind()))
        .flat_map(|at| named_child_nodes(at).filter(|part| part.kind() == "type_parameter_list"))
        .flat_map(named_child_nodes)
        .filter_map(|parameter| parameter.child_by_field_name("name"))
        .map(|name| &source[name.byte_range()])
        .map(|name| name.strip_prefix(b"@").unwrap_or(name))
        .collect()
}

// constraint: a name stands for what a using alias names only where it has no type arguments, no type parameter of a
// declaration around it has the name, and no name qualifies it, C# standard `basic-concepts.md`:1002-1014 and 1031
/// The text of `node`, a type or the base types of a declaration, without its comments and with the type it stands for
/// in the place of each name that `names` reads as a using alias; `None` where it holds no such name. A qualified
/// name stays as written, since the comparison of two types reads its last name alone.
pub(crate) fn unaliased(node: Node<'_>, source: &[u8], names: &Names<'_>) -> Option<String> {
    if !names.has_aliases() {
        return None;
    }
    let mut read = String::new();
    let mut from = node.start_byte();
    preorder(node, |part| {
        if part.kind() == "identifier"
            && let Ok(name) = std::str::from_utf8(&source[part.byte_range()])
            && let name = name.trim_start_matches('@')
            && let Some(target) = names.aliased(name)
            && part.parent().is_some_and(|around| {
                !matches!(
                    around.kind(),
                    "generic_name" | "qualified_name" | "alias_qualified_name"
                ) && around.child_by_field_name("name") != Some(part)
            })
            && !type_parameters_around(part, source).contains(&name.as_bytes())
        {
            read += &uncommented(node, from..part.start_byte(), source);
            read += target;
            from = part.end_byte();
        }
        part.kind() != "argument_list"
    });
    (from > node.start_byte()).then(|| read + &uncommented(node, from..node.end_byte(), source))
}

// constraint: a class implements a constructed interface with the type arguments its base types give it, and may
// implement several constructions of one generic interface, C# standard `interfaces.md` 19.6.3; a construction
// converts to another of its generic type only where, at each type parameter, the arguments are one type, or the
// parameter is declared `out` and its argument converts to the other's, or `in` and the other's converts to it,
// `interfaces.md` 19.2.3.3, and a class or an interface converts to the classes and interfaces it derives from or
// implements, `conversions.md` 10.2.8; two constructed types are one type only where they are constructed from one
// generic type, `types.md` 8.4.3, and a type parameter may stand for any type its constraints admit, `types.md` 8.5
/// Whether a class is no instance of the generic type whose declaration has the signature `declared` with `arguments`,
/// as [`written`] spells them. `writers` are the signatures of the types at or above the class that name the generic
/// type among their base types, and the class is an instance of each construction they write. It is ruled out where
/// every construction that one of them writes differs from the receiver's at some position, and every construction that
/// the others write does too, or names no type at any position.
///
/// Two types at a position whose type parameter `declared` gives no variance differ where their spellings do, or, where
/// one holds a type parameter among its own arguments, where their generic types do. At one declared `out` they differ
/// where `below` says the writer's type is not the receiver's or below it, at one declared `in` where it says the
/// receiver's type is not the writer's or below it, each type asked for by its [`graph_name`]. A position names no type
/// where the writer writes an array, a tuple, a type parameter of its own, or a name that reads as one, `T` or `T` and
/// a word, as a type around it may declare, or where `arguments` holds `?`.
pub(crate) fn rule_out(
    declared: &str,
    writers: &mut dyn Iterator<Item = &str>,
    arguments: &str,
    below: &IsBelow<'_>,
) -> bool {
    let declared: Vec<&str> = tokens(declared).collect();
    let Some((name, after)) = header(&declared) else {
        return false;
    };
    let Some(generic) = parameters(&declared[after..]) else {
        return false;
    };
    let Some(arguments) = arguments
        .strip_prefix('<')
        .and_then(|inner| inner.strip_suffix('>'))
    else {
        return false;
    };
    let arguments: Vec<&str> = top_level(arguments).collect();
    if arguments.len() != generic.len() {
        return false;
    }
    let mut ruled_out = false;
    for writer in writers {
        let (mut differs, mut names_none) = (false, false);
        let writer: Vec<&str> = tokens(writer).collect();
        let Some((_, after)) = header(&writer) else {
            continue;
        };
        let rest = &writer[after..];
        let own = parameters(rest).unwrap_or_default();
        let is_variable = |word: &str| {
            is_type_parameter(word) || own.iter().any(|&(variable, _)| variable == word)
        };
        let differ = |one: &str, other: &str, variance: Option<&str>| {
            if other == "?" || !names_a_type(one, &is_variable) {
                return None;
            }
            Some(match variance {
                None if other.contains('?') || tokens(one).any(is_variable) => {
                    graph_name(one) != graph_name(other)
                }
                None => one != other,
                Some("out") => below(&graph_name(one), &graph_name(other)) == Some(false),
                Some(_) => below(&graph_name(other), &graph_name(one)) == Some(false),
            })
        };
        for written in base_arguments(&rest[enclosed(rest).unwrap_or(0)..], name) {
            let written: Vec<&str> = top_level(&written).collect();
            if written.len() != generic.len() {
                continue;
            }
            let at_some_position = (written.iter().zip(&arguments).zip(&generic))
                .filter_map(|((&one, &other), &(_, variance))| differ(one, other, variance))
                .max();
            match at_some_position {
                Some(false) => return false,
                Some(true) => differs = true,
                None => names_none = true,
            }
        }
        ruled_out |= differs && !names_none;
    }
    ruled_out
}

/// The name the graph holds the type `argument` under, its last name and after a backtick the count of the type
/// arguments it writes, ``Entry`1`` for `Map<String>.Entry<Item>`.
fn graph_name(argument: &str) -> Cow<'_, str> {
    let (written, count) = without_type_arguments(argument);
    let name = written.rsplit('.').next().unwrap_or(written);
    if count == 0 {
        Cow::Borrowed(name)
    } else {
        Cow::Owned(format!("{name}`{count}"))
    }
}

/// Whether `argument`, a type argument as [`base_arguments`] spells it, names a type [`written`] spells alike: no
/// array, tuple, pointer or function pointer, and no name `is_variable` holds.
fn names_a_type(argument: &str, is_variable: &impl Fn(&str) -> bool) -> bool {
    !argument.is_empty()
        && !argument.starts_with('(')
        && !argument.ends_with(']')
        && !argument.contains('*')
        && !is_variable(argument)
}

/// The name a type declaration's `tokens` declare, the first name after a keyword that declares a type, and the index
/// of the token after it.
fn header<'t>(tokens: &[&'t str]) -> Option<(&'t str, usize)> {
    (1..tokens.len()).find_map(|at| {
        let (keyword, name) = (tokens[at - 1], tokens[at]);
        (DECLARES_A_TYPE.contains(&keyword)
            && name.starts_with(|c: char| c.is_alphanumeric() || c == '_')
            && !DECLARES_A_TYPE.contains(&name))
        .then_some((name, at + 1))
    })
}

/// The type parameters a declaration's `tokens`, from just after its name, open with, each with the variance it is
/// declared with, `in` or `out`; `None` where they open with none.
fn parameters<'t>(tokens: &[&'t str]) -> Option<Vec<(&'t str, Option<&'t str>)>> {
    let end = enclosed(tokens)?;
    let mut parameters = Vec::new();
    let (mut brackets, mut starts, mut variance) = (0_usize, true, None);
    for &token in &tokens[1..end - 1] {
        match token {
            "[" => brackets += 1,
            "]" => brackets = brackets.saturating_sub(1),
            _ if brackets > 0 => {}
            "," => starts = true,
            "in" | "out" if starts => variance = Some(token),
            word if starts => {
                parameters.push((word, variance));
                (starts, variance) = (false, None);
            }
            _ => {}
        }
    }
    Some(parameters)
}

/// The index past the `>` that closes the `<` `tokens` open with, `None` where they open with none.
fn enclosed(tokens: &[&str]) -> Option<usize> {
    if tokens.first() != Some(&"<") {
        return None;
    }
    let mut depth = 0_usize;
    for (at, &token) in tokens.iter().enumerate() {
        match token {
            "<" => depth += 1,
            ">" => {
                depth -= 1;
                if depth == 0 {
                    return Some(at + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// The arguments each entry of a declaration's base types `tokens` that names the type `name` gives it, each list
/// without its `<` and `>` and written without spaces: outside a parameter list and any other type's arguments, and
/// before the constraint clauses.
fn base_arguments(tokens: &[&str], name: &str) -> Vec<String> {
    let (mut angles, mut parens) = (0_usize, 0_usize);
    let mut named = Vec::new();
    for (at, &token) in tokens.iter().enumerate() {
        match token {
            "<" => angles += 1,
            ">" => angles = angles.saturating_sub(1),
            "(" => parens += 1,
            ")" => parens = parens.saturating_sub(1),
            "where" if angles == 0 && parens == 0 => break,
            _ if token == name && angles == 0 && parens == 0 => {
                named.extend(
                    enclosed(&tokens[at + 1..]).map(|end| tokens[at + 2..at + end].concat()),
                );
            }
            _ => {}
        }
    }
    named
}

#[cfg(test)]
mod tests {
    use super::rule_out as rule_out_by;

    /// A hierarchy where `Item`, `Flag` and `Spec<T>` derive from `Spec`, and `Spec` implements `ISpec`.
    fn below(one: &str, other: &str) -> Option<bool> {
        let above = |name: &str| -> Option<&[&str]> {
            match name {
                "Item" | "Flag" | "Spec`1" => Some(&["Spec", "ISpec"]),
                "Spec" => Some(&["ISpec"]),
                "ISpec" => Some(&[]),
                _ => None,
            }
        };
        let ancestors = above(one)?;
        above(other)?;
        Some(one == other || ancestors.contains(&other))
    }

    /// Whether the types whose signatures are the lines of `writers` rule a class out.
    fn rule_out(declared: &str, writers: &str, arguments: &str) -> bool {
        rule_out_by(declared, &mut writers.lines(), arguments, &below)
    }

    #[test]
    fn a_class_that_gives_the_type_other_arguments_is_ruled_out() {
        let declared = "public interface IBox<T> where T : class";
        assert!(rule_out(
            declared,
            "public class StrBox : IBox<string>",
            "<Boolean>"
        ));
        assert!(!rule_out(
            declared,
            "public class BoolBox : Fx.IBox<System.Boolean>",
            "<Boolean>"
        ));
        assert!(!rule_out(
            declared,
            "internal sealed class Flag : IBox<bool?>",
            "<Boolean>"
        ));
        assert!(rule_out(
            declared,
            "public sealed partial class Holder(IBox<bool> inner) : Base<bool>, IBox<string>",
            "<Boolean>"
        ));
    }

    #[test]
    fn a_class_that_names_one_construction_of_the_type_with_the_receiver_s_arguments_is_not_ruled_out()
     {
        let declared = "public interface IHandler<TEvent>";
        let writer = "public class Both : IHandler<Started>, IHandler<Stopped>";
        assert!(!rule_out(declared, writer, "<Stopped>"));
        assert!(rule_out(declared, writer, "<Paused>"));
    }

    #[test]
    fn a_class_is_ruled_out_by_no_parent_where_another_gives_the_type_the_receiver_s_arguments() {
        let declared = "public interface IBox<TKey, T>";
        let both = "public interface IItems<T> : IBox<Item, T>\npublic interface IFlags<T> : IBox<Flag, T>";
        assert!(!rule_out(declared, both, "<Item,String>"));
        assert!(!rule_out(declared, both, "<Flag,?>"));
        assert!(rule_out(declared, both, "<Spec,String>"));
        let open = "public interface IAny<TKey, T> : IBox<TKey, T>\npublic interface IItems<T> : IBox<Item, T>";
        assert!(rule_out(declared, open, "<Flag,String>"));
        assert!(!rule_out(declared, open, "<Item,String>"));
        let other = "public class Items<T> : IBox<Item, T>, IBox<Flag>";
        assert!(rule_out(declared, other, "<Flag,String>"));
        let named_as_a_variable = "public class Both : IBox<TItem, string>, IBox<Flag, string>";
        assert!(!rule_out(declared, named_as_a_variable, "<TItem,?>"));
        let performer = "public interface IPerformer<in TSpec>";
        let flag = "public interface IFlagPerformer : IPerformer<Flag>";
        let any = "public interface IAnyPerformer : IPerformer<object>";
        assert!(rule_out(performer, flag, "<Item>"));
        assert!(!rule_out(performer, &format!("{flag}\n{any}"), "<Item>"));
    }

    #[test]
    fn a_type_parameter_an_array_a_tuple_and_no_arguments_rule_out_nothing() {
        let declared = "public interface IBox<T>";
        for writer in [
            "public class Any<TItem> : IBox<TItem>",
            "public class Inner : IBox<TOuter>",
            "public class Raw : IBox",
            "public class Many : IBox<int[]>",
            "public class Pair : IBox<(int, string)>",
        ] {
            assert!(!rule_out(declared, writer, "<String>"), "{writer}");
        }
        assert!(!rule_out(
            declared,
            "public class StrBox : IBox<string>",
            "<?>"
        ));
        assert!(!rule_out(
            declared,
            "public class Constrained<U> : IBox<string> where U : IBox<int>",
            "<String>"
        ));
    }

    #[test]
    fn a_generic_argument_around_a_type_parameter_differs_where_its_generic_type_does() {
        let declared = "public interface IBox<T>";
        let lists = "public class Lists<U> : IBox<List<U>>";
        for arguments in ["<String>", "<Set<?>>", "<List<?,?>>", "<List>"] {
            assert!(rule_out(declared, lists, arguments), "{arguments}");
        }
        for arguments in ["<List<?>>", "<List<String>>", "<?>"] {
            assert!(!rule_out(declared, lists, arguments), "{arguments}");
        }
        let names = "public class Names : IBox<Fx.List<string>>";
        assert!(!rule_out(declared, names, "<List<?>>"));
        assert!(rule_out(declared, names, "<List<Boolean>>"));
        let nested = "public class Entries<U> : IBox<Map<U>.Entry>";
        assert!(!rule_out(declared, nested, "<Map<String>.Entry>"));
        assert!(rule_out(declared, nested, "<Map<String>.Key>"));
    }

    #[test]
    fn a_generic_argument_of_a_variant_parameter_converts_as_its_generic_type_does() {
        let performer = "public interface IPerformer<in TSpec>";
        let spec = "public class SpecPerformer : IPerformer<Spec>";
        assert!(!rule_out(performer, spec, "<Spec<?>>"));
        assert!(!rule_out(performer, spec, "<Spec<String>>"));
        let generic = "public class GenericPerformer<U> : IPerformer<Spec<U>>";
        assert!(rule_out(performer, generic, "<Spec>"));
        assert!(rule_out(performer, generic, "<Item>"));
        for arguments in [
            "<Spec<?>>",
            "<Spec<String>>",
            "<List<?>>",
            "<Spec<?,?>>",
            "<?>",
        ] {
            assert!(!rule_out(performer, generic, arguments), "{arguments}");
        }
        let source = "public interface ISource<out T>";
        assert!(!rule_out(
            source,
            "public class Specs<U> : ISource<Spec<U>>",
            "<Spec>"
        ));
        assert!(rule_out(
            source,
            "public class Items : ISource<Item>",
            "<Spec<?>>"
        ));
    }

    #[test]
    fn an_in_parameter_admits_a_class_whose_argument_the_receiver_s_converts_to() {
        let declared = "public interface IPerformer<in TSpec, TResult>";
        let flag = "public class FlagPerformer : IPerformer<Flag, Report>";
        assert!(rule_out(declared, flag, "<Item,Report>"));
        assert!(!rule_out(declared, flag, "<Flag,Report>"));
        assert!(rule_out(declared, flag, "<Flag,Receipt>"));
        let spec = "public class SpecPerformer : IPerformer<Spec, Report>";
        assert!(!rule_out(declared, spec, "<Item,Report>"));
        assert!(rule_out(declared, spec, "<ISpec,Report>"));
        let unknown = "public class ObjectPerformer : IPerformer<object, Report>";
        assert!(!rule_out(declared, unknown, "<Item,Report>"));
        assert!(!rule_out(declared, flag, "<Document,Report>"));
    }

    #[test]
    fn an_out_parameter_admits_a_class_whose_argument_converts_to_the_receiver_s() {
        let declared = "public interface ISource<[Marker] out T>";
        assert!(!rule_out(
            declared,
            "public record struct Items : ISource<Item>",
            "<Spec>"
        ));
        assert!(rule_out(
            declared,
            "public record struct Specs : ISource<Spec>",
            "<Item>"
        ));
        assert!(rule_out(
            declared,
            "public class Flags : ISource<Flag>",
            "<Item>"
        ));
        assert!(!rule_out(
            declared,
            "public class Strings : ISource<string>",
            "<Item>"
        ));
    }
}
