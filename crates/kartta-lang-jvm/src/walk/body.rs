use kartta_lang::tree::{line, named_child_nodes, text};
use kartta_lang::{Access, CallRef, Receiver, UseRef};
use tree_sitter::Node;

use super::Walk;
use super::deferred::{Spelled, names_a_constant};
use crate::arguments;

impl Walk<'_> {
    /// Records what `node`, inside a symbol's declaration, calls, uses or declares as a local; whether the walk goes on
    /// into its children.
    pub(super) fn body(&mut self, node: Node<'_>) -> bool {
        match node.kind() {
            "method_invocation" => self.invocation(node),
            "object_creation_expression" => self.creation(node),
            "explicit_constructor_invocation" => self.constructor_call(node),
            "local_variable_declaration" => self.locals_declared(node),
            "formal_parameter"
            | "catch_formal_parameter"
            | "enhanced_for_statement"
            | "resource"
            | "instanceof_expression" => self.local_declared(node),
            "spread_parameter" | "inferred_parameters" | "lambda_expression" => {
                self.untyped_locals(node);
            }
            "type_pattern" => self.pattern_declared(node),
            "binary_expression" => self.type_tests(node),
            "assignment_expression" if !self.narrowed.is_empty() => self.narrowing_assigned(node),
            "field_access" => self.field_access(node),
            "identifier" => {
                self.name_read(node);
                return false;
            }
            "type_identifier" | "scoped_type_identifier" => {
                if names_a_type(node) {
                    self.type_named(node, Access::Type);
                }
                return false;
            }
            "marker_annotation" | "annotation" => {
                if let Some(name) = node.child_by_field_name("name") {
                    self.type_named(name, Access::Type);
                }
            }
            _ => {}
        }
        true
    }

    fn invocation(&mut self, node: Node<'_>) {
        let Some(named) = node.child_by_field_name("name") else {
            return;
        };
        let name = text(named, self.source);
        let spelled = match node.child_by_field_name("object") {
            None => match self.names.static_owner(&name) {
                Some("") => return,
                owner => owner.map(|owner| Spelled::Type(owner.to_owned())),
            },
            Some(object) => Some(self.call_spelled(object)),
        };
        let mut call = CallRef::new(self.site(), name, None, line(named.start_position().row));
        call.calls_a_method = true;
        call.arguments = argument_count(node);
        self.push_call(call, spelled);
    }

    fn creation(&mut self, node: Node<'_>) {
        let Some((ty, name)) = node
            .child_by_field_name("type")
            .and_then(|ty| Some((ty, self.type_written(ty)?)))
        else {
            return;
        };
        let simple = name.rsplit('.').next().unwrap_or(&name).to_owned();
        let mut call = CallRef::new(self.site(), simple, None, line(ty.start_position().row));
        call.arguments = argument_count(node);
        // constraint: a qualified name of the class a creation instantiates names it from its package, JLS 6.5.5.2 and
        // 15.9.1, so the class from the root is its receiver, and no type of the file's that shares its simple name
        if name.contains('.') {
            self.defer(self.raw.calls.len(), false, Spelled::Type(name));
        }
        self.raw.calls.push(call);
    }

    // constraint: `super(...)` runs the constructor of the class the caller's class extends, and `this(...)` another
    // constructor of the caller's class, JLS 8.8.7.1
    fn constructor_call(&mut self, node: Node<'_>) {
        let Some(open) = self.types.last() else {
            return;
        };
        let (callee, receiver) = match node
            .child_by_field_name("constructor")
            .map(|kind| kind.kind())
        {
            Some("super") => match &open.base {
                Some(base) => (base.clone(), "super"),
                None => return,
            },
            _ => (open.name.clone(), "this"),
        };
        let mut call = CallRef::new(
            self.site(),
            callee,
            Some(receiver.to_owned()),
            line(node.start_position().row),
        );
        // constraint: an explicit constructor invocation passes no object of its own, as `new` passes none
        call.arguments = argument_count(node);
        self.raw.calls.push(call);
    }

    // constraint: a field access reads the field of the type its expression has, javac `Attr.java`:4558, the declared
    // one, where a call runs the override of its value's class, so a type that a test narrows a name to serves calls
    // alone
    /// What `object`, the expression a call is written on, spells of its type: the type a type test narrows a simple
    /// name to there where no local declared since shadows the name, else what [`Walk::spelled`] reads.
    fn call_spelled(&self, object: Node<'_>) -> Spelled {
        if object.kind() == "identifier" && !self.narrowed.is_empty() {
            let (at, name) = (object.start_byte(), text(object, self.source));
            if let Some((_, _, ty, _)) = self.narrowed.iter().rfind(|(over, narrowed, _, open)| {
                over.contains(&at)
                    && *narrowed == name
                    && (self.scopes.get(*open..))
                        .is_none_or(|later| later.iter().all(|(_, local, _)| *local != name))
            }) {
                return Spelled::Type(ty.clone());
            }
        }
        self.spelled(object)
    }

    /// What `object`, the expression a call or a field access is written on, spells of its type.
    fn spelled(&self, object: Node<'_>) -> Spelled {
        match object.kind() {
            "this" => Spelled::This,
            "super" => Spelled::Super,
            "identifier" => self.identifier_spelled(&text(object, self.source)),
            "field_access" => self.access_spelled(object),
            "object_creation_expression" => object
                .child_by_field_name("type")
                .and_then(|ty| self.type_written(ty))
                .map_or(Spelled::Value, Spelled::Type),
            "parenthesized_expression" => named_child_nodes(object)
                .next()
                .filter(|inner| inner.kind() == "cast_expression")
                .and_then(|cast| cast.child_by_field_name("type"))
                .and_then(|ty| self.type_written(ty))
                .map_or(Spelled::Value, Spelled::Type),
            _ => Spelled::Value,
        }
    }

    // constraint: a simple name a call or a field access is written on names a local variable or a parameter in
    // scope, else a field, else a type, JLS 6.5.2; a name in upper case that no local declares is a field where a type
    // around it declares one, else taken for a type by the naming convention of JLS 6.1
    fn identifier_spelled(&self, name: &str) -> Spelled {
        match self.locals.get(name) {
            Some(Some(ty)) => Spelled::Type(ty.clone()),
            Some(None) => Spelled::Value,
            None if starts_upper(name) => Spelled::Named(name.to_owned(), Spelled::Type),
            None => Spelled::Field(name.to_owned()),
        }
    }

    fn access_spelled(&self, access: Node<'_>) -> Spelled {
        let (Some(object), Some(field)) = (
            access.child_by_field_name("object"),
            access.child_by_field_name("field"),
        ) else {
            return Spelled::Value;
        };
        match (object.kind(), field.kind()) {
            ("this", "identifier") => Spelled::Field(text(field, self.source)),
            ("super", "identifier") => Spelled::SuperField(text(field, self.source)),
            (_, "this") => Spelled::Type(text(object, self.source)),
            _ => self
                .type_chain(access)
                .map_or_else(|| self.constant_spelled(object, field), Spelled::Type),
        }
    }

    /// What a constant a type declares spells, `Config.DEFAULT` written as `object.field`, else a value.
    fn constant_spelled(&self, object: Node<'_>, field: Node<'_>) -> Spelled {
        let name = text(field, self.source);
        match self.type_chain(object) {
            Some(owner) if field.kind() == "identifier" && names_a_constant(&name) => {
                Spelled::Constant(owner, name)
            }
            _ => Spelled::Value,
        }
    }

    /// The dotted name `node` writes where it names a type, `fx.model.User` or `Outer.Inner`: identifiers alone, the
    /// first no local and its last starting in upper case.
    fn type_chain(&self, node: Node<'_>) -> Option<String> {
        let written = std::str::from_utf8(&self.source[node.byte_range()]).ok()?;
        let first = written.split('.').next()?;
        let last = written.rsplit('.').next()?;
        let identifiers = written.split('.').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
        });
        (identifiers
            && !self.locals.contains_key(first)
            && starts_upper(last)
            && !names_a_constant_of_a_type(written))
        .then(|| written.to_owned())
    }

    fn field_access(&mut self, node: Node<'_>) {
        if self.names_a_package(node) {
            return;
        }
        let (Some(object), Some(field)) = (
            node.child_by_field_name("object"),
            node.child_by_field_name("field"),
        ) else {
            return;
        };
        if field.kind() != "identifier" {
            return;
        }
        let qualifies = node.parent().is_some_and(|parent| {
            matches!(parent.kind(), "method_invocation" | "field_access")
                && parent.child_by_field_name("object") == Some(node)
        });
        if qualifies && self.type_chain(node).is_some() {
            self.type_named(node, Access::Read);
            return;
        }
        let name = text(field, self.source);
        let access = access_of(node);
        let line = line(field.start_position().row);
        match object.kind() {
            "this" => self.push_use(
                UseRef::new(self.site(), name, Receiver::Own, line),
                access,
                None,
            ),
            // constraint: `super.f` names the field `f` of the superclass of the class around it, JLS 15.11.2
            "super" => {
                let base = self.types.last().and_then(|open| open.base.clone());
                let site = UseRef::new(self.site(), name, Receiver::Path(String::new()), line);
                self.push_use(
                    site,
                    access,
                    Some(base.map_or(Spelled::Value, Spelled::Type)),
                );
            }
            _ => {
                let spelled = self.spelled(object);
                let site = UseRef::new(self.site(), name, Receiver::Path(String::new()), line);
                self.push_use(site, access, Some(spelled));
            }
        }
    }

    /// Whether `node`, an identifier or a field access of identifiers alone, is the package part of a qualified type
    /// name, as `java.util` is in `java.util.List.of()`.
    fn names_a_package(&self, node: Node<'_>) -> bool {
        let mut at = node;
        if at.kind() == "identifier" && self.locals.contains_key(&text(at, self.source)) {
            return false;
        }
        while let Some(parent) = at.parent()
            && parent.kind() == "field_access"
            && parent.child_by_field_name("object") == Some(at)
        {
            match parent.child_by_field_name("field") {
                Some(field) if starts_upper(&text(field, self.source)) => {
                    return self.type_chain(parent).is_some();
                }
                Some(_) => at = parent,
                None => return false,
            }
        }
        false
    }

    fn name_read(&mut self, node: Node<'_>) {
        let Some(parent) = node.parent() else {
            return;
        };
        if declares(node, parent) {
            return;
        }
        let name = text(node, self.source);
        if self.locals.contains_key(&name) || self.names_a_package(node) {
            return;
        }
        let object = matches!(parent.kind(), "method_invocation" | "field_access")
            && parent.child_by_field_name("object") == Some(node);
        if object && starts_upper(&name) {
            self.type_named(node, Access::Read);
            return;
        }
        let site = UseRef::new(
            self.site(),
            name,
            Receiver::Bare,
            line(node.start_position().row),
        );
        self.push_use(site, access_of(node), None);
    }

    fn type_named(&mut self, node: Node<'_>, access: Access) {
        let written = text(node, self.source);
        let name = written
            .rsplit('.')
            .next()
            .unwrap_or(&written)
            .trim()
            .to_owned();
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
        {
            return;
        }
        // constraint: a type written from its package names exactly that type, JLS 6.5.5.2, which its simple name
        // reaches only where the file's package holds it or a single-type import names it
        if let Some((qualifier, _)) = written.rsplit_once('.')
            && !starts_upper(qualifier)
            && self.raw.package.as_deref() != Some(qualifier)
            && self.names.imported(&name) != Some(written.as_str())
        {
            return;
        }
        let site = UseRef::new(
            self.site(),
            name,
            Receiver::Bare,
            line(node.start_position().row),
        );
        self.push_use(site, access, None);
    }

    fn locals_declared(&mut self, node: Node<'_>) {
        let written = node
            .child_by_field_name("type")
            .and_then(|ty| self.declared(ty));
        let mut cursor = node.walk();
        for declarator in node.children_by_field_name("declarator", &mut cursor) {
            let Some(name) = declarator
                .child_by_field_name("name")
                .map(|name| text(name, self.source))
            else {
                continue;
            };
            let ty = if declarator.child_by_field_name("dimensions").is_some() {
                None
            } else if written.as_deref() == Some("var") {
                declarator
                    .child_by_field_name("value")
                    .filter(|value| value.kind() == "object_creation_expression")
                    .and_then(|value| value.child_by_field_name("type"))
                    .and_then(|ty| self.type_written(ty))
            } else {
                written.clone()
            };
            self.bind_local(node, name, ty);
        }
    }

    fn local_declared(&mut self, node: Node<'_>) {
        let Some(name) = node
            .child_by_field_name("name")
            .filter(|name| name.kind() == "identifier")
        else {
            return;
        };
        let ty = node
            .child_by_field_name("type")
            .or_else(|| node.child_by_field_name("right"))
            .or_else(|| named_child_nodes(node).find(|part| part.kind() == "catch_type"))
            .and_then(|ty| self.declared(ty));
        self.bind_local(node, text(name, self.source), ty);
    }

    fn untyped_locals(&mut self, node: Node<'_>) {
        let names = match node.kind() {
            "lambda_expression" => node
                .child_by_field_name("parameters")
                .filter(|parameters| parameters.kind() == "identifier")
                .into_iter()
                .collect(),
            _ => named_child_nodes(node)
                .filter(|part| part.kind() == "identifier")
                .chain(
                    named_child_nodes(node)
                        .filter(|part| part.kind() == "variable_declarator")
                        .filter_map(|declarator| declarator.child_by_field_name("name")),
                )
                .collect::<Vec<_>>(),
        };
        for name in names {
            self.bind_local(node, text(name, self.source), None);
        }
    }

    // constraint: javac evaluates the right operand of `&&` only where the left one is true, `Gen.java`:2207-2213,
    // and `instanceof` tests the value against the type it names, :2304-2307, so a name the left operand tests holds a
    // value of that type in the right one
    /// Narrows each simple name a type test checks among the operands of `node`, a `&&` expression, or of the chain of
    /// them it heads, over the operands after the test.
    fn type_tests(&mut self, node: Node<'_>) {
        if !is_and(node) {
            return;
        }
        if !self.chained.remove(&node.id()) {
            for operand in named_child_nodes(node) {
                self.narrow(operand, node.end_byte());
            }
        }
    }

    /// Narrows the simple name `test` tests the type of, or each one the operands of a `&&` `test` writes test, from
    /// the end of its test to the byte `end`.
    fn narrow(&mut self, test: Node<'_>, end: usize) {
        match test.kind() {
            "binary_expression" if is_and(test) => {
                self.chained.insert(test.id());
                for operand in named_child_nodes(test) {
                    self.narrow(operand, end);
                }
            }
            "parenthesized_expression" => {
                if let Some(inner) = named_child_nodes(test).next() {
                    self.narrow(inner, end);
                }
            }
            "instanceof_expression" => {
                if let (Some(value), Some(ty)) = (
                    (test.child_by_field_name("left")).filter(|value| value.kind() == "identifier"),
                    (test.child_by_field_name("right")).and_then(|ty| self.declared(ty)),
                ) {
                    let over = test.end_byte()..end;
                    (self.narrowed).push((over, text(value, self.source), ty, self.scopes.len()));
                }
            }
            _ => {}
        }
    }

    // constraint: a simple assignment stores the value assigned in the variable its left operand names, javac
    // `Gen.java`:2080, so a name narrowed to a type holds that type only up to an assignment to it
    /// Ends each narrowing of the simple name that `node`, an assignment, writes, at the assignment.
    fn narrowing_assigned(&mut self, node: Node<'_>) {
        let Some(left) =
            (node.child_by_field_name("left")).filter(|left| left.kind() == "identifier")
        else {
            return;
        };
        let (at, name) = (node.start_byte(), text(left, self.source));
        for (over, narrowed, ..) in &mut self.narrowed {
            if over.contains(&at) && *narrowed == name {
                over.end = at;
            }
        }
    }

    /// Binds the variable a type pattern, `User user`, declares, with the type it names.
    fn pattern_declared(&mut self, node: Node<'_>) {
        let ty = named_child_nodes(node)
            .next()
            .and_then(|ty| self.declared(ty))
            .filter(|ty| ty != "var");
        if let Some(name) = named_child_nodes(node).rfind(|part| part.kind() == "identifier") {
            self.bind_local(node, text(name, self.source), ty);
        }
    }

    // constraint: a local's scope is the rest of the block that declares it, a parameter's its method, lambda or catch
    // clause, and a variable of a `for` or a `try` header its statement, JLS 6.3
    /// Binds the local `name` that `node` declares, to the end of its scope.
    fn bind_local(&mut self, node: Node<'_>, name: String, ty: Option<String>) {
        let mut scope = Some(node);
        while let Some(at) = scope
            && !matches!(
                at.kind(),
                "block"
                    | "lambda_expression"
                    | "catch_clause"
                    | "for_statement"
                    | "enhanced_for_statement"
                    | "try_with_resources_statement"
                    | "switch_block_statement_group"
                    | "switch_rule"
                    | "method_declaration"
                    | "constructor_declaration"
                    | "compact_constructor_declaration"
            )
        {
            scope = at.parent();
        }
        let end = scope.map_or(usize::MAX, |scope| scope.end_byte());
        let outer = self.locals.insert(name.clone(), ty);
        self.scopes.push((end, name, outer));
    }

    /// The type `node` writes, without its type arguments and annotations, `Map.Entry` for `Map.Entry<K, V>`, or
    /// `None` for a primitive type, an array type, a union of catch types and `void`; `var` as written.
    pub(super) fn type_written(&self, node: Node<'_>) -> Option<String> {
        match node.kind() {
            "type_identifier" => Some(text(node, self.source)),
            "scoped_type_identifier" => {
                let parts: Vec<String> = named_child_nodes(node)
                    .filter_map(|part| self.type_written(part))
                    .collect();
                (!parts.is_empty()).then(|| parts.join("."))
            }
            "generic_type" => named_child_nodes(node)
                .find(|part| matches!(part.kind(), "type_identifier" | "scoped_type_identifier"))
                .and_then(|base| self.type_written(base)),
            "catch_type" => {
                let mut types = named_child_nodes(node);
                match (types.next(), types.next()) {
                    (Some(only), None) => self.type_written(only),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The type `node` writes, as [`Walk::type_written`] reads it, followed by the arguments [`arguments::written`]
    /// spells where it writes them.
    pub(super) fn declared(&self, node: Node<'_>) -> Option<String> {
        let written = self.type_written(node)?;
        Some(written + &arguments::written(node, self.source).unwrap_or_default())
    }

    // constraint: the graph counts the object of a call with a receiver among its arguments, and a method's
    // parameters without it
    fn push_call(&mut self, mut call: CallRef, spelled: Option<Spelled>) {
        if spelled.is_some() {
            call.arguments = call.arguments.saturating_add(1);
        }
        match spelled {
            None => {}
            Some(Spelled::This) => call.receiver = Some("this".to_owned()),
            Some(Spelled::Super) => call.receiver = Some("super".to_owned()),
            Some(spelled) => {
                call.receiver = Some(String::new());
                self.defer(self.raw.calls.len(), false, spelled);
            }
        }
        self.raw.calls.push(call);
    }

    fn push_use(&mut self, mut site: UseRef, access: Access, spelled: Option<Spelled>) {
        site.access = access;
        if let Some(spelled) = spelled {
            self.defer(self.raw.uses.len(), true, spelled);
        }
        self.raw.uses.push(site);
    }

    /// Leaves the call or the use at `at` for the walk to name its receiver once it has seen the whole file, with the
    /// types around its site where a field of theirs spells it.
    fn defer(&mut self, at: usize, is_use: bool, spelled: Spelled) {
        let owners = match spelled {
            Spelled::Field(_) | Spelled::SuperField(_) | Spelled::Named(..) => self.owners(),
            _ => Vec::new(),
        };
        self.pending.push((at, is_use, owners, spelled));
    }
}

// constraint: a type parameter's own name declares it, and a class instance creation records a call of the type it
// names
/// Whether the type `node` writes names a type the extraction records as a use.
fn names_a_type(node: Node<'_>) -> bool {
    let mut top = node;
    while let Some(parent) = top.parent()
        && matches!(parent.kind(), "generic_type" | "scoped_type_identifier")
        && named_child_nodes(parent).next() == Some(top)
    {
        top = parent;
    }
    let Some(parent) = top.parent() else {
        return false;
    };
    match parent.kind() {
        "type_parameter" => false,
        "object_creation_expression" => parent.child_by_field_name("type") != Some(top),
        _ => true,
    }
}

fn starts_upper(name: &str) -> bool {
    name.starts_with(|first: char| first.is_uppercase())
}

/// Whether the last name of `written` is a constant of the type the name before it names, `Config.DEFAULT`: a
/// package holds types and no fields, so `org.fmod.FMOD` names a type.
fn names_a_constant_of_a_type(written: &str) -> bool {
    let mut names = written.rsplit('.');
    names.next().is_some_and(names_a_constant) && names.next().is_some_and(starts_upper)
}

fn argument_count(node: Node<'_>) -> u8 {
    node.child_by_field_name("arguments")
        .map_or(0, |arguments| {
            u8::try_from(
                named_child_nodes(arguments)
                    .filter(|argument| !argument.is_extra())
                    .count(),
            )
            .unwrap_or(u8::MAX)
        })
}

/// How the expression `node` touches what it names: written by an assignment, read and written by a compound one or
/// an increment, else read.
fn access_of(node: Node<'_>) -> Access {
    let Some(parent) = node.parent() else {
        return Access::Read;
    };
    match parent.kind() {
        "assignment_expression" if parent.child_by_field_name("left") == Some(node) => match parent
            .child_by_field_name("operator")
            .map(|operator| operator.kind())
        {
            Some("=") => Access::Write,
            _ => Access::Update,
        },
        "update_expression" => Access::Update,
        _ => Access::Read,
    }
}

/// Whether the identifier `node` is a name its parent declares or a label, rather than an expression that reads one.
fn declares(node: Node<'_>, parent: Node<'_>) -> bool {
    if parent.child_by_field_name("name") == Some(node) {
        return true;
    }
    match parent.kind() {
        "field_access" => parent.child_by_field_name("field") == Some(node),
        "lambda_expression" => parent.child_by_field_name("parameters") == Some(node),
        "element_value_pair" => parent.child_by_field_name("key") == Some(node),
        "labeled_statement"
        | "break_statement"
        | "continue_statement"
        | "scoped_identifier"
        | "inferred_parameters"
        | "method_reference"
        | "type_pattern"
        | "record_pattern"
        | "record_pattern_component"
        | "package_declaration"
        | "import_declaration"
        | "module_declaration"
        | "annotation_type_body" => true,
        _ => false,
    }
}

/// Whether `node` is a binary expression of `&&`.
fn is_and(node: Node<'_>) -> bool {
    node.child_by_field_name("operator")
        .is_some_and(|operator| operator.kind() == "&&")
}
