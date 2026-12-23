use kartta_lang::tree::{line, text};
use kartta_lang::{CallRef, SymbolId};
use tree_sitter::Node;

use super::blocks::{CallForm, path_segments};
use super::declared::{DeclaredReceiver, Kept};
use super::syntax::{last_segment, path_text, type_base};
use super::{Emitter, open_impls_over};

pub(super) struct Target {
    pub(super) callee: String,
    pub(super) receiver: Option<String>,
    pub(super) names_own_type: bool,
    pub(super) declared: Option<DeclaredReceiver>,
    pub(super) calls_a_method: bool,
}

// constraint: `written` is the path of a scoped call's receiver as written, and `form` the shape a call inside a
// function body has, which binds it to an item its block declares
pub(super) struct Called {
    pub(super) target: Target,
    pub(super) written: Option<String>,
    pub(super) form: Option<CallForm>,
}

// constraint: a bare macro name binds an item its block declares, and a scoped one keeps the path as written, when it
// has a text the resolver reads
pub(super) enum MacroName {
    Bare(String),
    Scoped(String, Option<String>),
}

impl Target {
    pub(super) const fn new(callee: String, receiver: Option<String>) -> Self {
        Self {
            callee,
            receiver,
            names_own_type: false,
            declared: None,
            calls_a_method: false,
        }
    }

    // constraint: `x.f()` calls a method of `x`, never the function a field `f` holds, which Rust calls as `(x.f)()`
    pub(super) fn of_a_method(self) -> Self {
        Self {
            calls_a_method: true,
            ..self
        }
    }

    const fn none() -> Self {
        Self::new(String::new(), None)
    }
}

impl Emitter<'_> {
    // constraint: a scoped call's receiver path under the module chain replaces its receiver after the walk when the
    // file declares a type or module of that name, and a `self` or `Self` receiver follows the owner of the impl it
    // names when that owner settles; a bare call of a name a pattern binds, a parameter or a local, calls the value the
    // name holds, a closure or a function pointer, and binds no definition of the name, so it is no call
    pub(super) fn call(&mut self, node: Node<'_>, site_of: SymbolId) {
        let Some(function) = node.child_by_field_name("function") else {
            return;
        };
        if function.kind() == "identifier" && self.is_bound(&self.source[function.byte_range()]) {
            return;
        }
        let called = Called {
            target: self.call_target(function),
            written: receiver_path(function, self.source),
            form: call_form(function, self.source),
        };
        self.record_call((node, called_name(function)), site_of, called);
    }

    // constraint: `node` places the byte the call's scope is judged at, and `name` its line
    pub(super) fn record_call(
        &mut self,
        (node, name): (Node<'_>, Node<'_>),
        site_of: SymbolId,
        called: Called,
    ) {
        let Called {
            target,
            written,
            form,
        } = called;
        let path = written.as_deref().and_then(|path| self.module_path(path));
        let names_own_type = target.names_own_type;
        let declared = target.declared;
        let mut call = CallRef::new(
            site_of,
            target.callee,
            target.receiver,
            line(name.start_position().row),
        );
        call.calls_a_method = target.calls_a_method;
        call.in_closure = self.in_closure(node);
        if !self.push_call(call) {
            return;
        }
        if !self.functions.is_empty()
            && let Some(form) = form
        {
            self.record_block_call(node, form);
        }

        let index = self.raw.calls.len() - 1;
        if let Some(declared) = declared {
            self.declared_receivers.push((Kept::Call(index), declared));
        }
        if let Some(written) = written {
            let call = &self.raw.calls[index];
            let written = if call.receiver.is_none()
                && matches!(
                    written.rsplit("::").next(),
                    Some("crate" | "self" | "super")
                ) {
                format!("{written}::{}", call.callee)
            } else {
                written
            };
            self.record_written_path(index, written, node.start_byte());
        }
        if names_own_type && let Some(own) = &self.raw.calls[index].receiver {
            for at in open_impls_over(&self.types, own) {
                self.impl_owners[at].receivers.push(index);
            }
        }
        if let Some(path) = path {
            for at in open_impls_over(&self.types, &path) {
                self.impl_owners[at].paths.push(self.receiver_paths.len());
            }
            self.receiver_paths.push((index, path));
        }
    }

    // constraint: a scoped callee takes the last path segment before its name as the receiver, `Widget::new()`
    // calling `new` on `Widget`; a member call takes a named operand, a named field of `self`, the type a chain holds,
    // `self` as the type of the impl or trait around it, and anything else as the empty receiver
    fn call_target(&self, function: Node<'_>) -> Target {
        let mut function = function;
        while function.kind() == "generic_function" {
            let Some(inner) = function.child_by_field_name("function") else {
                return Target::none();
            };
            function = inner;
        }
        match function.kind() {
            "identifier" => Target::new(text(function, self.source), None),
            "scoped_identifier" => {
                let callee = function
                    .child_by_field_name("name")
                    .map_or_else(String::new, |name| text(name, self.source));
                let (receiver, names_own_type) = function
                    .child_by_field_name("path")
                    .map_or((None, false), |path| self.path_receiver(path));
                Target {
                    callee,
                    receiver,
                    names_own_type,
                    declared: None,
                    calls_a_method: false,
                }
            }
            "field_expression" => self.member_target(function).of_a_method(),
            _ => Target::none(),
        }
    }

    fn member_target(&self, function: Node<'_>) -> Target {
        let Some(field) = function.child_by_field_name("field") else {
            return Target::none();
        };
        let value = function.child_by_field_name("value");
        if let Some(value) = value.filter(|value| value.kind() == "identifier") {
            return self.named_target(text(field, self.source), value);
        }
        if let Some(own) = value.and_then(own_field) {
            return typed_target(
                text(field, self.source),
                self.field_receiver(own),
                &self.source[own.byte_range()],
            );
        }
        if let Some(chained) = value.and_then(|value| self.chain_receiver(value)) {
            return typed_target(text(field, self.source), Some(chained), b"");
        }
        let receiver = value.map(|value| match value.kind() {
            "self" => self.enclosing_type_name().unwrap_or_default(),
            _ => String::new(),
        });

        Target {
            callee: text(field, self.source),
            receiver,
            names_own_type: value.is_some_and(|value| value.kind() == "self"),
            declared: None,
            calls_a_method: false,
        }
    }

    // constraint: a method call on a name takes the type the name's parameter is declared as, and else the value's
    // receiver; one on a field of `self` takes the type the field is declared as, and else the field's name as a
    // value's receiver
    pub(super) fn named_target(&self, callee: String, value: Node<'_>) -> Target {
        typed_target(
            callee,
            self.declared_receiver(value),
            &self.source[value.byte_range()],
        )
    }

    // constraint: the path keywords `self`, `super` and `crate` name a module, so `self::f()` is a bare call of the
    // module's `f`
    fn path_receiver(&self, path: Node<'_>) -> (Option<String>, bool) {
        let base = if path.kind() == "generic_type" {
            type_base(path)
        } else {
            path
        };
        let terminal = if base.kind() == "scoped_identifier" {
            match base.child_by_field_name("name") {
                Some(name) => name,
                None => return (None, false),
            }
        } else {
            base
        };

        let name = text(terminal, self.source);
        if name == "Self" {
            return (self.enclosing_type_name(), true);
        }
        match terminal.kind() {
            "identifier" | "type_identifier" => (Some(name), false),
            _ => (None, false),
        }
    }

    pub(super) fn enclosing_type_name(&self) -> Option<String> {
        self.types.last().map(|scope| scope.name.clone())
    }

    pub(super) fn macro_call(&mut self, node: Node<'_>, site_of: SymbolId) {
        let Some(name) = node.child_by_field_name("macro") else {
            return;
        };
        let callee = last_segment(name, self.source);
        let name = if name.kind() == "identifier" {
            MacroName::Bare(callee)
        } else {
            MacroName::Scoped(callee, path_text(name, self.source))
        };
        self.record_macro_call(node, site_of, name);
    }

    pub(super) fn record_macro_call(&mut self, node: Node<'_>, site_of: SymbolId, name: MacroName) {
        let (callee, written) = match name {
            MacroName::Bare(callee) => (callee, None),
            MacroName::Scoped(callee, written) => (callee, Some(written)),
        };
        let mut call = CallRef::new(site_of, callee, None, line(node.start_position().row));
        call.binds_apart = true;
        call.in_closure = self.in_closure(node);
        if !self.push_call(call) {
            return;
        }
        match written {
            None => self.record_block_call(node, CallForm::Macro),
            Some(Some(written)) => {
                self.record_written_path(self.raw.calls.len() - 1, written, node.start_byte());
            }
            Some(None) => {}
        }
    }

    pub(super) fn in_closure(&mut self, node: Node<'_>) -> bool {
        let holder_start = self.functions.last().map_or(0, |scope| scope.start);
        self.closures.hold(node.start_byte(), holder_start)
    }

    fn push_call(&mut self, call: CallRef) -> bool {
        if call.callee.is_empty() {
            return false;
        }
        self.raw.calls.push(call);
        true
    }
}

/// The node that spells the name `function`, a call's callee, ends in, before its turbofish.
fn called_name(function: Node<'_>) -> Node<'_> {
    let mut function = function;
    while let Some(inner) = function.child_by_field_name("function") {
        function = inner;
    }
    (function.child_by_field_name("field"))
        .or_else(|| function.child_by_field_name("name"))
        .unwrap_or(function)
}

// constraint: a lowercase operand is a value, whose name alone would read as the module a path call names, so it
// records its name after a `.`, `.socket`, which names no module, import or owner, while the graph can still tell the
// one callable whose owner the name spells; a capitalised one, a unit struct or a static, names the item, and an
// own-type receiver of the conventions, `other`, the caller's own type
pub(super) fn value_receiver(spelled: &[u8]) -> String {
    let name = String::from_utf8_lossy(spelled);
    let names_an_item = name.starts_with(|first: char| first.is_ascii_uppercase())
        || crate::CONVENTIONS
            .own_type_receivers
            .is_some_and(|own| own.iter().any(|&own| own == name));
    if names_an_item {
        name.into_owned()
    } else {
        format!(".{name}")
    }
}

fn typed_target(
    callee: String,
    declared: Option<(String, bool, Option<DeclaredReceiver>)>,
    value: &[u8],
) -> Target {
    match declared {
        Some((receiver, names_own_type, declared)) => Target {
            callee,
            receiver: Some(receiver),
            names_own_type,
            declared,
            calls_a_method: false,
        },
        None => Target::new(callee, Some(value_receiver(value))),
    }
}

// constraint: `self.name`, a named field of the caller's own value; a tuple field, `self.0`, is none
pub(super) fn own_field(value: Node<'_>) -> Option<Node<'_>> {
    if value.kind() != "field_expression" || value.child_by_field_name("value")?.kind() != "self" {
        return None;
    }
    value
        .child_by_field_name("field")
        .filter(|field| field.kind() == "field_identifier")
}

fn call_form(function: Node<'_>, source: &[u8]) -> Option<CallForm> {
    let named = if function.kind() == "generic_function" {
        function.child_by_field_name("function")?
    } else {
        function
    };
    match named.kind() {
        "identifier" => Some(CallForm::Plain),
        "scoped_identifier" => named
            .child_by_field_name("path")
            .and_then(|path| path_segments(path, source))
            .map(CallForm::Path),
        _ => None,
    }
}

fn receiver_path(function: Node<'_>, source: &[u8]) -> Option<String> {
    let mut function = function;
    while function.kind() == "generic_function" {
        function = function.child_by_field_name("function")?;
    }
    (function.kind() == "scoped_identifier")
        .then(|| path_text(function.child_by_field_name("path")?, source))?
}
