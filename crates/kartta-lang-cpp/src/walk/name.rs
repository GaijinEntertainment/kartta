use kartta_lang::tree::text;
use kartta_lang::{Symbol, SymbolKind};
use tree_sitter::Node;

use super::data::data_declarator;
use super::{child_nodes, exported_symbol, is_misread_type};
use crate::{BRACKET_INCLUDE, QUOTED_INCLUDE};

pub(super) fn function_base_name(node: Node<'_>, source: &[u8]) -> String {
    sanitize_name(&text(base_name(node), source))
}

/// The name a function's name ends in, past its template arguments and a `template` keyword: `f` of `template f<int>`.
fn base_name(node: Node<'_>) -> Node<'_> {
    let mut node = node;
    loop {
        let inner = match node.kind() {
            "template_function" | "template_method" | "template_type" => {
                node.child_by_field_name("name")
            }
            "dependent_name" => node.named_child(0),
            _ => None,
        };
        let Some(inner) = inner else {
            return node;
        };
        node = inner;
    }
}

pub(super) fn type_base_name(node: Node<'_>, source: &[u8]) -> String {
    let mut node = node;
    while matches!(node.kind(), "template_type" | "qualified_identifier")
        && let Some(name) = node.child_by_field_name("name")
    {
        node = name;
    }
    match node.kind() {
        "type_identifier" | "identifier" | "field_identifier" | "namespace_identifier" => {
            text(node, source)
        }
        _ => sanitize_name(&text(node, source)),
    }
}

pub(super) fn sanitize_name(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn is_simple_identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|first| first == b'_' || first.is_ascii_alphabetic())
        && bytes.all(|byte| byte == b'_' || byte.is_ascii_alphanumeric())
}

pub(super) fn class_symbol(node: Node<'_>, source: &[u8]) -> Option<Symbol> {
    let name = node.child_by_field_name("name")?;
    node.child_by_field_name("body")?;
    let kind = if node.kind() == "class_specifier" {
        SymbolKind::Class
    } else {
        SymbolKind::Struct
    };

    let mut symbol = exported_symbol(type_base_name(name, source), kind, node);
    symbol.parents = child_nodes(node)
        .filter(|child| child.kind() == "base_class_clause")
        .flat_map(child_nodes)
        .filter_map(|base| base_parent_name(base, source))
        .collect();
    Some(symbol)
}

// constraint: tree-sitter-cpp requires a name before an enumeration's base, so it reads the base of an unnamed one,
// `enum : uint32 {`, as the name after a `:` it holds in an error, and before a base a keyword spells, `enum : int {`,
// it adds a missing name
/// The name an enumeration's head writes, which comes before its base (C++ draft `source/declarations.tex`:8019,
/// [dcl.enum]), and none for an unnamed enumeration.
pub(super) fn enum_name(enumeration: Node<'_>) -> Option<Node<'_>> {
    let name = enumeration.child_by_field_name("name")?;
    let opens_a_base = |child: Node<'_>| {
        child.is_error() && child.child(0).is_some_and(|first| first.kind() == ":")
    };
    let is_the_base = child_nodes(enumeration)
        .take_while(|child| *child != name)
        .any(opens_a_base);
    (!name.is_missing() && !is_the_base).then_some(name)
}

fn base_parent_name(base: Node<'_>, source: &[u8]) -> Option<String> {
    let mut named = base;
    let mut scoped = String::new();
    while named.kind() == "qualified_identifier" {
        if let Some(scope) = named.child_by_field_name("scope") {
            scoped.push_str(&String::from_utf8_lossy(&source[scope.byte_range()]));
        }
        scoped.push_str("::");
        named = named.child_by_field_name("name")?;
    }
    let name = match named.kind() {
        "type_identifier" => named,
        "template_type" => named.child_by_field_name("name")?,
        _ => return None,
    };
    scoped.push_str(&text(name, source));
    Some(scoped)
}

/// Whether a class's head names a specialization of a template, `Box<bool>` or `ns::Box<T *>`.
pub(super) fn specializes(class: Node<'_>) -> bool {
    let mut name = class.child_by_field_name("name");
    while let Some(scoped) = name.filter(|name| name.kind() == "qualified_identifier") {
        name = scoped.child_by_field_name("name");
    }
    name.is_some_and(|name| name.kind() == "template_type")
}

pub(super) fn head_scope(class: Node<'_>, source: &[u8]) -> Option<String> {
    let name = class.child_by_field_name("name")?;
    if name.kind() != "qualified_identifier" {
        return None;
    }

    let written = base_parent_name(name, source)?;
    let (scope, _) = written.trim_start_matches("::").rsplit_once("::")?;
    Some(scope.to_owned())
}

/// What a call, or a braced construction, `T{...}`, calls: a braced construction names the class it constructs as the
/// call `T(...)` names it, and a scalar's, `int{}`, or C's, `(T){...}`, names none.
// constraint: the operand of `.` or `->` is a value, never a type, so from the syntax alone a named one records the
// empty receiver like any other expression, and only `this` names an owner, the caller's own
pub(super) fn call_target(call: Node<'_>, source: &[u8]) -> Option<(String, Option<String>)> {
    let function = match call.kind() {
        "compound_literal_expression" => call
            .child_by_field_name("type")
            .filter(|&written| !is_misread_type(written, source))?,
        _ => call.child_by_field_name("function")?,
    };
    let target = match function.kind() {
        "identifier" | "type_identifier" => (unless_cast(text(function, source))?, None),
        "field_expression" => {
            let field = function.child_by_field_name("field")?;
            let receiver = function.child_by_field_name("argument").map(|argument| {
                if argument.kind() == "this" {
                    "this".to_owned()
                } else {
                    String::new()
                }
            });
            (function_base_name(field, source), receiver)
        }
        "qualified_identifier" if function.child_by_field_name("scope").is_some() => {
            (argued_callee(function, source)?, None)
        }
        "qualified_identifier" => {
            let name = function.child_by_field_name("name")?;
            (format!("::{}", argued_callee(name, source)?), None)
        }
        "template_function" | "template_type" => {
            unless_cast(text(function.child_by_field_name("name")?, source))
                .filter(|name| !name.is_empty())?;
            (argued_callee(function, source)?, None)
        }
        _ => return None,
    };

    Some(target).filter(|(callee, _)| !callee.is_empty())
}

/// The node that spells the own name of `written`, a callee or a class, past a member call's operand and a name's
/// scopes, else `written`.
pub(super) fn own_name(written: Node<'_>) -> Node<'_> {
    let mut name = written;
    while let Some(inner) = name
        .child_by_field_name("field")
        .or_else(|| name.child_by_field_name("name"))
    {
        name = inner;
    }
    name
}

/// A callee with its scopes as written and the template arguments its own name takes, past a `template` keyword:
/// `f<int>`, `ns::f<int>`, and `T::f<int>` of `T::template f<int>`.
fn argued_callee(function: Node<'_>, source: &[u8]) -> Option<String> {
    let mut terminal = function;
    while terminal.kind() == "qualified_identifier" {
        terminal = terminal.child_by_field_name("name")?;
    }
    let mut callee = String::with_capacity(function.byte_range().len());
    callee.push_str(&String::from_utf8_lossy(
        &source[function.start_byte()..terminal.start_byte()],
    ));
    let name = String::from_utf8_lossy(&source[base_name(terminal).byte_range()]);
    if name.contains(char::is_whitespace) {
        callee.push_str(&sanitize_name(&name));
    } else {
        callee.push_str(&name);
    }
    if let Some(arguments) = template_arguments(terminal) {
        callee.push_str(&String::from_utf8_lossy(&source[arguments.byte_range()]));
    }
    Some(callee)
}

/// The template argument list a callee's name takes, `<int>` of `f<int>` and of `template f<int>`.
pub(super) fn template_arguments(name: Node<'_>) -> Option<Node<'_>> {
    let mut name = name;
    while name.kind() == "dependent_name" {
        name = name.named_child(0)?;
    }
    matches!(
        name.kind(),
        "template_function" | "template_method" | "template_type"
    )
    .then(|| name.child_by_field_name("arguments"))
    .flatten()
}

fn unless_cast(name: String) -> Option<String> {
    let cast_or_keyword = matches!(
        name.as_str(),
        "static_cast"
            | "dynamic_cast"
            | "reinterpret_cast"
            | "const_cast"
            | "sizeof"
            | "alignof"
            | "decltype"
            | "typeid"
            | "noexcept"
            | "char"
            | "int"
            | "float"
            | "double"
            | "void"
            | "bool"
            | "short"
            | "long"
            | "unsigned"
            | "signed"
    );

    (!cast_or_keyword).then_some(name)
}

/// The names a template's parameter list declares, types and values alike.
pub(super) fn template_parameters(template: Node<'_>, source: &[u8]) -> Vec<String> {
    let Some(list) = template.child_by_field_name("parameters") else {
        return Vec::new();
    };
    child_nodes(list)
        .filter_map(|parameter| template_parameter_name(parameter, source))
        .map(|name| text(name, source))
        .collect()
}

fn template_parameter_name<'t>(parameter: Node<'t>, source: &[u8]) -> Option<Node<'t>> {
    let mut parameter = parameter;
    while parameter.kind() == "template_template_parameter_declaration" {
        parameter = child_nodes(parameter)
            .find(|child| child.kind().ends_with("type_parameter_declaration"))?;
    }
    match parameter.kind() {
        "type_parameter_declaration" | "variadic_type_parameter_declaration" => {
            child_nodes(parameter).find(|child| child.kind() == "type_identifier")
        }
        "optional_type_parameter_declaration" => parameter.child_by_field_name("name"),
        "parameter_declaration"
        | "optional_parameter_declaration"
        | "variadic_parameter_declaration" => {
            let declarator = parameter.child_by_field_name("declarator")?;
            let declarator = match declarator.kind() {
                "variadic_declarator" => declarator.named_child(0)?,
                _ => declarator,
            };
            data_declarator(declarator, source).map(|(name, _)| name)
        }
        _ => None,
    }
}

pub(super) fn include_spec(include: Node<'_>, source: &[u8]) -> Option<(String, u32)> {
    let path = include.child_by_field_name("path")?;
    let form = match path.kind() {
        "string_literal" => QUOTED_INCLUDE,
        "system_lib_string" => BRACKET_INCLUDE,
        _ => return None,
    };

    let written = String::from_utf8_lossy(&source[path.byte_range()]);
    let spec = written.trim_matches(|c| matches!(c, '"' | '<' | '>'));
    (!spec.is_empty()).then(|| (spec.to_owned(), form))
}
