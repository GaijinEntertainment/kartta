use std::ops::Range;

use kartta_lang::tree::named_child_nodes;
use tree_sitter::Node;

use super::calls::{own_field, value_receiver};
use super::places::{FileTypes, OUTSIDE, Place};
use super::syntax::type_base;
use super::{Emitter, SymbolId};

// constraint: a method call on a parameter whose type its function declares names that type; `written` is the type's
// path in the source, `value` the parameter's name, which the receiver falls back to where the file cannot tell the
// type is one the tree may hold, and which a chain has none of, and `module` the chain of the inline module around the
// call, whose `use`s it sees, `module_end` that module's end, which keys the `use`s of its blocks, `local` whether
// a `let` or a call names the type, `hands_back` whether a method of the type may return a type of the tree, one its
// arguments name or, for a local, one the compiler infers, and `payload` whether the value is what a variant of the
// type holds, never the type itself
#[derive(Clone)]
pub(super) struct DeclaredReceiver {
    pub(super) written: Range<usize>,
    pub(super) value: Option<Range<usize>>,
    pub(super) module: Option<String>,
    pub(super) module_end: Option<usize>,
    pub(super) local: bool,
    pub(super) hands_back: bool,
    pub(super) payload: bool,
}

// constraint: what a `DeclaredReceiver` decides once the walk ends: a call's receiver, or a function's returned type
pub(super) enum Kept {
    Call(usize),
    Returned(usize),
}

// constraint: what a binding holds: the path of its type in the source, written in its function or, for a field a
// struct pattern binds, in the struct's declaration; or, for a `let` of a method call or a field of a struct the file
// does not give, the place in `returned_locals` of the path the graph reads; or the path of the enum whose variant
// holds it; or a type no item declares, a pointer or a primitive
#[derive(Clone)]
pub(super) enum LocalType {
    Written(Range<usize>),
    Field(Range<usize>),
    Returned(usize),
    Payload(Range<usize>),
    Outside,
}

// constraint: the enums of the toolchain whose variants hold a type of the toolchain, never one of their own type
// parameters as `Option` does, so a value a variant's pattern binds has no method of a type of the tree
const PAYLOADS: [&str; 4] = ["Component", "Entry", "IpAddr", "SocketAddr"];

// constraint: the most calls a receiver's path spells, which covers a builder's chain and bounds what it stores
const MAX_RETURNS: usize = 8;

impl Emitter<'_> {
    // constraint: a parameter declared `x: T`, `&T`, `&mut T`, `T<'a, U>`, `Box<T>`, `Rc<T>`, `Arc<T>`, `Self`, `impl
    // Trait` or `dyn Trait` names that type for a method call on it; a type parameter of the function or of the impl
    // or trait around it, a path through one, a tuple and any other pattern than a name, `mut` or not, name none; the
    // function's own region is the last one open
    pub(super) fn parameter_types(&mut self, function: Node<'_>) {
        let parameters = function
            .child_by_field_name("parameters")
            .into_iter()
            .flat_map(named_child_nodes)
            .filter(|parameter| parameter.kind() == "parameter");
        for parameter in parameters {
            let (Some(pattern), Some(declared)) = (
                parameter.child_by_field_name("pattern"),
                parameter.child_by_field_name("type"),
            ) else {
                continue;
            };
            let source = self.source;
            if let Some(name) = plain_name(pattern)
                && let Some(held) = declared_as(declared, function, source)
                && let Some(region) = self.regions.last_mut()
                && let Some(declared) = region.names.get_mut(&source[name.byte_range()])
            {
                declared.get_or_insert(held);
            }
        }
    }

    // constraint: a `let` of a name, `mut` or not, names the type it declares as a parameter does, the type its
    // initializer constructs, or what its method call returns; any other pattern names none
    pub(super) fn type_locals(
        &mut self,
        local: Node<'_>,
        names: &mut [(&[u8], Option<LocalType>)],
    ) {
        if let Some(declared) = self.local_type(local) {
            for (_, typed) in names {
                *typed = Some(declared.clone());
            }
        } else if let Some(pattern) = local.child_by_field_name("pattern") {
            self.destructured_types(pattern, names);
        }
    }

    fn local_type(&mut self, local: Node<'_>) -> Option<LocalType> {
        plain_name(local.child_by_field_name("pattern")?)?;
        let source = self.source;
        if let Some(declared) = local.child_by_field_name("type") {
            return declared_as(declared, enclosing_function(local)?, source);
        }
        let (held, unwrapped) = peeled(local.child_by_field_name("value")?, false, source);
        if let Some(path) = constructed_path(held, source) {
            let named = constructed_name(path, enclosing_function(local)?, source)?;
            return Some(LocalType::Written(named.byte_range()));
        }
        let returned = self.returned_receiver(held, unwrapped, 0)?;
        self.returned_locals.push(returned);
        Some(LocalType::Returned(self.returned_locals.len() - 1))
    }

    // constraint: a struct pattern types each name one of its fields binds, `f`, `f: name`, `ref f` or `mut f`, with
    // the field's declared type, as rustc's `check_struct_pat_fields` does (rustc_hir_typeck/src/pat.rs:2118); its path
    // is `Self` or a bare name; the struct beside the impl, or the one a bare name finds where no `use` of a block
    // around it brings the name, gives the type here, and any other the graph reads from the field, as the path
    // `T::.f` of the type the pattern names; a longer path and a nested pattern name none
    fn destructured_types(&mut self, pattern: Node<'_>, names: &mut [(&[u8], Option<LocalType>)]) {
        let source = self.source;
        let Some(path) =
            (pattern.child_by_field_name("type")).filter(|_| pattern.kind() == "struct_pattern")
        else {
            return;
        };
        let spelled = &source[path.byte_range()];
        let structure = if spelled == b"Self" {
            own_struct(pattern, source)
        } else {
            let module = self.modules.last().map(|module| module.end);
            let shadowed = std::str::from_utf8(spelled)
                .is_ok_and(|name| self.in_use_scope(name, pattern.start_byte(), module));
            (!shadowed)
                .then(|| declared_struct(spelled, pattern, source))
                .flatten()
        };
        let elsewhere = (structure.is_none() && path.kind() == "type_identifier")
            .then(|| self.receiver_of(path.byte_range(), true, None))
            .flatten();
        for field in named_child_nodes(pattern).filter(|field| field.kind() == "field_pattern") {
            let Some(name) = field.child_by_field_name("name") else {
                continue;
            };
            let bound = field
                .child_by_field_name("pattern")
                .map_or(Some(name), binding_name);
            let Some((_, typed)) = bound.and_then(|bound| {
                let bound = &source[bound.byte_range()];
                names.iter_mut().find(|(name, _)| *name == bound)
            }) else {
                continue;
            };
            if let Some(structure) = structure {
                *typed = declared_field(structure, name, source)
                    .and_then(|declared| declared_as(declared, structure, source))
                    .map(|held| match held {
                        LocalType::Written(written) => LocalType::Field(written),
                        held => held,
                    });
            } else if let Some((owner, own, declared)) = &elsewhere {
                let field = String::from_utf8_lossy(&source[name.byte_range()]);
                self.returned_locals
                    .push((format!("{owner}::.{field}"), *own, declared.clone()));
                *typed = Some(LocalType::Returned(self.returned_locals.len() - 1));
            }
        }
    }

    // constraint: a method call on a chain names the type the chain holds: the type `T::f()` constructs, read as a
    // `let`'s initializer is, what a method call returns, or what a name or a field of `self` declared `Option<T>` or
    // `Result<T, E>` holds once the chain unwraps it; any other chain names none and keeps the empty receiver
    pub(super) fn chain_receiver(
        &self,
        chain: Node<'_>,
    ) -> Option<(String, bool, Option<DeclaredReceiver>)> {
        self.chain_at(chain, 0)
    }

    fn chain_at(
        &self,
        chain: Node<'_>,
        calls: usize,
    ) -> Option<(String, bool, Option<DeclaredReceiver>)> {
        let source = self.source;
        let (held, unwrapped) = peeled(chain, false, source);
        if let Some(path) = constructed_path(held, source) {
            let named = constructed_name(path, enclosing_function(chain)?, source)?;
            return self.receiver_of(named.byte_range(), true, None);
        }
        if held.kind() == "call_expression" {
            return self.returned_receiver(held, unwrapped, calls);
        }
        if !unwrapped {
            return None;
        }
        if held.kind() == "identifier" {
            let (declared, local) = self.declared_type(&source[held.byte_range()])?;
            let (written, around) = match declared {
                LocalType::Written(written) => (written, enclosing_function(chain)?),
                LocalType::Field(written) => {
                    let structure = declaring_struct(chain, &written)?;
                    (written, structure)
                }
                LocalType::Returned(_) | LocalType::Payload(_) | LocalType::Outside => return None,
            };
            let declared = around.descendant_for_byte_range(written.start, written.end)?;
            let named = held_type(declared, around, source)?;
            return self.receiver_of(named.byte_range(), local, None);
        }
        let (declared, structure) = field_type(own_field(held)?, source)?;
        let named = held_type(declared, structure, source)?;
        self.receiver_of(named.byte_range(), false, None)
    }

    // constraint: a method call on `x.m()` names what `m` returns, which only the graph can read: the receiver spells
    // the path, `T::m()`, with `?` after a call the chain unwraps, from the type `x` names by the rules of any other
    // operand; `calls` counts the calls outside this one, as a path stops at `MAX_RETURNS` since it grows with each
    fn returned_receiver(
        &self,
        call: Node<'_>,
        unwrapped: bool,
        calls: usize,
    ) -> Option<(String, bool, Option<DeclaredReceiver>)> {
        if calls == MAX_RETURNS {
            return None;
        }
        let source = self.source;
        let function = call.child_by_field_name("function")?;
        let names_a_type = function.kind() == "generic_function";
        let function = if names_a_type {
            function.child_by_field_name("function")?
        } else {
            function
        };
        if function.kind() != "field_expression" {
            return None;
        }
        let method = function.child_by_field_name("field")?;
        let operand = function.child_by_field_name("value")?;
        let (owner, own, declared) = match operand.kind() {
            "identifier" => self.declared_receiver(operand)?,
            "self" => (self.enclosing_type_name()?, true, None),
            _ => match own_field(operand) {
                Some(field) => self.field_receiver(field)?,
                None => self.chain_at(operand, calls + 1)?,
            },
        };
        if owner.starts_with(OUTSIDE) {
            return None;
        }
        let owner = owner.split('|').next().unwrap_or(&owner);
        let method = String::from_utf8_lossy(&source[method.byte_range()]);
        let mark = if unwrapped { "?" } else { "" };
        let path = format!("{owner}::{method}(){mark}");
        let declared = declared.map(|declared| DeclaredReceiver {
            value: None,
            hands_back: declared.hands_back || names_a_type,
            ..declared
        });
        Some((path, own, declared))
    }

    // constraint: what a function gives the graph to read a chain through: the last segment of the type its return type
    // names, after a `?` where an `Option` or a `Result` holds it; an `async` function returns a future, which `.await`
    // alone opens, and no chain reads through it
    pub(super) fn returned_value(
        &self,
        function: Node<'_>,
    ) -> Option<(String, Option<DeclaredReceiver>)> {
        let source = self.source;
        let returned = unpinned(function.child_by_field_name("return_type")?, source);
        let is_async = named_child_nodes(function)
            .find(|child| child.kind() == "function_modifiers")
            .is_some_and(|modifiers| {
                source[modifiers.byte_range()]
                    .windows(5)
                    .any(|word| word == b"async")
            });
        if is_async {
            return None;
        }
        self.value_type(returned, function)
    }

    // constraint: what a field gives the graph to read a struct pattern of another file through: the type it is
    // declared as, read and kept as a return type is, since it types the local the pattern binds; `Self` and a type
    // parameter of the struct name none
    pub(super) fn field_value(&mut self, structure: Node<'_>, field: Node<'_>, id: SymbolId) {
        let Some((owner, declared)) = field
            .child_by_field_name("type")
            .and_then(|declared| self.value_type(declared, structure))
        else {
            return;
        };
        self.raw.symbols[id.0 as usize].value_types.push(owner);
        if let Some(declared) = declared {
            self.declared_receivers
                .push((Kept::Returned(id.0 as usize), declared));
        }
    }

    // constraint: an alias names the type it stands for (Rust Reference at 3989fe91, src/items/type-aliases.md:12,
    // `items.type.intro`), so a value of an alias of a pointer or of a type of the toolchain is one from outside the
    // tree; a type an `impl` or a trait declares is another item
    pub(super) fn alias(&mut self, item: Node<'_>) {
        if !self.types.is_empty() {
            return;
        }
        let Some((name, aliased)) = item
            .child_by_field_name("name")
            .zip(item.child_by_field_name("type"))
        else {
            return;
        };
        let aliased = match declared_as(aliased, item, self.source) {
            Some(LocalType::Written(written)) => Some(self.declared_at(written, false, None)),
            Some(_) => None,
            None => return,
        };
        self.aliases.push((name.byte_range(), aliased));
    }

    fn value_type(
        &self,
        declared: Node<'_>,
        around: Node<'_>,
    ) -> Option<(String, Option<DeclaredReceiver>)> {
        let source = self.source;
        let named = named_type(declared, around, source)?;
        let (named, mark) = if is_a_wrapper(named, source) {
            (held_type(named, around, source)?, "?")
        } else {
            (named, "")
        };
        let (owner, _, declared) = self.receiver_of(named.byte_range(), true, None)?;
        Some((format!("{mark}{owner}"), declared))
    }

    // constraint: the receiver of a method call on a parameter of a declared type is the type's last segment, `Self`
    // the type of the impl or trait around the call; the bool tells the latter, which follows that type's owner and
    // waits for no `use`, so it carries no `DeclaredReceiver`
    pub(super) fn declared_receiver(
        &self,
        value: Node<'_>,
    ) -> Option<(String, bool, Option<DeclaredReceiver>)> {
        let (declared, local) = self.declared_type(&self.source[value.byte_range()])?;
        match declared {
            LocalType::Written(written) | LocalType::Field(written) => {
                self.receiver_of(written, local, Some(value))
            }
            LocalType::Payload(written) => {
                let (owner, own, declared) = self.receiver_of(written, local, Some(value))?;
                let declared = declared.map(|declared| DeclaredReceiver {
                    payload: true,
                    ..declared
                });
                Some((owner, own, declared))
            }
            LocalType::Outside => Some((OUTSIDE.to_owned(), false, None)),
            LocalType::Returned(at) => {
                let (path, own, declared) = &self.returned_locals[at];
                let spelled = value_receiver(&self.source[value.byte_range()]);
                let declared = declared.clone().map(|declared| DeclaredReceiver {
                    value: Some(value.byte_range()),
                    ..declared
                });
                Some((format!("{path}|{spelled}"), *own, declared))
            }
        }
    }

    // constraint: a field of `self` names the type its declaration does, as a parameter's does, where the struct the
    // impl around the call names by a bare name is declared beside the impl, in its module or block; with no struct
    // beside it, the receiver spells the field of the impl's type, `T::.f|.f`, for the graph to read from the
    // struct's file, as rustc's `check_expr_field` finds the field wherever the struct lives
    // (rustc_hir_typeck/src/expr.rs:2783); a trait's method names none
    pub(super) fn field_receiver(
        &self,
        field: Node<'_>,
    ) -> Option<(String, bool, Option<DeclaredReceiver>)> {
        let source = self.source;
        let Some(structure) = struct_beside(enclosing_impl(field)?, source) else {
            let owner = self.enclosing_type_name()?;
            let spelled = &source[field.byte_range()];
            let name = String::from_utf8_lossy(spelled);
            let path = format!("{owner}::.{name}|{}", value_receiver(spelled));
            return Some((path, true, None));
        };
        match declared_as(declared_field(structure, field, source)?, structure, source)? {
            LocalType::Written(written) => self.receiver_of(written, false, Some(field)),
            _ => Some((OUTSIDE.to_owned(), false, None)),
        }
    }

    fn receiver_of(
        &self,
        written: Range<usize>,
        local: bool,
        value: Option<Node<'_>>,
    ) -> Option<(String, bool, Option<DeclaredReceiver>)> {
        let spelled = String::from_utf8_lossy(&self.source[written.clone()]);
        if spelled == "Self" {
            return Some((self.enclosing_type_name()?, true, None));
        }
        let owner = spelled
            .rsplit("::")
            .next()
            .unwrap_or(&spelled)
            .trim()
            .to_owned();
        Some((owner, false, Some(self.declared_at(written, local, value))))
    }

    fn declared_at(
        &self,
        written: Range<usize>,
        local: bool,
        value: Option<Node<'_>>,
    ) -> DeclaredReceiver {
        DeclaredReceiver {
            hands_back: (local && value.is_some()) || takes_a_type(&self.source[written.end..]),
            written,
            value: value.map(|value| value.byte_range()),
            module: self.modules.last().map(|module| module.chain.clone()),
            module_end: self.modules.last().map(|module| module.end),
            local,
            payload: false,
        }
    }

    // constraint: each receiver recorded on a declared type waits for the whole file, whose `use`s and declarations
    // tell where the type lies, and a function whose return type the file does not show to be one of the tree gives no
    // owner
    pub(super) fn keep_declared_receivers(&mut self) {
        let declared_receivers = std::mem::take(&mut self.declared_receivers);
        if declared_receivers.is_empty() {
            return;
        }
        let mut calls = std::mem::take(&mut self.raw.calls);
        let mut typed_paths = Vec::new();
        let mut unshown_returns = Vec::new();
        let types = FileTypes::of(self);
        for (kept, declared) in declared_receivers {
            let written = types.path(&declared);
            let place = types.place(&declared, &written);
            if place == Place::Shown && !declared.payload && types.keeps_the_path(&written) {
                let at = declared.written.start;
                typed_paths.push((written.to_string(), at, declared.module_end));
            }
            match kept {
                Kept::Call(call) => {
                    types.settle_receiver(&mut calls[call], &declared, (&written, place));
                }
                Kept::Returned(symbol) if place != Place::Shown => unshown_returns.push(symbol),
                Kept::Returned(_) => {}
            }
        }
        self.raw.calls = calls;
        self.typed_paths = typed_paths;
        for symbol in unshown_returns {
            self.raw.symbols[symbol].value_types.clear();
        }
    }
}

// constraint: a name `E::V(name)` binds holds what the variant does, told where the file shows `E` to be one of
// `PAYLOADS`; a variant a `use` brings bare names no enum
pub(super) fn payload_type(pattern: Node<'_>, source: &[u8]) -> Option<LocalType> {
    if pattern.kind() != "tuple_struct_pattern" {
        return None;
    }
    let named = pattern
        .child_by_field_name("type")?
        .child_by_field_name("path")?;
    let last = named.child_by_field_name("name").unwrap_or(named);
    let spelled = std::str::from_utf8(&source[last.byte_range()]).ok()?;
    (PAYLOADS.contains(&spelled)).then(|| LocalType::Payload(named.byte_range()))
}

fn plain_name(pattern: Node<'_>) -> Option<Node<'_>> {
    match pattern.kind() {
        "identifier" => Some(pattern),
        "mut_pattern" => named_child_nodes(pattern).find(|inner| inner.kind() == "identifier"),
        _ => None,
    }
}

// constraint: whether the type whose name ends where `after` starts is written with a type argument, past lifetimes
fn takes_a_type(after: &[u8]) -> bool {
    let after = after.trim_ascii_start();
    let after = after.strip_prefix(b"::").unwrap_or(after);
    after.strip_prefix(b"<").is_some_and(|arguments| {
        (arguments.split(|&byte| byte == b'>').next().into_iter())
            .flat_map(|arguments| arguments.split(|&byte| byte == b','))
            .map(<[u8]>::trim_ascii_start)
            .any(|argument| !argument.is_empty() && !argument.starts_with(b"'"))
    })
}

fn binding_name(pattern: Node<'_>) -> Option<Node<'_>> {
    match pattern.kind() {
        "ref_pattern" => plain_name(pattern.named_child(0)?),
        _ => plain_name(pattern),
    }
}

// constraint: a bare name finds the item the innermost block around it declares, then the module around them, and
// looks no further, as rustc_resolve's `resolve_ident_in_lexical_scope` does (ident.rs:348, :360)
fn declared_struct<'t>(name: &[u8], from: Node<'t>, source: &[u8]) -> Option<Node<'t>> {
    let mut around = from.parent()?;
    loop {
        let module = match around.kind() {
            "source_file" => true,
            "declaration_list" => around
                .parent()
                .is_some_and(|item| item.kind() == "mod_item"),
            "block" => false,
            _ => {
                around = around.parent()?;
                continue;
            }
        };
        let mut cursor = around.walk();
        let found = (around.named_children(&mut cursor))
            .filter(|item| matches!(item.kind(), "struct_item" | "union_item"))
            .find(|item| {
                (item.child_by_field_name("name"))
                    .is_some_and(|declared| &source[declared.byte_range()] == name)
            });
        if found.is_some() || module {
            return found;
        }
        around = around.parent()?;
    }
}

fn declaring_struct<'t>(node: Node<'t>, written: &Range<usize>) -> Option<Node<'t>> {
    let mut around = node;
    while let Some(up) = around.parent() {
        around = up;
    }
    around = around.descendant_for_byte_range(written.start, written.end)?;
    while !matches!(around.kind(), "struct_item" | "union_item") {
        around = around.parent()?;
    }
    Some(around)
}

fn enclosing_function(node: Node<'_>) -> Option<Node<'_>> {
    let mut around = node.parent()?;
    while around.kind() != "function_item" {
        around = around.parent()?;
    }
    Some(around)
}

// constraint: what a value holds under the methods of a `Result` or an `Option` that leave what they hold, and whether
// it is unwrapped: `?`, `.unwrap()` and `.expect(..)` take what `f` holds where `f` fails, with `.map_err(..)`,
// `.as_ref()` or `.as_mut()` between them, which alone leave a `Result` or an `Option`
fn peeled<'t>(value: Node<'t>, unwrapped: bool, source: &[u8]) -> (Node<'t>, bool) {
    let (mut value, mut unwrapped) = (value, unwrapped);
    loop {
        let operand = match value.kind() {
            "try_expression" => value.named_child(0),
            "call_expression" => unwrapping_receiver(value, unwrapped, source),
            _ => None,
        };
        let Some(operand) = operand else {
            return (value, unwrapped);
        };
        (value, unwrapped) = (operand, true);
    }
}

fn unwrapping_receiver<'t>(call: Node<'t>, unwrapped: bool, source: &[u8]) -> Option<Node<'t>> {
    let function = call
        .child_by_field_name("function")
        .filter(|function| function.kind() == "field_expression")?;
    let method = &source[function.child_by_field_name("field")?.byte_range()];
    let keeps = matches!(method, b"map_err" | b"as_ref" | b"as_mut");
    (matches!(method, b"unwrap" | b"expect") || (unwrapped && keeps))
        .then(|| function.child_by_field_name("value"))?
}

// constraint: the path of the type a call or a struct literal constructs: `T::f()` or `T { .. }`; a function named for
// a builder constructs that builder, another type; `f`'s return type goes unread, so any other function that returns
// another type still names `T`, an approximation ADR 3.55 accepts by its measured precision
fn constructed_path<'t>(value: Node<'t>, source: &[u8]) -> Option<Node<'t>> {
    if value.kind() == "struct_expression" {
        return literal_path(value.child_by_field_name("name")?, source);
    }
    if value.kind() != "call_expression" {
        return None;
    }
    let function = value.child_by_field_name("function")?;
    let named = if function.kind() == "generic_function" {
        function.child_by_field_name("function")?
    } else {
        function
    };
    let name = &source[named.child_by_field_name("name")?.byte_range()];
    (named.kind() == "scoped_identifier" && !name.ends_with(b"builder"))
        .then(|| named.child_by_field_name("path"))
        .flatten()
}

// constraint: a struct expression names a struct, a union or an enum's variant (Rust Reference,
// expressions/struct-expr.md, `expr.struct.intro`); a variant's path runs through its enum, told from a module by a
// capitalised segment, so `E::V { .. }` constructs `E` and `m::T { .. }` constructs `m::T`
fn literal_path<'t>(name: Node<'t>, source: &[u8]) -> Option<Node<'t>> {
    let name = if name.kind() == "generic_type_with_turbofish" {
        name.child_by_field_name("type")?
    } else {
        name
    };
    let variant_of = name
        .child_by_field_name("path")
        .filter(|path| names_a_type(*path, source));
    Some(variant_of.unwrap_or(name))
}

fn constructed_name<'t>(path: Node<'t>, function: Node<'_>, source: &[u8]) -> Option<Node<'t>> {
    let named = named_type(type_base(path), function, source)?;
    names_a_type(named, source).then_some(named)
}

// constraint: the type a declared `Option<T>` or `Result<T, E>` holds, through a path or an alias of the name, and none
// where `T` is another of the two, which a chain may unwrap in turn; `named` is the node `named_type` gives for the
// declaration, the base of its generic type
fn held_type<'t>(named: Node<'t>, around: Node<'_>, source: &[u8]) -> Option<Node<'t>> {
    if !is_a_wrapper(named, source) {
        return None;
    }
    let generic = named
        .parent()
        .filter(|parent| parent.kind() == "generic_type")?;
    let held = named_child_nodes(generic.child_by_field_name("type_arguments")?).next()?;
    named_type(unpinned(held, source), around, source).filter(|held| !is_a_wrapper(*held, source))
}

// constraint: a method call on a `Pin<P>` reaches what `P` points to
fn unpinned<'t>(returned: Node<'t>, source: &[u8]) -> Node<'t> {
    Some(returned)
        .filter(|returned| returned.kind() == "generic_type")
        .filter(|generic| {
            generic
                .child_by_field_name("type")
                .is_some_and(|base| &source[base.byte_range()] == b"Pin")
        })
        .and_then(|generic| {
            generic
                .child_by_field_name("type_arguments")?
                .named_child(0)
        })
        .unwrap_or(returned)
}

fn is_a_wrapper(named: Node<'_>, source: &[u8]) -> bool {
    let last = named.child_by_field_name("name").unwrap_or(named);
    matches!(&source[last.byte_range()], b"Option" | b"Result")
}

// constraint: a capitalised last segment names a type, and a lowercase one the module a free function lives in; `Box`,
// `Rc` and `Arc` hand a method call to what they point to, which their function does not name
fn names_a_type(path: Node<'_>, source: &[u8]) -> bool {
    let last = &source[path
        .child_by_field_name("name")
        .unwrap_or(path)
        .byte_range()];
    last.first().is_some_and(u8::is_ascii_uppercase) && !matches!(last, b"Box" | b"Rc" | b"Arc")
}

fn field_type<'t>(field: Node<'t>, source: &[u8]) -> Option<(Node<'t>, Node<'t>)> {
    let structure = own_struct(field, source)?;
    let declared = declared_field(structure, field, source)?;
    Some((named_type(declared, structure, source)?, structure))
}

fn own_struct<'t>(node: Node<'t>, source: &[u8]) -> Option<Node<'t>> {
    struct_beside(enclosing_impl(node)?, source)
}

fn enclosing_impl(node: Node<'_>) -> Option<Node<'_>> {
    let mut around = node.parent()?;
    while around.kind() != "impl_item" {
        if around.kind() == "trait_item" {
            return None;
        }
        around = around.parent()?;
    }
    Some(around)
}

fn struct_beside<'t>(around: Node<'t>, source: &[u8]) -> Option<Node<'t>> {
    let owner = type_base(around.child_by_field_name("type")?);
    if owner.kind() != "type_identifier" {
        return None;
    }
    let spelled = |node: Node<'_>| &source[node.byte_range()];
    let mut cursor = around.walk();
    (around.parent()?.named_children(&mut cursor))
        .filter(|item| matches!(item.kind(), "struct_item" | "union_item"))
        .find(|item| {
            (item.child_by_field_name("name")).is_some_and(|name| spelled(name) == spelled(owner))
        })
}

fn declared_field<'t>(structure: Node<'t>, field: Node<'_>, source: &[u8]) -> Option<Node<'t>> {
    let spelled = |node: Node<'_>| &source[node.byte_range()];
    let mut cursor = structure.walk();
    let declared = (structure
        .child_by_field_name("body")?
        .named_children(&mut cursor))
    .filter(|declared| declared.kind() == "field_declaration")
    .find(|declared| {
        (declared.child_by_field_name("name")).is_some_and(|name| spelled(name) == spelled(field))
    })?;
    declared.child_by_field_name("type")
}

// constraint: what a parameter, a field or a `let` of the declared type holds; a pointer, a slice, a primitive and a
// function pointer take their methods from the core library alone (Rust Reference at 3989fe91,
// items/implementations.md, `items.impl.inherent.coherence`), so a method call on one reaches no member of a type of
// the tree
fn declared_as(declared: Node<'_>, around: Node<'_>, source: &[u8]) -> Option<LocalType> {
    let pointee = pointee(declared, source)?;
    if matches!(
        pointee.kind(),
        "pointer_type" | "array_type" | "primitive_type" | "function_type"
    ) {
        return Some(LocalType::Outside);
    }
    ungeneric_type(pointee, around, source).map(|named| LocalType::Written(named.byte_range()))
}

// constraint: the node whose text is the path of the type a parameter names, a type or a trait
fn named_type<'t>(declared: Node<'t>, function: Node<'_>, source: &[u8]) -> Option<Node<'t>> {
    ungeneric_type(pointee(declared, source)?, function, source)
}

// constraint: the type a method call on the declared one reaches through references, `Box`, `Rc` and `Arc`, without
// its arguments
fn pointee<'t>(declared: Node<'t>, source: &[u8]) -> Option<Node<'t>> {
    let mut declared = declared;
    loop {
        declared = match declared.kind() {
            "reference_type" => declared.child_by_field_name("type")?,
            "generic_type" => {
                let base = declared.child_by_field_name("type")?;
                if matches!(&source[base.byte_range()], b"Box" | b"Rc" | b"Arc") {
                    named_child_nodes(declared.child_by_field_name("type_arguments")?).next()?
                } else {
                    base
                }
            }
            _ => return Some(declared),
        };
    }
}

fn ungeneric_type<'t>(declared: Node<'t>, function: Node<'_>, source: &[u8]) -> Option<Node<'t>> {
    match declared.kind() {
        "type_identifier" | "identifier" => {
            (!is_type_parameter(function, declared, source)).then_some(declared)
        }
        "scoped_type_identifier" | "scoped_identifier" => {
            let path = declared.child_by_field_name("path")?;
            let through_a_type = &source[path.byte_range()] == b"Self"
                || (path.kind() == "identifier" && is_type_parameter(function, path, source));
            (!through_a_type).then_some(declared)
        }
        "abstract_type" | "dynamic_type" => {
            let named = declared.child_by_field_name("trait")?;
            let named = if named.kind() == "generic_type" {
                named.child_by_field_name("type")?
            } else {
                named
            };
            matches!(named.kind(), "type_identifier" | "scoped_type_identifier").then_some(named)
        }
        _ => None,
    }
}

// constraint: a type parameter is declared by the function or by the impl or trait whose body holds it
fn is_type_parameter(function: Node<'_>, name: Node<'_>, source: &[u8]) -> bool {
    let spelled = &source[name.byte_range()];
    let owner = function
        .parent()
        .and_then(|body| body.parent())
        .filter(|owner| matches!(owner.kind(), "impl_item" | "trait_item"));
    [Some(function), owner]
        .into_iter()
        .flatten()
        .filter_map(|scope| scope.child_by_field_name("type_parameters"))
        .flat_map(named_child_nodes)
        .filter_map(|parameter| parameter.child_by_field_name("name"))
        .any(|parameter| &source[parameter.byte_range()] == spelled)
}
