use std::collections::HashMap;

use kartta_lang::tree::{signature_from, text};
use kartta_lang::{CallRef, FILE_SCOPE, LocalCall, RawExtraction, Symbol, SymbolId, SymbolKind};
use tree_sitter::Node;

use super::exports::marks_commonjs;
use super::uses::named_from;
use super::{Binding, Emitter, Held, Scope, arguments};
use crate::syntax::{
    call_target, called_on, first_string_argument, function_value, named_child_nodes, start_line,
    trim_quotes, unquote, unwrapped,
};

const TEST_REGISTRARS: [&str; 11] = [
    "describe",
    "it",
    "test",
    "suite",
    "bench",
    "xdescribe",
    "xit",
    "xtest",
    "fdescribe",
    "fit",
    "ftest",
];

const TEST_MODIFIERS: [&str; 6] = [
    "skip",
    "only",
    "todo",
    "concurrent",
    "sequential",
    "failing",
];

const TEST_HOOKS: [&str; 4] = ["beforeEach", "afterEach", "beforeAll", "afterAll"];

/// The `arguments` of a bare call of a parameter until [`settle_parameter_calls`] reads it: every other call counts
/// fewer.
const THROUGH_A_PARAMETER: u8 = u8::MAX;

/// How many calls a path of calls holds at most, so that each call of a chain reads a bounded part of it.
const PATH_CALLS: usize = 8;

/// The token a member call takes its member with, which a receiver that no declaration shows to be a value ends in.
pub(crate) const MEMBER_ACCESS: &str = ".";

impl Emitter<'_> {
    pub(super) fn jsx_call(&mut self, node: Node<'_>, site_of: SymbolId) {
        let Some(name) = node.child_by_field_name("name") else {
            return;
        };

        let (target, name) = match name.kind() {
            "identifier" | "jsx_identifier" => ((text(name, self.source), None), name),
            "member_expression" | "nested_identifier" => {
                let parts: Vec<Node<'_>> = named_child_nodes(name).collect();
                let Some(last) = parts.last() else {
                    return;
                };
                let receiver = match parts.as_slice() {
                    [head, _]
                        if matches!(
                            head.kind(),
                            "identifier" | "jsx_identifier" | "property_identifier"
                        ) =>
                    {
                        text(*head, self.source)
                    }
                    _ => String::new(),
                };
                ((text(*last, self.source), Some(receiver)), *last)
            }
            _ => return,
        };

        if target
            .0
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_uppercase)
        {
            let (callee, receiver) = target;
            let receiver = self.value_receiver(receiver);
            self.push_call((callee, receiver), (node, name), site_of);
        }
    }

    pub(super) fn new_call(&mut self, node: Node<'_>, site_of: SymbolId) {
        let Some(constructor) = node.child_by_field_name("constructor") else {
            return;
        };

        let (target, name) = match constructor.kind() {
            "identifier" => ((text(constructor, self.source), None), constructor),
            "member_expression" => {
                let (Some(object), Some(property)) = (
                    constructor.child_by_field_name("object"),
                    constructor.child_by_field_name("property"),
                ) else {
                    return;
                };
                let written = self.written_receiver(object);
                let receiver = if object.kind() == "identifier" {
                    self.value_receiver(Some(written))
                } else {
                    Some(self.written_as_a_class(written))
                };
                ((text(property, self.source), receiver), property)
            }
            _ => return,
        };
        self.push_call(target, (node, name), site_of);
    }

    pub(super) fn call(&mut self, node: Node<'_>, site_of: SymbolId) {
        let (callee, object, name) = call_target(node, self.source);
        let written = object.map(|object| self.written_receiver(object));
        let owner = self.this_owner(node);
        let on_this = owner.is_some();
        let receiver = owner.or(written);

        if !self.commonjs && matches!(callee.as_str(), "require" | "defineProperty") {
            self.commonjs = marks_commonjs(node, self.source);
        }

        if receiver.is_none()
            && matches!(callee.as_str(), "require" | "import")
            && let Some(specifier) = first_string_argument(node, self.source)
        {
            let binder = (node.parent()).filter(|declarator| {
                callee == "require"
                    && declarator.kind() == "variable_declarator"
                    && declarator.child_by_field_name("value") == Some(node)
            });
            self.push_directive(unquote(specifier), start_line(node), binder);
        }

        // constraint: a minifier's names say nothing of a type, and a bundle writes most of its calls on another call's
        // result, so in a generated file such a call keeps the empty receiver
        let recorded = if on_this {
            receiver.clone()
        } else if !self.file_is_generated
            && let Some(result) = called_object(node)
        {
            Some(self.returned_path(result).unwrap_or_default())
        } else if let Some(typed) = self.field_receiver(node) {
            Some(typed)
        } else {
            let recorded = self.value_receiver(receiver.clone());
            if recorded == receiver {
                recorded.map(|name| self.written_as_a_class(name))
            } else {
                recorded
            }
        };
        self.push_call((callee.clone(), recorded), (node, name), site_of);
        self.test_registration(node, &callee, receiver.as_deref());
    }

    /// The name of the receiver `object`: `Shape`, or `ns.Shape` where `ns` is a name that an import or a `require`
    /// binds, or a function or a class of the file's top level, and the empty one of any other expression.
    fn written_receiver(&self, object: Node<'_>) -> String {
        let is_a_name = object.kind() == "identifier"
            || !self.file_is_generated
                && named_from(object).is_some_and(|first| {
                    matches!(
                        self.binding(&self.source[first.byte_range()]),
                        Some(Binding::Namespace | Binding::Definition)
                    )
                });
        if is_a_name {
            text(object, self.source)
        } else {
            String::new()
        }
    }

    // constraint: a receiver the caller declares as a value names no type, so it is the empty receiver of a member call
    // on a value of no known type, unless its annotation, its context or its `new` spells its type, or a call
    // initializes it, which spells the path of calls the graph follows; an import binding, a class and a namespace keep
    // their name
    fn value_receiver(&self, receiver: Option<String>) -> Option<String> {
        let name = receiver?;
        Some(match self.bindings.get(name.as_bytes()) {
            Some(
                Binding::Value(held)
                | Binding::Local(_, held)
                | Binding::Module(held)
                | Binding::Parameter(held),
            ) => held.map_or_else(String::new, |held| self.held_receiver(held)),
            _ => name,
        })
    }

    pub(super) fn held_receiver(&self, held: Held) -> String {
        match held {
            Held::Type((start, end)) => {
                format!("| {}", String::from_utf8_lossy(&self.source[start..end]))
            }
            Held::Constructed(class) => format!("{}()", self.spelled(class)),
            Held::Receiver(receiver) => self.receivers[receiver].clone(),
            Held::Literal(_) => String::new(),
        }
    }

    fn field_receiver(&self, call: Node<'_>) -> Option<String> {
        (call.child_by_field_name("function"))
            .filter(|function| function.kind() == "member_expression")
            .and_then(called_on)
            .and_then(|object| self.held_by_a_field(object))
    }

    /// The receiver of a call on `field`, a field of `this`, where `this` is of a class and the innermost class around
    /// declares the field, on the side `this` stands for, and says what it holds.
    pub(super) fn held_by_a_field(&self, field: Node<'_>) -> Option<String> {
        if field.kind() != "member_expression"
            || field.child_by_field_name("object")?.kind() != "this"
        {
            return None;
        }
        let fields = (self.types.iter().rev()).find_map(|scope| scope.fields.as_ref())?;
        let name = &self.source[field.child_by_field_name("property")?.byte_range()];
        let (reads_the_class, side) = fields.this.as_ref()?;
        let has_a_this_of_its_own = |scope: &Scope| {
            scope.this_of.is_none() && reads_the_class.contains(&scope.function_start)
        };
        if !reads_the_class.contains(&field.start_byte())
            || self.scopes.last().is_some_and(has_a_this_of_its_own)
        {
            return None;
        }
        let held = fields.held.get(&(*side, name))?;
        Some(self.held_receiver(*held))
    }

    // constraint: `this` and a value of a class spell the class's name as their receiver too, and may be an instance
    // of a class below it, while a class's own name is that class; a module namespace is no class
    fn written_as_a_class(&self, mut name: String) -> String {
        if !name.is_empty() && self.binding(name.as_bytes()) != Some(&Binding::Namespace) {
            name.push_str(MEMBER_ACCESS);
        }
        name
    }

    /// The path of calls a call spells from the owner it is written on: `opened()`, `Kartta::open()`,
    /// `Kartta::open()::child()`, with `?` after a call an `await` takes, and `Kartta()` for a `new Kartta()`. A call
    /// on a value of no known type spells none, nor does a bare call of a value or a parameter, or a chain of more than
    /// [`PATH_CALLS`] calls.
    pub(super) fn returned_path(&self, value: Node<'_>) -> Option<String> {
        let mut outer_calls = Vec::new();
        let mut next = unwrapped(value);
        loop {
            let (call, awaited) = match next.kind() {
                "await_expression" => (unwrapped(next.named_child(0)?), "?"),
                _ => (next, ""),
            };
            let (callee, object, _) = match call.kind() {
                "new_expression" => (self.spelled(self.constructed_type(call)?), None, call),
                _ => call_target(call, self.source),
            };
            if callee.is_empty() || outer_calls.len() == PATH_CALLS {
                return None;
            }
            if let Some(object) = called_object(call) {
                outer_calls.push((callee, awaited));
                next = object;
                continue;
            }
            let owner = self
                .this_owner(call)
                .or_else(|| self.field_receiver(call))
                .or_else(|| {
                    self.value_receiver(object.map(|object| self.written_receiver(object)))
                });
            let mut path = match owner.as_deref() {
                None if self.holds_a_value(&callee) => return None,
                None => format!("{callee}(){awaited}"),
                Some("") => return None,
                Some(owner) => {
                    let owner = sole_type(owner)?;
                    format!("{owner}::{callee}(){awaited}")
                }
            };
            for (callee, awaited) in outer_calls.iter().rev() {
                path.push_str("::");
                path.push_str(callee);
                path.push_str("()");
                path.push_str(awaited);
            }
            return Some(path);
        }
    }

    // constraint: TypeScript types a call of a value by the call signatures of the value's type, which the walk does
    // not read for a value or a parameter, and the graph reads a path's bare start by its name, which reaches no name a
    // body declares, so what a call of any of them returns is nothing a namesake of its name tells
    fn holds_a_value(&self, name: &str) -> bool {
        matches!(
            self.bindings.get(name.as_bytes()),
            Some(Binding::Value(_) | Binding::Local(..) | Binding::Parameter(_))
        )
    }

    fn this_owner(&self, call: Node<'_>) -> Option<String> {
        let on_this = (call.child_by_field_name("function"))
            .filter(|function| function.kind() == "member_expression")
            .and_then(|function| function.child_by_field_name("object"))
            .is_some_and(|object| object.kind() == "this");
        if on_this { self.this_class() } else { None }
    }

    // constraint: `this` is the instance of the class around the member whose body holds the use, an arrow function
    // keeping the `this` of the scope it is written in; a function expression or a function outside a class gives a
    // `this` of no known type; in a class body outside every member, `this` is an instance of the class in a field's
    // initializer and the class itself in a static one, both named by the class; a class expression's is named by the
    // owner of its members, the innermost owner around the use, as only a function's barrier stands between them
    pub(super) fn this_class(&self) -> Option<String> {
        let this_of = self.scopes.last()?.this_of?;
        let symbol = self.raw.symbols.get(this_of.0 as usize)?;
        if symbol.kind == SymbolKind::Class {
            Some(symbol.qualified_name.clone())
        } else if names_a_class(symbol.kind) {
            self.types
                .iter()
                .rev()
                .find_map(|scope| scope.owner.clone())
        } else {
            symbol.owner.clone()
        }
    }

    fn test_registration(&mut self, node: Node<'_>, callee: &str, receiver: Option<&str>) {
        let name = match receiver {
            None if TEST_HOOKS.contains(&callee) => callee.to_owned(),
            _ if registers_a_test(callee, receiver) => match description(node, self.source) {
                Some(description) => description,
                None => return,
            },
            _ => return,
        };
        let Some(body) = test_body(node, self.source) else {
            return;
        };

        let mut symbol = self.unowned(name, SymbolKind::Function, node);
        symbol.signature = signature_from(node.start_byte(), body, self.source);
        symbol.flags = symbol.flags.with_label(true);
        let id = self.raw.push_symbol(symbol);
        let this_of = self.lexical_this(body);
        self.scopes.push(Scope::spanning(body, body, id, this_of));
    }

    fn push_call(
        &mut self,
        (callee, receiver): (String, Option<String>),
        (node, name): (Node<'_>, Node<'_>),
        site_of: SymbolId,
    ) {
        if callee.is_empty() {
            return;
        }
        let passed = if self.flavor.counts_arguments() && node.kind() == "call_expression" {
            arguments::passed(node)
        } else {
            0
        };
        let (mut arguments, mut binds_apart) = (passed, false);
        // constraint: a module namespace's members are the bindings the module exports, so a call through one names an
        // export, where any other receiver is a value
        let mut calls_a_value = (receiver.as_deref())
            .is_some_and(|name| self.binding(name.as_bytes()) != Some(&Binding::Namespace));
        // constraint: a call at file scope, as the top level of a wrapper function's body, keeps its name alone, so a
        // local it calls is named there and not called
        if receiver.is_none() && !self.function_spans.is_empty() {
            match self.bindings.get(callee.as_bytes()) {
                Some(&Binding::Local(local, _)) if site_of != FILE_SCOPE => {
                    let mut local_call = LocalCall::new(site_of, local, start_line(name));
                    local_call.in_closure = self.in_closure(node);
                    self.raw.local_calls.push(local_call);
                    return;
                }
                Some(Binding::Parameter(_)) if self.file_is_generated => binds_apart = true,
                Some(Binding::Parameter(_)) => {
                    self.parameter_calls = true;
                    arguments = THROUGH_A_PARAMETER;
                    calls_a_value = true;
                }
                Some(Binding::Value(_)) => calls_a_value = true,
                None => self.locals.defer(self.raw.calls.len(), node.start_byte()),
                Some(_) => {}
            }
        }
        let mut call = CallRef::new(site_of, callee, receiver, start_line(name));
        call.in_closure = self.in_closure(node);
        call.binds_apart = binds_apart;
        call.calls_a_value = calls_a_value;
        call.arguments = arguments;
        self.raw.calls.push(call);
    }
}

// constraint: the language has no macro and sets `CallsApart::Marked`, so a call marked `binds_apart` binds nothing and
// stays a site, whose name `find_unused` reads as called
/// Settles the bare calls of a parameter: one binds nothing unless the file defines a function or a class of the name
/// that no type or namespace owns, other than the definition that makes the call.
pub(super) fn settle_parameter_calls(raw: &mut RawExtraction) {
    let RawExtraction { calls, symbols, .. } = raw;
    let mut defined: HashMap<&str, (usize, bool)> = HashMap::new();
    let free = |symbol: &&Symbol| {
        symbol.owner.is_none()
            && !symbol.flags.is_label()
            && matches!(symbol.kind, SymbolKind::Function | SymbolKind::Class)
    };
    for (id, symbol) in symbols
        .iter()
        .enumerate()
        .filter(|(_, symbol)| free(symbol))
    {
        defined
            .entry(&symbol.name)
            .and_modify(|(_, several)| *several = true)
            .or_insert((id, false));
    }
    let through_a_parameter = |call: &&mut CallRef| call.arguments == THROUGH_A_PARAMETER;
    for call in calls.iter_mut().filter(through_a_parameter) {
        call.arguments = 0;
        call.binds_apart = !defined
            .get(call.callee.as_str())
            .is_some_and(|&(id, several)| several || id != call.site_of.0 as usize);
    }
}

// constraint: the one symbol other than a class that is the `this` of a scope is the variable or the constant a class
// expression is bound to
pub(super) const fn names_a_class(kind: SymbolKind) -> bool {
    matches!(
        kind,
        SymbolKind::Class | SymbolKind::Constant | SymbolKind::Variable
    )
}

/// The call or the `new` a member call is written on, awaited or not: `opened()` in `opened()!.build()`, and
/// `await opened()` in `(await opened()).build()`.
fn called_object(call: Node<'_>) -> Option<Node<'_>> {
    let object = (call.child_by_field_name("function"))
        .filter(|function| function.kind() == "member_expression")?
        .child_by_field_name("object")?;
    let object = unwrapped(object);
    matches!(
        object.kind(),
        "call_expression" | "await_expression" | "new_expression"
    )
    .then_some(object)
}

/// The owner a path of calls starts from: the one named type of a union, every other type of which the walk can name,
/// and any receiver no union spells.
fn sole_type(owner: &str) -> Option<&str> {
    let Some(members) = owner.strip_prefix('|') else {
        return Some(owner);
    };
    (!members.is_empty() && !members.contains('|')).then(|| members.trim_start())
}

fn registers_a_test(callee: &str, receiver: Option<&str>) -> bool {
    receiver.map_or_else(
        || TEST_REGISTRARS.contains(&callee),
        |registrar| TEST_REGISTRARS.contains(&registrar) && TEST_MODIFIERS.contains(&callee),
    )
}

fn description(call: Node<'_>, source: &[u8]) -> Option<String> {
    let literal = first_string_argument(call, source)?;
    let description = trim_quotes(&literal);
    (!description.is_empty()).then(|| description.to_owned())
}

fn test_body<'t>(call: Node<'t>, source: &[u8]) -> Option<Node<'t>> {
    named_child_nodes(call.child_by_field_name("arguments")?)
        .find_map(|argument| function_value(argument, source))
}
