//! The type arguments a declared type writes, read alike from Java and Kotlin source and from a type's signature.

use kartta_lang::tree::{named_child_nodes, text};
use tree_sitter::Node;

// constraint: Kotlin names these classes of the Java platform by names of its own, javac and kotlinc read one class
// through both, `JavaToKotlinClassMap.kt`:57-114 of JetBrains/kotlin at v2.4.21
/// Kotlin's names of the Java classes it maps, each beside the Java class's simple name.
pub(crate) const KOTLIN_NAMES: &[(&str, &str)] = &[
    ("Any", "Object"),
    ("Char", "Character"),
    ("Int", "Integer"),
    ("Nothing", "Void"),
    ("MutableIterable", "Iterable"),
    ("MutableIterator", "Iterator"),
    ("MutableCollection", "Collection"),
    ("MutableList", "List"),
    ("MutableSet", "Set"),
    ("MutableListIterator", "ListIterator"),
    ("MutableMap", "Map"),
    ("MutableEntry", "Entry"),
    ("AtomicInt", "AtomicInteger"),
    ("AtomicIntArray", "AtomicIntegerArray"),
    ("AtomicArray", "AtomicReferenceArray"),
];

/// The byte of `written`, a type as the walk records it, where the arguments [`written`] spells after it start, or its
/// length where it ends in none.
pub(crate) fn start(written: &str) -> usize {
    written.find('<').unwrap_or(written.len())
}

/// The keywords that open a type declaration, in Java and in Kotlin.
const DECLARES_A_TYPE: &[&str] = &["class", "interface", "record", "enum", "object"];

/// The arguments the type `node` writes, `<Entry<String,Integer>>` for `Box<Map.Entry<String, Integer>>`, each a type
/// named alike in Java and Kotlin, as [`canonical`] reads it, or `?` where it holds a type parameter of a declaration
/// around `node`; `None` for a type that writes no arguments, or none but such.
pub(crate) fn written(node: Node<'_>, source: &[u8]) -> Option<String> {
    let arguments = match node.kind() {
        "generic_type" | "user_type" => {
            named_child_nodes(node).find(|part| part.kind() == "type_arguments")?
        }
        "nullable_type" => return named_child_nodes(node).find_map(|inner| written(inner, source)),
        _ => return None,
    };
    let written = text(arguments, source);
    let mut variables = Vec::new();
    let mut around = node.parent();
    while let Some(at) = around {
        for parameters in named_child_nodes(at).filter(|part| part.kind() == "type_parameters") {
            variables.extend(
                named_child_nodes(parameters)
                    .filter_map(|parameter| {
                        named_child_nodes(parameter)
                            .find(|part| matches!(part.kind(), "type_identifier" | "identifier"))
                    })
                    .map(|name| text(name, source)),
            );
        }
        around = at.parent();
    }
    canonical(&tokens(&written), |word| {
        variables.iter().any(|variable| variable == word)
    })
}

// constraint: a parameterized class type is a subtype of another of the same class only where each type argument
// contains the other's, javac `Types.java`:1185-1192, and a class may not have two parameterizations of one type
// among its supertypes, javac `Check.java`:3030-3048 and Kotlin specification `type-system.md`:233, so a class whose
// declaration gives the type other arguments is no subtype of the type with these
/// Whether a class whose declaration has the signature `writer` and names among its supertypes the type whose
/// declaration has the signature `declared`, with arguments other than `arguments` as [`written`] spells them, is no
/// subtype of that type with `arguments`: whether at some position both name a type, two types apart, and `declared`
/// gives that position's type parameter no variance, as Kotlin's `out T` does. Where `writer` gives the type no
/// arguments, or a wildcard, a projection or a type parameter of its own at a position, that position names none.
pub(crate) fn rule_out(declared: &str, writer: &str, arguments: &str) -> bool {
    let declared = tokens(declared);
    let Some((name, after)) = header(&declared) else {
        return false;
    };
    let Some(generic) = parameters(&declared[after..]) else {
        return false;
    };
    let writer = tokens(writer);
    let Some((_, after)) = header(&writer) else {
        return false;
    };
    let rest = &writer[after..];
    let own = parameters(rest).unwrap_or_default();
    let supertypes = rest.get(enclosed(rest).unwrap_or(0)..).unwrap_or_default();
    supertype_arguments(supertypes, name)
        .and_then(|written| {
            canonical(written, |word| {
                own.iter().any(|&(variable, _)| variable == word) || named_as_a_variable(word)
            })
        })
        .is_some_and(|written| {
            let (written, arguments) = (tokens(&written), tokens(arguments));
            let (Some(written), Some(arguments)) = (inside(&written), inside(&arguments)) else {
                return false;
            };
            let written: Vec<&[&str]> = split(written).collect();
            let arguments: Vec<&[&str]> = split(arguments).collect();
            written.len() == generic.len()
                && arguments.len() == generic.len()
                && (written.iter().zip(&arguments).zip(&generic)).any(
                    |((one, other), (_, variant))| {
                        !variant && one[..] != ["?"] && other[..] != ["?"] && one != other
                    },
                )
        })
}

// constraint: a type variable's name holds no lower case letter by the naming convention of JLS 6.1, and a class
// nested in another may name the other's type variables, JLS 8.1.3, which the nested class's signature does not declare
/// Whether `word`, a type argument a signature writes, may be a type variable of a type around the declaration.
pub(crate) fn named_as_a_variable(word: &str) -> bool {
    !word.contains(char::is_lowercase)
}

/// The words and the other characters of `text`, each word whole and each other character alone, without the white
/// space between them.
fn tokens(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        let length = if is_word(first) {
            rest.find(|c: char| !is_word(c)).unwrap_or(rest.len())
        } else {
            first.len_utf8()
        };
        tokens.push(&rest[..length]);
        rest = rest[length..].trim_start();
    }
    tokens
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// The arguments `tokens` write, from their `<` to the `>` that closes it, with each type by its simple name and a
/// Kotlin name of a Java class by the Java one, and `?` for one that is a wildcard, a projection, an array, a function
/// type or an annotated type, or that holds a name `is_variable` holds; `None` where each is such.
fn canonical(tokens: &[&str], is_variable: impl Fn(&str) -> bool) -> Option<String> {
    let mut spelled = String::from("<");
    let mut known = false;
    for (at, argument) in split(inside(tokens)?).enumerate() {
        if at > 0 {
            spelled.push(',');
        }
        if let Some(one) = argument_spelled(argument, &is_variable) {
            spelled.push_str(&one);
            known = true;
        } else {
            spelled.push('?');
        }
    }
    spelled.push('>');
    known.then_some(spelled)
}

/// The tokens between the `<` `tokens` open with and the `>` they end in.
fn inside<'t>(tokens: &'t [&'t str]) -> Option<&'t [&'t str]> {
    tokens.strip_prefix(&["<"])?.strip_suffix(&[">"])
}

/// The type arguments `tokens`, a list of them without its `<` and `>`, writes, each apart.
fn split<'t>(tokens: &'t [&'t str]) -> impl Iterator<Item = &'t [&'t str]> {
    let mut depth = 0_usize;
    let mut previous = "";
    tokens.split(move |&token| {
        let after = std::mem::replace(&mut previous, token);
        match token {
            "<" | "(" => depth += 1,
            ">" if after != "-" => depth = depth.saturating_sub(1),
            ")" => depth = depth.saturating_sub(1),
            "," => return depth == 0,
            _ => {}
        }
        false
    })
}

/// The one type argument `tokens` write, by its simple name and a Kotlin name of a Java class by the Java one; `None`
/// where it is a wildcard, a projection, an array, a function type or an annotated type, or holds a name `is_variable`
/// holds. A `?` after a type, Kotlin's nullable type, reads as the type.
fn argument_spelled(tokens: &[&str], is_variable: &impl Fn(&str) -> bool) -> Option<String> {
    let mut spelled = String::new();
    let mut at = 0;
    while let Some(&token) = tokens.get(at) {
        at += 1;
        match token {
            "<" | ">" | "," => spelled.push_str(token),
            "?" if spelled.ends_with(|last: char| is_word(last) || last == '>') => {}
            "." if spelled.ends_with(is_word) => {
                let start = spelled.rfind(|c: char| !is_word(c)).map_or(0, |at| at + 1);
                spelled.truncate(start);
            }
            "in" | "out" if tokens.get(at).is_some_and(|next| next.starts_with(is_word)) => {
                return None;
            }
            word if word.starts_with(is_word) && !spelled.ends_with(is_word) => {
                if is_variable(word) {
                    return None;
                }
                let java = KOTLIN_NAMES
                    .iter()
                    .find(|&&(kotlin, _)| kotlin == word)
                    .map_or(word, |&(_, java)| java);
                spelled.push_str(java);
            }
            _ => return None,
        }
    }
    (!spelled.is_empty()).then_some(spelled)
}

/// The name a type declaration's `tokens` declare, the first word after a keyword that declares a type, `enum class`
/// and `fun interface` among them, and the index of the token after it.
fn header<'t>(tokens: &[&'t str]) -> Option<(&'t str, usize)> {
    (1..tokens.len()).find_map(|at| {
        let (keyword, name) = (tokens[at - 1], tokens[at]);
        (DECLARES_A_TYPE.contains(&keyword)
            && name.starts_with(is_word)
            && !DECLARES_A_TYPE.contains(&name)
            && tokens.get(at.wrapping_sub(2)) != Some(&"."))
        .then_some((name, at + 1))
    })
}

/// The type parameters a declaration's `tokens`, from just after its name, open with, each with whether it is
/// declared with a variance; `None` where they open with none.
fn parameters<'t>(tokens: &[&'t str]) -> Option<Vec<(&'t str, bool)>> {
    let end = enclosed(tokens)?;
    let mut parameters = Vec::new();
    let mut depth = 0_usize;
    let mut starts = true;
    let mut variant = false;
    for &token in &tokens[..end] {
        match token {
            "<" => {
                depth += 1;
                starts = depth == 1;
            }
            ">" => depth = depth.saturating_sub(1),
            "," if depth == 1 => starts = true,
            "in" | "out" if starts => variant = true,
            word if starts && depth == 1 && word.starts_with(is_word) && word != "reified" => {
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

/// The arguments, `<` to `>`, that a declaration's supertype `tokens` give the supertype named `name`, outside any
/// other type's arguments and any parameter list, by its simple name or as the last name of a qualified one.
fn supertype_arguments<'t>(tokens: &'t [&'t str], name: &str) -> Option<&'t [&'t str]> {
    let (mut angles, mut parens) = (0_usize, 0_usize);
    for (at, &token) in tokens.iter().enumerate() {
        match token {
            "<" => angles += 1,
            ">" => angles = angles.saturating_sub(1),
            "(" => parens += 1,
            ")" => parens = parens.saturating_sub(1),
            _ if token == name && angles == 0 && parens == 0 => {
                let after = &tokens[at + 1..];
                return enclosed(after).map(|end| &after[..end]);
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_class_that_gives_the_type_other_arguments_is_ruled_out() {
        let declared = "public interface Box<T>";
        assert!(rule_out(
            declared,
            "public class StrBox implements Box<String>",
            "<Boolean>"
        ));
        assert!(!rule_out(
            declared,
            "public class BoolBox implements Box<java.lang.Boolean>",
            "<Boolean>"
        ));
        assert!(!rule_out(declared, "class IntBox : Box<Int>", "<Integer>"));
        assert!(!rule_out(
            declared,
            "class NullableBox : Box<Boolean?>",
            "<Boolean>"
        ));
    }

    #[test]
    fn a_class_that_gives_the_type_a_parameter_a_wildcard_or_no_arguments_is_not_ruled_out() {
        let declared = "public interface Box<T>";
        assert!(!rule_out(
            declared,
            "public class Any<T> implements Box<T>",
            "<Boolean>"
        ));
        assert!(!rule_out(
            declared,
            "public class Raw implements Box",
            "<Boolean>"
        ));
        assert!(!rule_out(declared, "class Star : Box<*>", "<Boolean>"));
        assert!(!rule_out(
            declared,
            "private class Inner implements Box<T>",
            "<Boolean>"
        ));
        assert!(!rule_out(
            declared,
            "inner class Keyed : Box<KEY>",
            "<Boolean>"
        ));
        assert!(!rule_out(
            declared,
            "class Out : Box<out Number>",
            "<Boolean>"
        ));
        assert!(!rule_out(
            "interface Source<out T>",
            "class Strings : Source<String>",
            "<Boolean>"
        ));
    }

    #[test]
    fn arguments_compare_at_each_position_that_both_name_a_type_of_a_parameter_without_variance() {
        let declared = "public interface Converter<F, T>";
        assert!(rule_out(
            declared,
            "final class Shorts implements Converter<ResponseBody, Short>",
            "<?,RequestBody>"
        ));
        assert!(!rule_out(
            declared,
            "final class Proto<T> implements Converter<T, RequestBody>",
            "<?,RequestBody>"
        ));
        assert!(!rule_out(
            declared,
            "final class Lists implements Converter<List<?>, RequestBody>",
            "<String,RequestBody>"
        ));
        assert!(!rule_out(
            declared,
            "final class Strings implements Converter<String, RequestBody>",
            "<?,RequestBody>"
        ));
        let declared = "interface Pair<out A, B>";
        assert!(!rule_out(
            declared,
            "class P : Pair<String, Int>",
            "<Boolean,Integer>"
        ));
        assert!(rule_out(
            declared,
            "class P : Pair<String, Int>",
            "<Boolean,String>"
        ));
    }

    #[test]
    fn a_kotlin_enum_class_and_an_annotation_that_names_a_class_literal_declare_the_name_after_them()
     {
        let declared = "interface Box<T>";
        assert!(rule_out(
            declared,
            "enum class Kind : Box<String>",
            "<Boolean>"
        ));
        assert!(rule_out(
            declared,
            "@Use(Codec.class) public class Codec implements Box<String>",
            "<Boolean>"
        ));
    }

    #[test]
    fn only_the_type_s_own_supertype_entry_is_read() {
        let declared = "public interface Box<T>";
        let writer = "public class Pair<T extends Box<String>> extends Base<Box<String>> implements Box<Boolean>";
        assert!(!rule_out(declared, writer, "<Boolean>"));
        assert!(rule_out(
            declared,
            "class Holder(val inner: Box<Boolean>) : Box<String>",
            "<Boolean>"
        ));
    }
}
