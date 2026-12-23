use kartta_lang::tree::{signature, text, uncommented};
use tree_sitter::Node;

use super::child_nodes;
use super::declarator::declarator_name;
use super::name::type_base_name;

const DATA_SIGNATURE_MAX: usize = 160;
const POINTERS_A_CALL_READS: &str = "**";
const STD_SCALARS: [&str; 31] = [
    "int8_t",
    "int16_t",
    "int32_t",
    "int64_t",
    "int_fast8_t",
    "int_fast16_t",
    "int_fast32_t",
    "int_fast64_t",
    "int_least8_t",
    "int_least16_t",
    "int_least32_t",
    "int_least64_t",
    "intmax_t",
    "intptr_t",
    "uint8_t",
    "uint16_t",
    "uint32_t",
    "uint64_t",
    "uint_fast8_t",
    "uint_fast16_t",
    "uint_fast32_t",
    "uint_fast64_t",
    "uint_least8_t",
    "uint_least16_t",
    "uint_least32_t",
    "uint_least64_t",
    "uintmax_t",
    "uintptr_t",
    "size_t",
    "ptrdiff_t",
    "nullptr_t",
];
const RESERVED_SCALARS: [&str; 7] = [
    "__int8",
    "__int16",
    "__int32",
    "__int64",
    "__int128",
    "__int128_t",
    "__uint128_t",
];

pub(super) fn has_storage_class(node: Node<'_>, class: &str, source: &[u8]) -> bool {
    has_child_spelled(node, "storage_class_specifier", class, source)
}

pub(super) fn has_qualifier(node: Node<'_>, qualifier: &str, source: &[u8]) -> bool {
    has_child_spelled(node, "type_qualifier", qualifier, source)
}

fn has_child_spelled(node: Node<'_>, kind: &str, spelling: &str, source: &[u8]) -> bool {
    child_nodes(node)
        .any(|child| child.kind() == kind && &source[child.byte_range()] == spelling.as_bytes())
}

/// The name a typedef's `declarator` declares, past the pointers, references, arrays, parameters and parentheses around
/// it, and none where a macro's call stands in its place.
pub(super) fn alias_declarator_name<'t>(declarator: Node<'t>, source: &[u8]) -> Option<Node<'t>> {
    let mut node = declarator;
    loop {
        node = match node.kind() {
            "type_identifier" | "identifier" => return Some(node),
            "pointer_declarator" => node.child_by_field_name("declarator")?,
            "reference_declarator" => node
                .named_child(0)
                .filter(|_| !stands_before_the_name(declarator, source))?,
            "array_declarator" | "function_declarator" => {
                let inner = node.child_by_field_name("declarator")?;
                if inner.kind() == "parenthesized_declarator" {
                    grouped_declarator(inner)?
                } else if node.kind() == "array_declarator" {
                    inner
                } else {
                    return function_type_name(node, source)
                        .filter(|_| !stands_before_the_name(declarator, source));
                }
            }
            _ => return None,
        };
    }
}

// constraint: a macro's call that spells a typedef's name, `struct { int a; } STATE(t)`, reads as a function's
// declarator after a type's body, which no function type returns (C++ draft `source/declarations.tex`:4106, [dcl.fct])
/// The name `function`, a declarator of a function type, writes before its parameters, `Name` of `typedef int
/// Name(int);`.
fn function_type_name<'t>(function: Node<'t>, source: &[u8]) -> Option<Node<'t>> {
    let defines_its_type = function
        .parent()
        .and_then(|typedef| typedef.child_by_field_name("type"))
        .is_some_and(|written| written.child_by_field_name("body").is_some());
    if defines_its_type {
        return None;
    }
    declarator_name(function, source)
        .filter(|name| matches!(name.kind(), "type_identifier" | "identifier"))
}

/// Whether `declarator` ends at a word the typedef writes before its name, which the grammar then leaves in an error or
/// past a semicolon it supplies, as `__restrict` of `T &__restrict Name` or `ALIGN(4)` of `ALIGN(4) Name`.
fn stands_before_the_name(declarator: Node<'_>, source: &[u8]) -> bool {
    let is_a_name = |word: Node<'_>| {
        word.kind() == "identifier"
            && !matches!(
                &source[word.byte_range()],
                b"const" | b"volatile" | b"noexcept"
            )
    };
    let ends_unwritten = declarator
        .parent()
        .is_some_and(|typedef| typedef.end_byte() == declarator.end_byte());
    ends_unwritten
        || declarator
            .next_sibling()
            .is_some_and(|after| after.is_error() && child_nodes(after).any(is_a_name))
}

// constraint: tree-sitter-cpp holds the class of a pointer to member, `(Box::*Name)`, a block's `^` and a macro for a
// calling convention, `(CALLBACK *Name)`, in an error before the declarator they stand in, and reads a macro that
// spells the convention and the `*`, `(APIENTRYP Name)`, as the name and the name as an error after it; two arguments
// in the parentheses are a macro's, `DECLARE(void, Name)(int)`
/// The declarator a pair of parentheses groups, past a calling convention or a class before it.
fn grouped_declarator(group: Node<'_>) -> Option<Node<'_>> {
    let is_error_with = |child: Node<'_>, kind| {
        child.is_error() && child_nodes(child).any(|word| word.kind() == kind)
    };
    if child_nodes(group).any(|child| is_error_with(child, ",")) {
        return None;
    }
    let declarator = child_nodes(group)
        .rfind(|child| child.kind() == "type_identifier" || child.kind().ends_with("declarator"))?;
    if declarator.kind() != "type_identifier" {
        return Some(declarator);
    }
    let displaced = child_nodes(group)
        .skip_while(|child| *child != declarator)
        .nth(1)
        .filter(|after| is_error_with(*after, "identifier"))
        .and_then(|error| child_nodes(error).next_back());
    Some(displaced.unwrap_or(declarator))
}

/// Whether the type a typedef writes defines the class or enum tag `name` spells, as C's `typedef struct S { } S;` or
/// `typedef enum E { } E;`: the definition already holds the name, so an alias would be a second type of it.
pub(super) fn defines_class_tag(
    written: Option<Node<'_>>,
    name: Node<'_>,
    declarator: Node<'_>,
    source: &[u8],
) -> bool {
    let spells_name = |tag: Node<'_>| source[tag.byte_range()] == source[name.byte_range()];
    name == declarator
        && written.is_some_and(|written| {
            matches!(
                written.kind(),
                "class_specifier" | "struct_specifier" | "union_specifier" | "enum_specifier"
            ) && written.child_by_field_name("body").is_some()
                && written.child_by_field_name("name").is_some_and(spells_name)
        })
}

// constraint: `<cstdint>` and `<cstddef>` declare these names of `std` as integer types and `nullptr_t` as the type of
// `nullptr` (C++ draft `source/support.tex:1833`, [cstdint.syn], and `:56`-`:61`, [cstddef.syn]), and a program
// adds no declaration to `std` (`source/lib-intro.tex:3012`, [namespace.std]); clang declares the reserved names as
// builtin integer types (clang `lib/AST/ASTContext.cpp:1258`, `include/clang/Basic/TokenKinds.def:750` and `:757`)
// and `__m128` and its kin as vector types (`lib/Headers/xmmintrin.h:21`), and a name with `__` is the
// implementation's alone (C++ draft `source/lex.tex:1014`, [lex.name])
/// Whether `written`, a type the grammar reads as a name, names a type the implementation declares as no class: an
/// integer type of `std`, `std::uint16_t`, a builtin integer type spelled with a reserved name, `__int64`, or an x86
/// vector type, `__m128`.
pub(super) fn names_implementation_scalar(written: Node<'_>, source: &[u8]) -> bool {
    let Ok(spelled) = str::from_utf8(&source[written.byte_range()]) else {
        return false;
    };
    match written.kind() {
        "qualified_identifier" => spelled
            .trim_start_matches("::")
            .strip_prefix("std::")
            .is_some_and(|name| STD_SCALARS.contains(&name)),
        "type_identifier" => RESERVED_SCALARS.contains(&spelled) || is_x86_vector(spelled),
        _ => false,
    }
}

/// Whether `name` spells an x86 vector type, `__m128` or `__m256i`: `__m` and a width.
fn is_x86_vector(name: &str) -> bool {
    name.strip_prefix("__m")
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

pub(super) fn field_owner(node: Node<'_>, source: &[u8]) -> Option<String> {
    let mut member = node;
    loop {
        let mut list = member.parent()?;
        while list.kind().starts_with("preproc_") {
            list = list.parent()?;
        }
        let class = list.parent()?;
        if !matches!(
            class.kind(),
            "class_specifier" | "struct_specifier" | "union_specifier"
        ) {
            return None;
        }
        if let Some(name) = class.child_by_field_name("name") {
            return Some(type_base_name(name, source));
        }

        let holder = class.parent()?;
        match holder.kind() {
            "field_declaration" if holder.child_by_field_name("declarator").is_none() => {
                member = holder;
            }
            "type_definition" => {
                let mut cursor = holder.walk();
                let alias = holder
                    .children_by_field_name("declarator", &mut cursor)
                    .find_map(|declarator| alias_declarator_name(declarator, source))?;
                return Some(text(alias, source));
            }
            _ => return None,
        }
    }
}

/// The name a field declarator declares, and how many pointers the field holds to a value of its type: each `*` and
/// each array dimension counts one, a reference none, and a function makes it `None`, since no member call names its
/// operand.
pub(super) fn field_declarator(mut node: Node<'_>) -> Option<(Node<'_>, Option<usize>)> {
    let mut pointers = Some(0);
    loop {
        match node.kind() {
            "field_identifier" => return Some((node, pointers)),
            "pointer_declarator" | "array_declarator" => {
                pointers = pointers.map(|held| held + 1);
                node = node.child_by_field_name("declarator")?;
            }
            "function_declarator" => {
                pointers = None;
                node = parenthesized_declarator(node)?;
            }
            "reference_declarator" | "parenthesized_declarator" => node = node.named_child(0)?,
            _ => return None,
        }
    }
}

/// The value types of a field of `class`, each after a `*` per pointer: the class, and for a class template the class
/// its first argument names, `reached`, behind the pointers it takes. `->` goes through one pointer and an element's
/// `[]` through one more, so a type behind more than [`POINTERS_A_CALL_READS`] is left out. A field of a builtin type,
/// of a template parameter or of a function has no `class` or no `pointers`, and records none.
pub(super) fn field_value_types(
    class: Option<&str>,
    pointers: Option<usize>,
    reached: Option<(&str, usize)>,
) -> Vec<String> {
    let (Some(class), Some(pointers)) = (class, pointers) else {
        return Vec::new();
    };
    let reached = reached.map(|(class, taken)| (class, pointers + taken));
    std::iter::once((class, pointers))
        .chain(reached)
        .filter_map(|(class, held)| {
            POINTERS_A_CALL_READS
                .get(..held)
                .map(|stars| format!("{stars}{class}"))
        })
        .collect()
}

pub(super) fn data_declarator<'t>(
    mut node: Node<'t>,
    source: &[u8],
) -> Option<(Node<'t>, Option<bool>)> {
    let mut const_pointer = None;
    loop {
        match node.kind() {
            "identifier" => return Some((node, const_pointer)),
            "pointer_declarator" => {
                const_pointer = Some(has_qualifier(node, "const", source));
                node = node.child_by_field_name("declarator")?;
            }
            "init_declarator" | "array_declarator" => {
                node = node.child_by_field_name("declarator")?;
            }
            "function_declarator" => node = parenthesized_declarator(node)?,
            "reference_declarator" | "parenthesized_declarator" => node = node.named_child(0)?,
            _ => return None,
        }
    }
}

fn parenthesized_declarator(function: Node<'_>) -> Option<Node<'_>> {
    function
        .child_by_field_name("declarator")
        .filter(|declarator| declarator.kind() == "parenthesized_declarator")
}

pub(super) fn data_signature(node: Node<'_>, source: &[u8]) -> Option<String> {
    if node.start_position().row == node.end_position().row
        && node.byte_range().len() <= DATA_SIGNATURE_MAX
    {
        return signature(node, source);
    }

    let mut cursor = node.walk();
    let Some(value) = node
        .children_by_field_name("declarator", &mut cursor)
        .find_map(|declarator| declarator.child_by_field_name("value"))
    else {
        return signature(node, source);
    };
    let text = uncommented(node, node.start_byte()..value.start_byte(), source);
    let text = text.trim_end().trim_end_matches('=').trim_end();

    (!text.is_empty()).then(|| text.to_owned())
}

pub(super) fn at_namespace_scope(node: Node<'_>) -> bool {
    std::iter::successors(node.parent(), Node::parent).all(|ancestor| {
        let kind = ancestor.kind();
        (kind.starts_with("preproc_") && !ancestor.has_error())
            || matches!(
                kind,
                "translation_unit"
                    | "namespace_definition"
                    | "declaration_list"
                    | "linkage_specification"
                    | "template_declaration"
            )
    })
}
