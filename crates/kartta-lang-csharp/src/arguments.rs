//! The type arguments a C# type writes, read from a receiver's declared type and from a type declaration's signature.

use kartta_lang::tree::named_child_nodes;
use tree_sitter::Node;

use crate::overrides::{is_type_parameter, tokens, top_level};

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
/// where it is an array, a tuple, a pointer or a function pointer, or holds a type parameter of a declaration around
/// `node`; a name `aliased` reads as a using alias is read as the type it stands for. `None` for a type that writes no
/// arguments, or none but such.
pub(crate) fn written<'a>(
    node: Node<'_>,
    source: &[u8],
    aliased: &impl Fn(&str) -> Option<&'a str>,
) -> Option<String> {
    let arguments = match node.kind() {
        "generic_name" => {
            named_child_nodes(node).find(|part| part.kind() == "type_argument_list")?
        }
        "qualified_name" | "alias_qualified_name" => {
            return written(node.child_by_field_name("name")?, source, aliased);
        }
        "nullable_type" => return written(node.child_by_field_name("type")?, source, aliased),
        _ => return None,
    };
    let variables: Vec<&[u8]> = std::iter::successors(node.parent(), Node::parent)
        .filter(|at| DECLARES_TYPE_PARAMETERS.contains(&at.kind()))
        .flat_map(|at| named_child_nodes(at).filter(|part| part.kind() == "type_parameter_list"))
        .flat_map(named_child_nodes)
        .filter_map(|parameter| parameter.child_by_field_name("name"))
        .map(|name| &source[name.byte_range()])
        .collect();
    let mut spelled = String::from("<");
    let mut known = false;
    for (at, argument) in named_child_nodes(arguments).enumerate() {
        if at > 0 {
            spelled.push(',');
        }
        let written = std::str::from_utf8(&source[argument.byte_range()]).unwrap_or_default();
        let start = spelled.len();
        let mut names_a_type = !matches!(
            argument.kind(),
            "array_type" | "tuple_type" | "pointer_type" | "function_pointer_type"
        );
        for token in tokens(written) {
            if !names_a_type || variables.contains(&token.as_bytes()) {
                names_a_type = false;
                break;
            }
            match aliased(token) {
                Some(target) => spelled.extend(tokens(target)),
                None => spelled.push_str(token),
            }
        }
        if names_a_type && spelled.len() > start {
            known = true;
        } else {
            spelled.truncate(start);
            spelled.push('?');
        }
    }
    spelled.push('>');
    known.then_some(spelled)
}

// constraint: a class implements a constructed interface with the type arguments its base types give it, and may
// implement several constructions of one generic interface, C# standard `interfaces.md` 19.6.3; a constructed type
// converts to another construction of its generic type with other arguments only by a variance conversion, at a
// type parameter declared `in` or `out`, `interfaces.md` 19.2.3.3 and `conversions.md` 10.2.8
/// Whether a class whose declaration has the signature `writer` and names among its base types the generic type whose
/// declaration has the signature `declared` is no instance of that type with `arguments`, as [`written`] spells them:
/// whether `writer` writes arguments for the type, and each time that it does, at some position both name a type, two
/// types apart, where `declared` gives that position's type parameter no variance. Where `writer` writes a type
/// parameter of its own at a position, or a name that reads as one, `T` or `T` and a word, as a type around it may
/// declare, that position names none.
pub(crate) fn rule_out(declared: &str, writer: &str, arguments: &str) -> bool {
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
    let writer: Vec<&str> = tokens(writer).collect();
    let Some((_, after)) = header(&writer) else {
        return false;
    };
    let rest = &writer[after..];
    let own = parameters(rest).unwrap_or_default();
    let is_variable =
        |word: &str| is_type_parameter(word) || own.iter().any(|&(variable, _)| variable == word);
    let named = base_arguments(&rest[enclosed(rest).unwrap_or(0)..], name);
    arguments.len() == generic.len()
        && !named.is_empty()
        && named.iter().all(|written| {
            let written: Vec<&str> = top_level(written).collect();
            written.len() == generic.len()
                && (written.iter().zip(&arguments).zip(&generic)).any(
                    |((&one, &other), &(_, variant))| {
                        !variant && other != "?" && names_a_type(one, &is_variable) && one != other
                    },
                )
        })
}

/// Whether `argument`, a type argument as [`base_arguments`] spells it, names a type [`written`] spells alike: no
/// array, tuple, pointer or function pointer, and no name `is_variable` holds.
fn names_a_type(argument: &str, is_variable: &impl Fn(&str) -> bool) -> bool {
    !argument.is_empty()
        && !argument.starts_with('(')
        && !argument.ends_with(']')
        && !argument.contains('*')
        && !tokens(argument).any(is_variable)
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

/// The type parameters a declaration's `tokens`, from just after its name, open with, each with whether it is
/// declared with a variance, `in` or `out`; `None` where they open with none.
fn parameters<'t>(tokens: &[&'t str]) -> Option<Vec<(&'t str, bool)>> {
    let end = enclosed(tokens)?;
    let mut parameters = Vec::new();
    let (mut brackets, mut starts, mut variant) = (0_usize, true, false);
    for &token in &tokens[1..end - 1] {
        match token {
            "[" => brackets += 1,
            "]" => brackets = brackets.saturating_sub(1),
            _ if brackets > 0 => {}
            "," => starts = true,
            "in" | "out" if starts => variant = true,
            word if starts => {
                parameters.push((word, variant));
                (starts, variant) = (false, false);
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
    use super::rule_out;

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
    fn a_type_parameter_an_array_a_tuple_and_no_arguments_rule_out_nothing() {
        let declared = "public interface IBox<T>";
        for writer in [
            "public class Any<TItem> : IBox<TItem>",
            "public class Inner : IBox<TOuter>",
            "public class Raw : IBox",
            "public class Many : IBox<int[]>",
            "public class Pair : IBox<(int, string)>",
            "public class Own<U> : IBox<List<U>>",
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
    fn a_position_whose_parameter_is_declared_with_a_variance_compares_nothing() {
        let declared = "public interface IPerformer<in TSpec, TResult>";
        let writer = "public class Grant : IPerformer<Flag, Report>";
        assert!(!rule_out(declared, writer, "<Item,Report>"));
        assert!(rule_out(declared, writer, "<Flag,Receipt>"));
        assert!(!rule_out(
            "public interface ISource<[Marker] out T>",
            "public record struct Strings : ISource<string>",
            "<Boolean>"
        ));
    }
}
