use kartta_lang::{Symbol, SymbolKind};
use tree_sitter::Node;

use super::context::parameters_of;
use crate::syntax::{child_nodes, named_child_nodes};

/// The most a counted call can hold, below the mark the walk keeps on a bare call of a parameter.
const MOST_COUNTED: u8 = u8::MAX - 1;

/// What a call passes, as [`kartta_lang::CallRef::arguments`] counts it: one past the arguments it writes, the object
/// of a member call or the one past of a bare call, so that a call of none counts; `0` where a spread argument hides
/// how many it passes, or a template is its argument.
// constraint: a spread passes as many arguments as its iterable holds, which TypeScript checks from the spread on
// (checker.ts:35724-35726), so a call that holds one counts none
pub(super) fn passed(call: Node<'_>) -> u8 {
    let Some(arguments) =
        (call.child_by_field_name("arguments")).filter(|arguments| arguments.kind() == "arguments")
    else {
        return 0;
    };
    let mut passed: u8 = 1;
    for argument in named_child_nodes(arguments) {
        match argument.kind() {
            "comment" => {}
            "spread_element" => return 0,
            _ => passed = passed.saturating_add(1),
        }
    }
    passed.min(MOST_COUNTED)
}

/// The fewest and the most arguments the function or the signature `function` takes, `u8::MAX` for any number: a
/// parameter with `?`, a default or a `void` type at the end of the required ones needs none, `this` names no
/// argument, and a rest parameter takes any number. `None` for an accessor, whose call calls the value it reads.
// constraint: `this` names no parameter of a signature, and a question token, an initializer or a rest parameter
// makes one optional (checker.ts:16216, :16229-16231); the required ones end at the last whose type does not accept
// `void` (checker.ts:38593-38599)
pub(super) fn taken(function: Node<'_>) -> Option<(u8, u8)> {
    if child_nodes(function).any(|word| matches!(word.kind(), "get" | "set")) {
        return None;
    }
    if function.child_by_field_name("parameter").is_some() {
        return Some((1, 1));
    }
    let parameters = function.child_by_field_name("parameters")?;
    let (mut fewest, mut most, mut not_void) = (0_u8, 0_u8, 0_u8);
    for parameter in parameters_of(parameters) {
        let pattern = parameter
            .child_by_field_name("pattern")
            .unwrap_or(parameter);
        match pattern.kind() {
            "this" => continue,
            "rest_pattern" => return Some((fewest, u8::MAX)),
            _ => {}
        }
        most = most.saturating_add(1);
        if !accepts_void(parameter) {
            not_void = most;
        }
        let optional = parameter.kind() == "optional_parameter"
            || parameter.child_by_field_name("value").is_some();
        if !optional {
            fewest = not_void;
        }
    }
    Some((fewest, most))
}

/// Gives `symbol` the counts `taken` reads, one past for a definition that is no method, as a call counts one past.
pub(super) fn count(symbol: &mut Symbol, (fewest, most): (u8, u8)) {
    let past = u8::from(symbol.kind != SymbolKind::Method);
    symbol.fewest_arguments = fewest.saturating_add(past);
    symbol.most_arguments = most.saturating_add(past);
}

fn accepts_void(parameter: Node<'_>) -> bool {
    (parameter.child_by_field_name("type"))
        .and_then(|annotation| annotation.named_child(0))
        .is_some_and(holds_void)
}

fn holds_void(written: Node<'_>) -> bool {
    match written.kind() {
        "predefined_type" => child_nodes(written).any(|word| word.kind() == "void"),
        "union_type" => named_child_nodes(written).any(holds_void),
        _ => false,
    }
}
