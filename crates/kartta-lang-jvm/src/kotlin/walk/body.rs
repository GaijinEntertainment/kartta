use kartta_lang::tree::{child_nodes, line, named_child_nodes, text};
use kartta_lang::{Access, CallRef, Receiver, UseRef};
use tree_sitter::Node;

use super::{OpenType, Walk, declared_name, extended_type, identifier, starts_upper, type_written};
use crate::walk::deferred::{Spelled, names_a_constant};

impl Walk<'_> {
    /// Records what `node`, inside a symbol's declaration, calls, uses or declares as a local; whether the walk goes on
    /// into its children.
    pub(super) fn body(&mut self, node: Node<'_>) -> bool {
        match node.kind() {
            "call_expression" => {
                if let Some(callee) = operand(node) {
                    self.call(callee, argument_count(node));
                }
            }
            "binary_expression" => {
                if let Some((callee, argument)) = generic_call(node) {
                    self.call(callee, 1);
                    self.type_named(argument, Access::Type);
                }
            }
            "infix_expression" => self.infix_call(node),
            "constructor_delegation_call" => self.delegation_call(node),
            "parameter" => self.parameter(node),
            "getter" | "setter" => self.accessor_locals(node),
            "lambda_literal" => self.lambda(node),
            "for_statement" | "catch_block" => self.header_locals(node),
            "navigation_expression" => self.navigation(node),
            "identifier" => {
                self.name_read(node);
                return false;
            }
            "user_type" if names_a_type(node) => self.type_named(node, Access::Type),
            _ => {}
        }
        true
    }

    // constraint: a call of a name in upper case is a class's constructor, and Kotlin writes no `new`, Kotlin
    // specification expressions.md
    fn call(&mut self, callee: Node<'_>, arguments: u8) {
        match callee.kind() {
            "identifier" => {
                let name = identifier(callee, self.source);
                if self.locals.contains_key(&name) {
                    return;
                }
                let spelled = match self.names.static_owner(&name) {
                    Some("") => return,
                    owner => owner.map(|owner| Spelled::Type(owner.to_owned())),
                };
                let mut call =
                    CallRef::new(self.site(), name, None, line(callee.start_position().row));
                call.calls_a_method = !starts_upper(&call.callee);
                call.arguments = arguments;
                self.push_call(call, spelled);
            }
            "navigation_expression" => {
                let (Some(object), Some(member)) = (operand(callee), last_identifier(callee))
                else {
                    return;
                };
                let name = identifier(member, self.source);
                let mut call =
                    CallRef::new(self.site(), name, None, line(member.start_position().row));
                call.arguments = arguments;
                // constraint: a qualified name of the class a call constructs names it from its package, as a
                // receiver does, so the class from the root is its receiver
                if starts_upper(&call.callee)
                    && let Some(chain) = self.type_chain(callee)
                {
                    self.defer(self.raw.calls.len(), false, Spelled::Type(chain));
                    self.raw.calls.push(call);
                    return;
                }
                call.calls_a_method = true;
                // constraint: a member extension of an implicit receiver comes ahead of a top-level extension,
                // `FirTowerResolveTask.kt`:358-396 of Kotlin 2.4.21, so `with(raise) { this@bind.bind() }` in an
                // extension `bind` runs the one the lambda's receiver offers, which the walk does not know
                let names_itself = object.kind() == "this_expression"
                    && (object.named_child(0))
                        .is_some_and(|label| identifier(label, self.source) == call.callee);
                let spelled = if names_itself && object.start_byte() < self.unseen_until {
                    Spelled::Value
                } else {
                    self.path_before(callee)
                        .map_or_else(|| self.spelled(object), Spelled::Path)
                };
                self.push_call(call, Some(spelled));
            }
            _ => {}
        }
    }

    // constraint: an infix call `a to b` calls the function `to` on `a` with `b`, Kotlin specification
    // expressions.md
    fn infix_call(&mut self, node: Node<'_>) {
        let (Some(object), Some(function)) = (node.named_child(0), node.named_child(1)) else {
            return;
        };
        if function.kind() != "identifier" {
            return;
        }
        let mut call = CallRef::new(
            self.site(),
            identifier(function, self.source),
            None,
            line(function.start_position().row),
        );
        call.calls_a_method = true;
        call.arguments = 1;
        let spelled = if prefixed(object, self.source) {
            Spelled::Value
        } else {
            self.spelled(object)
        };
        self.push_call(call, Some(spelled));
    }

    // constraint: `this(...)` runs another constructor of the caller's class and `super(...)` one of the class it
    // extends, Kotlin specification declarations.md:181-183
    fn delegation_call(&mut self, node: Node<'_>) {
        let Some(open) = self.types.last() else {
            return;
        };
        let (callee, receiver) = if child_nodes(node).any(|part| part.kind() == "super") {
            match &open.base {
                Some(base) => (base.clone(), "super"),
                None => return,
            }
        } else {
            (open.name.clone(), "this")
        };
        let mut call = CallRef::new(
            self.site(),
            callee,
            Some(receiver.to_owned()),
            line(node.start_position().row),
        );
        call.arguments = argument_count(node);
        self.raw.calls.push(call);
    }

    // constraint: a cast checks no type argument, Kotlin specification expressions.md:773-784, so the value may be of a
    // class that gives the type others
    /// What `object`, the expression a call or a member access is written on, spells of its type.
    fn spelled(&self, object: Node<'_>) -> Spelled {
        match object.kind() {
            "this_expression" => self.this_spelled(object),
            "super_expression" if object.named_child_count() == 0 => Spelled::Super,
            "identifier" => self.identifier_spelled(&identifier(object, self.source)),
            "navigation_expression" => self.access_spelled(object),
            "call_expression" => operand(object)
                .and_then(|callee| self.constructed(callee))
                .map_or(Spelled::Value, Spelled::Type),
            "parenthesized_expression" => named_child_nodes(object)
                .next()
                .filter(|inner| inner.kind() == "as_expression")
                .and_then(|cast| named_child_nodes(cast).nth(1))
                .and_then(|ty| self.declared_class(ty))
                .map_or(Spelled::Value, Spelled::Type),
            "unary_expression"
                if child_nodes(object).any(|part| matches!(part.kind(), "!!" | "++" | "--")) =>
            {
                operand(object).map_or(Spelled::Value, |inner| self.spelled(inner))
            }
            _ => Spelled::Value,
        }
    }

    // constraint: `this` is the innermost receiver in scope and `this@label` the innermost one of that label: the
    // object of a type by its name, a companion object's by its own, and the value an extension extends by the
    // extension's name, `ImplicitValueStorage.kt`:99-114 and `BodyResolveContext.kt`:351, :639, :879-881 and :936-952
    // of Kotlin 2.4.21
    /// What `this`, with or without a label, spells: the type whose object it names, or the type of the value an
    /// extension or an anonymous function around it extends; `Value` for the receiver of a lambda and for an object
    /// that makes no symbol.
    /// Without a label it is read as if no lambda around it had a receiver.
    fn this_spelled(&self, this: Node<'_>) -> Spelled {
        let label = (this.named_child(0)).map(|label| identifier(label, self.source));
        (self.receivers.iter().rev())
            .find(|(_, named, _)| *named == label)
            .map_or_else(
                || label.map_or(Spelled::This, |_| Spelled::Value),
                |(.., spelled)| spelled.clone(),
            )
    }

    /// Opens the receivers that `node`, of the kind `kind`, brings into scope, after the walk has opened its type.
    pub(super) fn open_receivers(&mut self, node: Node<'_>, kind: &str) {
        let typed = |extended| {
            self.declared(extended)
                .map_or(Spelled::Value, Spelled::Type)
        };
        let (label, labeled, unlabeled) = match kind {
            "lambda_literal" => (label_of(node, self.source), Spelled::Value, None),
            "anonymous_function" => {
                let Some(extended) = child_nodes(node)
                    .find(|part| part.kind() == "function_value_parameters")
                    .and_then(|parameters| extended_type(node, parameters))
                else {
                    return;
                };
                let spelled = typed(extended);
                (label_of(node, self.source), spelled.clone(), Some(spelled))
            }
            "function_declaration" | "property_declaration" => {
                let Some((name, extended)) =
                    declared_name(node).and_then(|name| Some((name, extended_type(node, name)?)))
                else {
                    return;
                };
                let named = named_child_nodes(name).next().unwrap_or(name);
                let spelled = typed(extended);
                (
                    Some(identifier(named, self.source)),
                    spelled.clone(),
                    Some(spelled),
                )
            }
            "class_declaration" | "object_declaration" => {
                let name = node.child_by_field_name("name");
                let open = (self.types.last()).filter(|open| open.start == node.start_byte());
                (
                    name.map(|name| identifier(name, self.source)),
                    object_of(open),
                    Some(Spelled::This),
                )
            }
            "companion_object" => {
                let name = node.child_by_field_name("name").map_or_else(
                    || "Companion".to_owned(),
                    |name| identifier(name, self.source),
                );
                (
                    Some(name),
                    object_of(self.owner_of(node)),
                    Some(Spelled::This),
                )
            }
            "object_literal" => (None, Spelled::Value, Some(Spelled::This)),
            _ => return,
        };
        let end = node.end_byte();
        if label.is_some() {
            self.receivers.push((end, label, labeled));
        }
        if let Some(spelled) = unlabeled {
            self.receivers.push((end, None, spelled));
        }
    }

    /// The class a call whose callee is `callee` constructs, as written: a name in upper case no local declares, or a
    /// qualified one.
    fn constructed(&self, callee: Node<'_>) -> Option<String> {
        match callee.kind() {
            "identifier" => {
                let name = identifier(callee, self.source);
                (starts_upper(&name) && !self.locals.contains_key(&name)).then_some(name)
            }
            "navigation_expression" => self.type_chain(callee),
            _ => None,
        }
    }

    // constraint: a simple name a call or a member access is written on names a local or a parameter in scope, else
    // a property, else a type or an object, Kotlin specification scoping.md; a name in upper case that no local
    // declares is a property where a type around it declares one, else taken for a type by the naming convention
    fn identifier_spelled(&self, name: &str) -> Spelled {
        match self.locals.get(name) {
            Some(Some(ty)) => Spelled::Type(ty.clone()),
            Some(None) => Spelled::Value,
            None if starts_upper(name) => Spelled::Named(name.to_owned(), Spelled::Class),
            None => Spelled::Field(name.to_owned()),
        }
    }

    /// The names in lower case that `callee` writes before the function it names, `fx.model` for `fx.model.open`, where
    /// the first is no local, so a package may be named by them.
    fn path_before(&self, callee: Node<'_>) -> Option<String> {
        let object = operand(callee)?;
        let mut first = object;
        while first.kind() == "navigation_expression" {
            first = operand(first)?;
        }
        let is_lower = |name: &String| !starts_upper(name);
        let first_name = (first.kind() == "identifier")
            .then(|| identifier(first, self.source))
            .filter(is_lower)
            .filter(|name| !self.locals.contains_key(name))?;
        let mut names = Vec::new();
        let mut at = object;
        while at != first {
            names.push(Some(identifier(last_identifier(at)?, self.source)).filter(is_lower)?);
            at = operand(at)?;
        }
        names.push(first_name);
        names.reverse();
        Some(names.join("."))
    }

    fn access_spelled(&self, access: Node<'_>) -> Spelled {
        let (Some(object), Some(member)) = (operand(access), last_identifier(access)) else {
            return Spelled::Value;
        };
        let name = identifier(member, self.source);
        match object.kind() {
            "this_expression" => match self.this_spelled(object) {
                Spelled::This => Spelled::Field(name),
                Spelled::Type(owner) => Spelled::Constant(owner, name),
                _ => Spelled::Value,
            },
            "super_expression" if object.named_child_count() == 0 => Spelled::SuperField(name),
            _ => self.type_chain(access).map_or_else(
                || match self.type_chain(object) {
                    Some(owner) if names_a_constant(&name) => Spelled::Constant(owner, name),
                    _ => Spelled::Value,
                },
                Spelled::Class,
            ),
        }
    }

    /// The dotted name `node` writes where it names a type, `fx.model.User` or `Outer.Inner`: identifiers alone, the
    /// first no local and its last starting in upper case.
    fn type_chain(&self, node: Node<'_>) -> Option<String> {
        let written = unprefixed(node, self.source)?;
        let first = written.split('.').next()?;
        let last = written.rsplit('.').next()?;
        let identifiers = written
            .split('.')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_alphanumeric() || c == '_'));
        (identifiers
            && !self.locals.contains_key(first)
            && starts_upper(last)
            && !names_a_constant_of_a_type(written))
        .then(|| written.to_owned())
    }

    fn navigation(&mut self, node: Node<'_>) {
        let Some(parent) = node.parent() else {
            return;
        };
        if parent.kind() == "call_expression" && parent.named_child(0) == Some(node)
            || spells_a_generic_call(node, parent)
        {
            return;
        }
        if self.names_a_package(node) {
            return;
        }
        let (Some(object), Some(member)) = (operand(node), last_identifier(node)) else {
            return;
        };
        let qualifies = matches!(parent.kind(), "navigation_expression" | "call_expression")
            && parent.named_child(0) == Some(node);
        if qualifies && self.type_chain(node).is_some() {
            self.type_named(node, Access::Read);
            return;
        }
        let name = identifier(member, self.source);
        let access = access_of(node, self.source);
        let at = line(member.start_position().row);
        match self.spelled(object) {
            Spelled::This => {
                self.push_use(
                    UseRef::new(self.site(), name, Receiver::Own, at),
                    access,
                    None,
                );
            }
            Spelled::Super => {
                let base = self.types.last().and_then(|open| open.base.clone());
                let site = UseRef::new(self.site(), name, Receiver::Path(String::new()), at);
                self.push_use(
                    site,
                    access,
                    Some(base.map_or(Spelled::Value, Spelled::Type)),
                );
            }
            spelled => {
                let site = UseRef::new(self.site(), name, Receiver::Path(String::new()), at);
                self.push_use(site, access, Some(spelled));
            }
        }
    }

    /// Whether `node`, an identifier or a member access of identifiers alone, is the package part of a qualified name,
    /// as `java.util` is in `java.util.List.of()`.
    fn names_a_package(&self, node: Node<'_>) -> bool {
        let mut at = node;
        if at.kind() == "identifier" && self.locals.contains_key(&identifier(at, self.source)) {
            return false;
        }
        while let Some(parent) = at.parent()
            && parent.kind() == "unary_expression"
        {
            at = parent;
        }
        while let Some(parent) = at.parent()
            && parent.kind() == "navigation_expression"
            && parent.named_child(0) == Some(at)
        {
            match last_identifier(parent) {
                Some(member) if starts_upper(&identifier(member, self.source)) => {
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
        let name = identifier(node, self.source);
        if self.locals.contains_key(&name) || self.names_a_package(node) {
            return;
        }
        let object =
            parent.kind() == "navigation_expression" && parent.named_child(0) == Some(node);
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
        self.push_use(site, access_of(node, self.source), None);
    }

    /// Records each type the tree leaves out before the byte `end`, inside a symbol's declaration, as a use of it,
    /// marked as one the tree holds there. A type alias records none, as it records no type the tree holds.
    pub(super) fn left_out_types(&mut self, end: usize) {
        while let Some(name) = self.left_out.pop_if(|name| name.start < end) {
            let at = name.start;
            let (from, mut row) = self.left_out_from;
            let before = self.source.get(from..at).unwrap_or_default();
            row += before.split(|byte| *byte == b'\n').skip(1).count();
            self.left_out_from = (at, row);
            if self.sites.is_empty() {
                continue;
            }
            let written = String::from_utf8_lossy(self.source.get(name).unwrap_or_default());
            let (calls, uses) = (self.raw.calls.len(), self.raw.uses.len());
            if let Some(site) = self.type_use(&written.replace('`', ""), row) {
                self.push_use(site, Access::Type, None);
            }
            self.mark_place(at, calls, uses);
        }
    }

    fn type_named(&mut self, node: Node<'_>, access: Access) {
        let written = match node.kind() {
            "user_type" => type_written(node, self.source),
            _ => unprefixed(node, self.source).map(str::to_owned),
        };
        if let Some(written) = written
            && let Some(site) = self.type_use(&written, node.start_position().row)
        {
            self.push_use(site, access, None);
        }
    }

    /// The use of the type `written` on `row`; `None` where its simple name may reach another type.
    fn type_use(&self, written: &str, row: usize) -> Option<UseRef> {
        let name = written
            .rsplit('.')
            .next()
            .unwrap_or(written)
            .trim()
            .to_owned();
        if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return None;
        }
        // constraint: a type written from its package names exactly that type, which its simple name reaches only
        // where the file's package holds it or a single-type import names it
        if let Some((qualifier, _)) = written.rsplit_once('.')
            && !starts_upper(qualifier)
            && self.raw.package.as_deref() != Some(qualifier)
            && self.names.imported(&name) != Some(written)
        {
            return None;
        }
        Some(UseRef::new(self.site(), name, Receiver::Bare, line(row)))
    }

    /// Binds the local a property declared in a body of code declares, with the type it is declared as or the class
    /// its initializer constructs.
    pub(super) fn local_property(&mut self, node: Node<'_>) {
        if let Some(declaration) =
            child_nodes(node).find(|part| part.kind() == "variable_declaration")
        {
            let ty = self.declared_type(node, declaration);
            if let Some(name) =
                named_child_nodes(declaration).find(|part| part.kind() == "identifier")
            {
                self.bind_local(node, identifier(name, self.source), ty);
            }
        }
        for declaration in
            child_nodes(node).filter(|part| part.kind() == "multi_variable_declaration")
        {
            self.untyped_locals(node, declaration);
        }
    }

    /// The type the property `node` declares in `declaration`, else the class its initializer constructs.
    pub(super) fn declared_type(&self, node: Node<'_>, declaration: Node<'_>) -> Option<String> {
        named_child_nodes(declaration)
            .find_map(|part| self.declared(part))
            .or_else(|| {
                child_nodes(node)
                    .skip_while(|part| part.kind() != "=")
                    .find(Node::is_named)
                    .filter(|value| {
                        value.kind() == "call_expression" && !prefixed(*value, self.source)
                    })
                    .and_then(|value| value.named_child(0))
                    .and_then(|callee| self.constructed(callee))
            })
    }

    fn parameter(&mut self, node: Node<'_>) {
        let Some(name) = named_child_nodes(node).find(|part| part.kind() == "identifier") else {
            return;
        };
        let ty = named_child_nodes(node).find_map(|part| self.declared(part));
        self.bind_local(node, identifier(name, self.source), ty);
    }

    // constraint: a setter's parameter is of the property's type, and `field` names the property's backing field in the
    // body of its accessors, Kotlin specification declarations.md:1400 and 1421-1426; the compiler declares `field`
    // there for a property that extends no type and whose type is written or an initializer's,
    // BodyResolveContext.kt:1068-1073 of Kotlin 2.4.21
    /// Binds the names the property around `accessor` gives the accessor's body: its backing field, where it may have
    /// one, and a setter's parameter.
    fn accessor_locals(&mut self, accessor: Node<'_>) {
        let Some(property) = accessor.parent() else {
            return;
        };
        let Some(declaration) = declared_name(property) else {
            return;
        };
        let typed = child_nodes(declaration).any(|part| part.kind() == ":")
            || child_nodes(property).any(|part| part.kind() == "=");
        if typed && extended_type(property, declaration).is_none() {
            let ty = self.declared_type(property, declaration);
            self.bind_local(accessor, "field".to_owned(), ty);
        }
        if let Some(name) = named_child_nodes(accessor).find(|part| part.kind() == "identifier") {
            let ty = self.declared_type(property, declaration);
            self.bind_local(accessor, identifier(name, self.source), ty);
        }
    }

    // constraint: a lambda with no parameter list of its own takes its one parameter as `it`, Kotlin specification
    // expressions.md
    fn lambda(&mut self, node: Node<'_>) {
        let Some(parameters) =
            named_child_nodes(node).find(|part| part.kind() == "lambda_parameters")
        else {
            self.bind_local(node, "it".to_owned(), None);
            return;
        };
        for parameter in named_child_nodes(parameters) {
            self.declared_locals(node, parameter);
        }
    }

    /// Binds the variables a `for` loop or a `catch` block declares in its header.
    fn header_locals(&mut self, node: Node<'_>) {
        for part in named_child_nodes(node) {
            if part.kind() == "identifier" && node.kind() == "catch_block" {
                let ty = named_child_nodes(node).find_map(|inner| type_written(inner, self.source));
                self.bind_local(node, identifier(part, self.source), ty);
                return;
            }
            self.declared_locals(node, part);
        }
    }

    /// Binds the variable `declaration` declares with its type, or the variables it destructures to, in the scope of
    /// `node`.
    fn declared_locals(&mut self, node: Node<'_>, declaration: Node<'_>) {
        match declaration.kind() {
            "variable_declaration" => {
                let ty = named_child_nodes(declaration).find_map(|part| self.declared(part));
                if let Some(name) =
                    named_child_nodes(declaration).find(|part| part.kind() == "identifier")
                {
                    self.bind_local(node, identifier(name, self.source), ty);
                }
            }
            "multi_variable_declaration" => self.untyped_locals(node, declaration),
            _ => {}
        }
    }

    fn untyped_locals(&mut self, node: Node<'_>, declaration: Node<'_>) {
        let source = self.source;
        for name in named_child_nodes(declaration)
            .filter(|part| part.kind() == "variable_declaration")
            .filter_map(|part| named_child_nodes(part).find(|inner| inner.kind() == "identifier"))
        {
            self.bind_local(node, identifier(name, source), None);
        }
    }

    // constraint: a local's scope is the rest of the block that declares it, a parameter's its function, lambda or
    // catch block, and a loop variable's its loop, Kotlin specification scoping.md
    /// Binds the local `name` that `node` declares, to the end of its scope.
    pub(super) fn bind_local(&mut self, node: Node<'_>, name: String, ty: Option<String>) {
        let mut scope = Some(node);
        while let Some(at) = scope
            && !matches!(
                at.kind(),
                "block"
                    | "lambda_literal"
                    | "catch_block"
                    | "for_statement"
                    | "function_declaration"
                    | "secondary_constructor"
                    | "anonymous_function"
                    | "getter"
                    | "setter"
                    | "when_entry"
            )
        {
            scope = at.parent();
        }
        let end = scope.map_or(usize::MAX, |scope| scope.end_byte());
        let outer = self.locals.insert(name.clone(), ty);
        self.scopes.push((end, name, outer));
    }

    // constraint: the graph counts the object of a call with a receiver among its arguments, and a function's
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
    /// types around its site where a property of theirs spells it.
    pub(super) fn defer(&mut self, at: usize, is_use: bool, spelled: Spelled) {
        let owners = match spelled {
            Spelled::Field(_) | Spelled::SuperField(_) | Spelled::Named(..) | Spelled::Path(_) => {
                self.owners()
            }
            _ => Vec::new(),
        };
        self.pending.push((at, is_use, owners, spelled));
    }
}

// constraint: a prefix operator applies to the whole postfix expression after it, KotlinParser.g4:426-428 of the
// specification, while the grammar puts it around the first operand, `(!a).b()`
/// The expression the call, the member access or the comparison `node` starts with, without the prefix operators the
/// grammar puts around it.
fn operand(node: Node<'_>) -> Option<Node<'_>> {
    node.named_child(0).map(after_prefixes)
}

/// The operand of the prefix operators around `node`, or `node` where it has none.
fn after_prefixes(mut node: Node<'_>) -> Node<'_> {
    while node.kind() == "unary_expression"
        && let Some(operand) = named_child_nodes(node).find(|part| !part.is_extra())
        && operand.start_byte() > node.start_byte()
    {
        node = operand;
    }
    node
}

/// Whether `chain` starts with a prefix operator, whose result is the value of the whole chain.
fn prefixed(chain: Node<'_>, source: &[u8]) -> bool {
    matches!(source[chain.start_byte()], b'!' | b'-' | b'+')
}

/// The text of `chain` after its prefix operators.
fn unprefixed<'s>(chain: Node<'_>, source: &'s [u8]) -> Option<&'s str> {
    let mut first = after_prefixes(chain);
    while prefixed(first, source)
        && let Some(object) = operand(first)
    {
        first = object;
    }
    std::str::from_utf8(&source[first.start_byte()..chain.end_byte()]).ok()
}

/// A value of the type `open` declares; `Value` where the declaration makes no symbol.
fn object_of(open: Option<&OpenType>) -> Spelled {
    open.map_or(Spelled::Value, |open| Spelled::Type(open.qualified.clone()))
}

// constraint: a lambda and an anonymous function take the label written before them, else the name of the function they
// are an argument of, `PsiRawFirBuilder.kt`:2280-2281, :2455, :3492 and :3718 of Kotlin 2.4.21
/// The label of the lambda or the anonymous function `node`, or `None` where it has none.
fn label_of(node: Node<'_>, source: &[u8]) -> Option<String> {
    let mut around = node.parent()?;
    while matches!(
        around.kind(),
        "annotated_lambda"
            | "labeled_expression"
            | "parenthesized_expression"
            | "value_argument"
            | "value_arguments"
    ) {
        if let Some(label) = child_nodes(around).find(|part| part.kind() == "label") {
            return Some(text(label, source).trim_end_matches('@').to_owned());
        }
        around = around.parent()?;
    }
    let mut callee = match around.kind() {
        "call_expression" => operand(around)?,
        "binary_expression" => generic_call(around)?.0,
        "infix_expression" => return Some(identifier(around.named_child(1)?, source)),
        _ => return None,
    };
    while callee.kind() == "call_expression" {
        callee = operand(callee)?;
    }
    let name = last_identifier(callee).unwrap_or(callee);
    Some(identifier(name, source))
}

/// The identifier a member access names last, `save` in `user?.save`.
fn last_identifier(node: Node<'_>) -> Option<Node<'_>> {
    named_child_nodes(node)
        .last()
        .filter(|member| member.kind() == "identifier")
}

/// Whether the type `node` writes names a type the extraction records as a use: not the part of a qualified type
/// another type node holds.
fn names_a_type(node: Node<'_>) -> bool {
    node.parent()
        .is_some_and(|parent| parent.kind() != "user_type")
}

/// Whether the last name of `written` is a constant of the type the name before it names, `Config.DEFAULT`.
fn names_a_constant_of_a_type(written: &str) -> bool {
    let mut names = written.rsplit('.');
    names.next().is_some_and(names_a_constant) && names.next().is_some_and(starts_upper)
}

/// How many arguments the call `node` passes: its value arguments and a trailing lambda.
fn argument_count(node: Node<'_>) -> u8 {
    let count = named_child_nodes(node)
        .map(|part| match part.kind() {
            "value_arguments" => named_child_nodes(part)
                .filter(|argument| argument.kind() == "value_argument")
                .count(),
            "annotated_lambda" => 1,
            _ => 0,
        })
        .sum::<usize>()
        + usize::from(lambda_outside(node));
    u8::try_from(count).unwrap_or(u8::MAX)
}

// constraint: a lambda after a call's parenthesized arguments is an argument of that call, KotlinParser.g4:481-483 of
// the specification and KotlinExpressionParsing.java:404-406 of Kotlin 2.4.21
/// Whether the trailing lambda of the call `node` hangs on a call around it, as the grammar reads `f(1) { }` as a call
/// of the call `f(1)` that passes the lambda alone.
fn lambda_outside(node: Node<'_>) -> bool {
    node.parent().is_some_and(|around| {
        around.kind() == "call_expression"
            && named_child_nodes(around)
                .skip(1)
                .all(|part| part.kind() == "annotated_lambda")
    })
}

/// How the expression `node` touches what it names: written by an assignment, read and written by a compound one or
/// an increment, else read. An increment before a chain, `++a.b`, is one of its last name alone.
fn access_of(node: Node<'_>, source: &[u8]) -> Access {
    let Some(parent) = node.parent() else {
        return Access::Read;
    };
    let is_object = |node: Node<'_>| {
        node.parent().is_some_and(|around| {
            matches!(
                around.kind(),
                "navigation_expression" | "index_expression" | "unary_expression"
            ) && around.start_byte() == node.start_byte()
        })
    };
    match parent.kind() {
        "assignment" if parent.child_by_field_name("left") == Some(node) => match parent
            .child_by_field_name("operator")
            .map(|operator| operator.kind())
        {
            Some("=") => Access::Write,
            _ => Access::Update,
        },
        "unary_expression"
            if child_nodes(parent).any(|part| matches!(part.kind(), "++" | "--"))
                && (parent.start_byte() == node.start_byte() || !is_object(parent)) =>
        {
            Access::Update
        }
        _ if matches!(
            source[node.start_byte()..],
            [b'+', b'+', ..] | [b'-', b'-', ..]
        ) && !is_object(node) =>
        {
            Access::Update
        }
        _ => Access::Read,
    }
}

// constraint: the grammar reads a call that passes one type argument and one value argument or a lambda,
// `f<T>(x)`, as the comparisons `(f < T) > (x)`, while the compiler takes a `<` after a callee that closes into a
// type argument list as one, KotlinExpressionParsing.java:400-421 and KotlinParsing.java:2485-2520
/// The callee and the type argument of the call `node` spells, where the grammar reads it as two comparisons.
fn generic_call(node: Node<'_>) -> Option<(Node<'_>, Node<'_>)> {
    let compares = |node: Node<'_>, by: &str| {
        node.child_by_field_name("operator")
            .is_some_and(|operator| operator.kind() == by)
    };
    let opened = node.child_by_field_name("left")?;
    let argument = node.child_by_field_name("right")?;
    if !(compares(node, ">")
        && compares(opened, "<")
        && matches!(
            argument.kind(),
            "parenthesized_expression" | "lambda_literal"
        ))
    {
        return None;
    }
    let callee = operand(opened)?;
    let type_argument = opened.child_by_field_name("right")?;
    let spelled = |part: Node<'_>| matches!(part.kind(), "identifier" | "navigation_expression");
    (spelled(callee) && spelled(type_argument)).then_some((callee, type_argument))
}

/// Whether `node`, a part of the comparison `parent`, is the callee or the type argument of a call the grammar reads
/// as two comparisons.
fn spells_a_generic_call(node: Node<'_>, parent: Node<'_>) -> bool {
    parent
        .parent()
        .and_then(generic_call)
        .is_some_and(|(callee, type_argument)| callee == node || type_argument == node)
}

/// Whether the identifier `node` is a name its parent declares, a label, a member name, a named argument's name or
/// the callee of a call, rather than an expression that reads a value.
fn declares(node: Node<'_>, parent: Node<'_>) -> bool {
    if parent.child_by_field_name("name") == Some(node) {
        return true;
    }
    match parent.kind() {
        "navigation_expression" => parent.named_child(0) != Some(node),
        "call_expression" => operand(parent) == Some(node),
        "unary_expression" => parent.parent().is_some_and(|around| {
            matches!(
                around.kind(),
                "unary_expression" | "call_expression" | "binary_expression"
            ) && declares(node, around)
        }),
        "infix_expression" => parent.named_child(1) == Some(node),
        "binary_expression" => spells_a_generic_call(node, parent),
        "value_argument" => node.next_sibling().is_some_and(|next| next.kind() == "="),
        "variable_declaration"
        | "parameter"
        | "class_parameter"
        | "enum_entry"
        | "type_alias"
        | "user_type"
        | "label"
        | "import"
        | "package_header"
        | "qualified_identifier"
        | "callable_reference"
        | "type_parameter"
        | "type_constraint"
        | "this_expression"
        | "super_expression"
        | "catch_block"
        | "setter"
        | "labeled_expression"
        | "lambda_parameters" => true,
        _ => false,
    }
}
