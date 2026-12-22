use std::collections::HashSet;

use kartta_lang::tree::named_child_nodes;
use kartta_lang::{Symbol, SymbolId};
use tree_sitter::Node;

/// What a file's top level holds, and so what its `return` hands out.
///
/// A statement that binds a name or writes into its value holds every value below it, outside a function, under that
/// name, and a `return` holds what it hands out. A read there takes the named value along.
#[derive(Default)]
pub(crate) struct Exports<'a> {
    holder: Option<Holder<'a>>,
    holder_end: usize,
    symbols: Vec<(SymbolId, Holder<'a>)>,
    reads: Vec<(Holder<'a>, &'a [u8])>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Holder<'a> {
    /// What other files reach: the value the file returns, the root table, or a value another module returned.
    Shared,
    Name(&'a [u8]),
}

impl<'a> Exports<'a> {
    /// Takes `node`, outside every function, as the holder of what is below it, unless one around it already is.
    pub(crate) fn enter(&mut self, node: Node<'_>, source: &'a [u8]) {
        if self.holder.is_some() && node.start_byte() < self.holder_end {
            return;
        }
        self.holder = holder(node, source);
        self.holder_end = node.end_byte();
        self.load(node, source);
    }

    // constraint: every file that loads a module gets the one value it returned (`SqModules::requireModule`), so a slot
    // written into a loaded value is one other files read
    fn load(&mut self, node: Node<'_>, source: &'a [u8]) {
        let bound = match node.kind() {
            "import_statement" | "import_slot" => node
                .child_by_field_name("alias")
                .or_else(|| node.child_by_field_name("name")),
            "variable_declaration" if binds_module(node, source) => {
                node.child_by_field_name("name")
            }
            "local_declaration" if binds_module(node, source) => {
                node.child_by_field_name("pattern")
            }
            _ => None,
        };
        let Some(bound) = bound else { return };
        let mut share = |name: Node<'_>| {
            self.reads
                .push((Holder::Shared, &source[name.byte_range()]));
        };
        if bound.kind() == "identifier" {
            share(bound);
        } else {
            named_child_nodes(bound)
                .filter_map(|field| field.child_by_field_name("name"))
                .for_each(share);
        }
    }

    /// Records that the top level defines the symbol `id`.
    pub(crate) fn define(&mut self, id: SymbolId) {
        if let Some(holder) = self.holder {
            self.symbols.push((id, holder));
        }
    }

    /// Records that the top level reads the value `name` holds.
    pub(crate) fn read(&mut self, name: &'a [u8]) {
        if let Some(holder) = self.holder {
            self.reads.push((holder, name));
        }
    }

    /// Records that the top level calls `callee`.
    pub(crate) fn call(&mut self, callee: Node<'_>, source: &'a [u8]) {
        // constraint: `__merge` returns a new table with the slots of the one it is called on, `__update` that one
        if !matches!(method(callee, source), Some(b"__merge" | b"__update")) {
            return;
        }
        let table = callee.child_by_field_name("receiver");
        if let Some(table) = table.filter(|table| table.kind() == "identifier") {
            self.read(&source[table.byte_range()]);
        }
    }

    /// Marks each symbol other files reach, straight or through the names a shared value reads.
    pub(crate) fn mark(mut self, symbols: &mut [Symbol]) {
        self.reads.sort_unstable();
        let mut shared = HashSet::from([Holder::Shared]);
        let mut pending = vec![Holder::Shared];
        while let Some(holder) = pending.pop() {
            let start = self.reads.partition_point(|&(by, _)| by < holder);
            let end = self.reads.partition_point(|&(by, _)| by <= holder);
            let held = self.reads[start..end].iter();
            let names = held.map(|&(_, name)| Holder::Name(name));
            pending.extend(names.filter(|&name| shared.insert(name)));
        }
        for (id, holder) in self.symbols {
            symbols[id.0 as usize].exported |= shared.contains(&holder);
        }
    }
}

fn binds_module(declaration: Node<'_>, source: &[u8]) -> bool {
    declaration
        .child_by_field_name("value")
        .is_some_and(|value| loads(base(value), source))
}

fn loads(call: Node<'_>, source: &[u8]) -> bool {
    call.child_by_field_name("callee").is_some_and(|callee| {
        let callee = &source[callee.byte_range()];
        matches!(callee, b"require" | b"require_optional")
    })
}

fn holder<'a>(node: Node<'_>, source: &'a [u8]) -> Option<Holder<'a>> {
    match node.kind() {
        "return_statement" => Some(Holder::Shared),
        "function_declaration"
        | "class_declaration"
        | "local_declaration"
        | "variable_declaration"
        | "const_declaration"
        | "enum_declaration" => node
            .child_by_field_name("name")
            .map(|name| Holder::Name(&source[name.byte_range()])),
        "assignment_expression" | "newslot_expression" => {
            written(node.child_by_field_name("left")?, source)
        }
        // constraint: `__update` writes its arguments' slots into the table or class it is called on
        "call_expression" => node
            .child_by_field_name("callee")
            .filter(|&callee| method(callee, source) == Some(b"__update"))
            .and_then(|callee| written(callee, source)),
        _ => None,
    }
}

fn method<'a>(callee: Node<'_>, source: &'a [u8]) -> Option<&'a [u8]> {
    callee
        .child_by_field_name("field")
        .map(|field| &source[field.byte_range()])
}

fn written<'a>(target: Node<'_>, source: &'a [u8]) -> Option<Holder<'a>> {
    let table = base(target);
    match table.kind() {
        "identifier" => Some(Holder::Name(&source[table.byte_range()])),
        // constraint: a slot of the root table is one every file reads
        "root_table_access" => Some(Holder::Shared),
        "call_expression" if loads(table, source) => Some(Holder::Shared),
        _ => None,
    }
}

fn base(mut access: Node<'_>) -> Node<'_> {
    while let Some(receiver) = access.child_by_field_name("receiver") {
        access = receiver;
    }
    access
}
