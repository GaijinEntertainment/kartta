use kartta_lang::tree::{line, named_child_nodes};
use kartta_lang::{CallRef, LocalCall, SymbolId};
use tree_sitter::Node;

use super::Emitter;
use super::locals::LocalKind;
use super::syntax::{
    INSPECTING_CALLS, SERIALIZING_CALLS, TYPE_ONLY_KINDS, call_target, first_operand,
    is_pointer_indirection,
};

impl Emitter<'_> {
    pub(super) fn call(&mut self, node: Node<'_>, site_of: SymbolId) {
        let Some(function) = node.child_by_field_name("function") else {
            return;
        };
        let Some(invoked) = self.invoked(function) else {
            return;
        };
        self.named_by_call = Some(invoked.id());

        let target = self.spelled_receiver(invoked, call_target(invoked, self.source));
        let callee = target.0.as_str();
        if invoked.kind() == "identifier" && matches!(callee, "new" | "make") {
            self.record_allocated_type(node);
        }
        let serializes = SERIALIZING_CALLS.contains(&callee);
        if serializes || INSPECTING_CALLS.contains(&callee) {
            self.note_reflected_values(node, serializes);
        }
        if invoked.kind() == "identifier"
            && let Some(local) = self.innermost_local(callee, invoked.start_byte())
        {
            if let LocalKind::ValueSymbol(symbol) | LocalKind::TypeSymbol(symbol) = local.kind {
                let mut local_call =
                    LocalCall::new(site_of, symbol, line(node.start_position().row));
                local_call.in_closure = self.in_closure(node);
                self.raw.local_calls.push(local_call);
            }
            return;
        }
        let name = invoked.child_by_field_name("field").unwrap_or(invoked);
        self.push_call(target, (node, name), site_of);
    }

    // constraint: the receiver is the type path of the operand's value, and the empty receiver of a member call on a
    // value of no known type where the walk names none
    fn spelled_receiver(
        &self,
        invoked: Node<'_>,
        (callee, receiver): (String, Option<String>),
    ) -> (String, Option<String>) {
        let Some(operand) = invoked.child_by_field_name("operand") else {
            return (callee, receiver);
        };
        (callee, Some(self.value_path(operand).unwrap_or_default()))
    }

    // constraint: a conversion, `(T)(x)` or `(*T)(x)`, and a call of a parenthesized name, `(f)(x)`, have one tree, so
    // the operand in the parentheses is recorded as a use and the call as none
    fn invoked<'t>(&mut self, function: Node<'t>) -> Option<Node<'t>> {
        match function.kind() {
            "index_expression" => self.instantiated(function),
            "parenthesized_expression" => {
                if let Some(inner) = first_operand(function) {
                    let owner = self.use_owner();
                    self.record_type_operand(inner, owner);
                }
                None
            }
            _ => Some(function),
        }
    }

    pub(super) fn record_type_arguments(&mut self, index: Node<'_>) {
        let called = index
            .child_by_field_name("operand")
            .is_some_and(|operand| self.named_by_call == Some(operand.id()));
        if called || (self.instantiated(index).is_some() && self.spells_type_arguments(index)) {
            let owner = self.use_owner();
            let mut cursor = index.walk();
            for argument in index.children_by_field_name("index", &mut cursor) {
                self.record_type_operand(argument, owner);
            }
        }
    }

    // constraint: `table[Key]` and `pick[Key]` have one tree, and outside a call most such trees index a value, so a
    // type argument passes only as what a value's index does not spell, or as a bare name on an imported name, which a
    // package exports far more often as a generic function than as a table a sibling file's constant keys
    fn spells_type_arguments(&self, index: Node<'_>) -> bool {
        let mut index = index;
        let (argument, several) = indices(index);
        let Some(mut argument) = argument.filter(|_| !several) else {
            return several;
        };
        loop {
            match argument.kind() {
                "identifier" => {
                    return self.names_a_type(argument) || self.operand_is_imported(index);
                }
                "unary_expression" => return self.spells_pointer_type(argument),
                "parenthesized_expression" => match first_operand(argument) {
                    Some(inner) => argument = inner,
                    None => return false,
                },
                "index_expression" => match indices(argument) {
                    (Some(inner), false) => (index, argument) = (argument, inner),
                    (_, several) => return several,
                },
                kind => return TYPE_ONLY_KINDS.contains(&kind),
            }
        }
    }

    fn spells_pointer_type(&self, argument: Node<'_>) -> bool {
        is_pointer_indirection(argument)
            && (argument.child_by_field_name("operand")).is_some_and(|pointee| {
                pointee.kind() == "selector_expression" || self.names_a_type(pointee)
            })
    }

    fn names_a_type(&self, name: Node<'_>) -> bool {
        name.kind() == "identifier"
            && self
                .declaration_of(self.borrowed(name), name.start_byte())
                .is_some()
    }

    fn operand_is_imported(&self, index: Node<'_>) -> bool {
        index
            .child_by_field_name("operand")
            .and_then(|operand| operand.child_by_field_name("operand"))
            .filter(|qualifier| qualifier.kind() == "identifier")
            .is_some_and(|qualifier| {
                let name = self.borrowed(qualifier);
                self.import_names.iter().any(|import| import == name)
                    && !self.is_local(name, qualifier.start_byte())
            })
    }

    fn note_reflected_values(&mut self, call: Node<'_>, honors_skip_tags: bool) {
        let Some(arguments) = call.child_by_field_name("arguments") else {
            return;
        };
        for argument in named_child_nodes(arguments) {
            if honors_skip_tags && self.value_holds_channel(argument) {
                continue;
            }
            if let Some(path) = self.value_path(argument) {
                self.reflected_values.push((path, honors_skip_tags));
            }
        }
    }

    fn record_allocated_type(&mut self, call: Node<'_>) {
        if let Some(operand) = call
            .child_by_field_name("arguments")
            .and_then(first_operand)
        {
            let owner = self.use_owner();
            self.record_type_operand(operand, owner);
        }
    }

    // constraint: the walk reads one file, so a package-level variable that another file of the package declares
    // passes as a generic function
    pub(super) fn instantiated<'t>(&self, index: Node<'t>) -> Option<Node<'t>> {
        let operand = index.child_by_field_name("operand")?;
        let at = index.start_byte();
        let generic = match operand.kind() {
            "identifier" => {
                let name = self.borrowed(operand);
                !self.is_local(name, at) && !self.package_values.contains(name)
            }
            "selector_expression" => true,
            _ => false,
        };

        (generic && self.has_type_arguments(index, at)).then_some(operand)
    }

    fn has_type_arguments(&self, index: Node<'_>, at: usize) -> bool {
        match indices(index) {
            (Some(first), false) => self.is_type_argument(first, at),
            (_, several) => several,
        }
    }

    // constraint: the syntax cannot tell a type from a value, so a name the file does not declare as a value is taken
    // as a type argument
    fn is_type_argument(&self, node: Node<'_>, at: usize) -> bool {
        let mut waiting = vec![node];
        while let Some(node) = waiting.pop() {
            let inner = match node.kind() {
                "unary_expression" if is_pointer_indirection(node) => {
                    node.child_by_field_name("operand")
                }
                "parenthesized_expression" => first_operand(node),
                "index_expression" => match indices(node) {
                    (Some(first), several) => {
                        waiting.extend((!several).then_some(first));
                        node.child_by_field_name("operand")
                    }
                    (None, _) => None,
                },
                _ if self.is_type_name(node, at) => continue,
                _ => None,
            };
            let Some(inner) = inner else {
                return false;
            };
            waiting.push(inner);
        }
        true
    }

    fn is_type_name(&self, node: Node<'_>, at: usize) -> bool {
        match node.kind() {
            "identifier" => !self.is_value(self.borrowed(node), at),
            "selector_expression" => node.child_by_field_name("operand").is_some_and(|operand| {
                operand.kind() == "identifier" && !self.is_value(self.borrowed(operand), at)
            }),
            kind => TYPE_ONLY_KINDS.contains(&kind),
        }
    }

    fn push_call(
        &mut self,
        (callee, receiver): (String, Option<String>),
        (node, name): (Node<'_>, Node<'_>),
        site_of: SymbolId,
    ) {
        if callee.is_empty() || self.symbol_count == 0 {
            return;
        }

        let mut call = CallRef::new(site_of, callee, receiver, line(name.start_position().row));
        call.in_closure = self.in_closure(node);
        self.raw.calls.push(call);
    }

    pub(super) fn in_closure(&mut self, node: Node<'_>) -> bool {
        let holder_start = self.callers.last().map_or(0, |scope| scope.start);
        self.closures.hold(node.start_byte(), holder_start)
    }
}

/// The first index of an index expression, and whether a second follows it.
fn indices(index: Node<'_>) -> (Option<Node<'_>>, bool) {
    let mut cursor = index.walk();
    let mut written = index.children_by_field_name("index", &mut cursor);
    let first = written.next();
    (first, written.next().is_some())
}
