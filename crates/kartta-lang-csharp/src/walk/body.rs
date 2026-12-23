use std::ops::Range;

use kartta_lang::tree::{child_nodes, line, named_child_nodes, text};
use kartta_lang::{Access, CallRef, Receiver, UseRef};
use tree_sitter::Node;

use super::Walk;
use super::names::Spelled;
use crate::arguments;
use crate::overrides::system_type;

impl Walk<'_> {
    /// Records what `node`, inside a symbol's declaration, calls, uses or declares as a local; whether the walk goes on
    /// into its children.
    pub(super) fn body(&mut self, node: Node<'_>) -> bool {
        match node.kind() {
            "invocation_expression" => self.invocation(node),
            "object_creation_expression" => self.creation(node),
            "constructor_initializer" => self.constructor_call(node),
            "base_list" => self.primary_base_call(node),
            "variable_declaration" => self.locals_declared(node),
            "binary_expression" => self.type_tests(node),
            "assignment_expression" if !self.narrowed.is_empty() => self.narrowing_assigned(node),
            "parameter"
            | "catch_declaration"
            | "declaration_expression"
            | "declaration_pattern"
            | "foreach_statement" => self.local_declared(node),
            "implicit_parameter" => self.bind_local(node, text(node, self.source), None),
            "local_function_statement" => {
                if let (Some(name), Some(scope)) = (node.child_by_field_name("name"), node.parent())
                {
                    self.bind_local(scope, text(name, self.source), None);
                }
            }
            "member_access_expression" => self.member_access(node),
            "member_binding_expression" => self.member_binding(node),
            "attribute" => self.attribute(node),
            "identifier" => {
                self.identifier(node);
                return false;
            }
            _ => {}
        }
        true
    }

    // constraint: an invocation's primary expression names a method group, through a simple name or a member access,
    // C# standard `expressions.md` 12.8.10.2; a simple name that a local holds is a delegate the local holds, and
    // `nameof` names no method
    fn invocation(&mut self, node: Node<'_>) {
        let Some(function) = node.child_by_field_name("function") else {
            return;
        };
        let (named, spelled) = match function.kind() {
            "identifier" | "generic_name" => (function, None),
            "member_access_expression" => {
                let (Some(name), Some(object)) = (
                    function.child_by_field_name("name"),
                    function.child_by_field_name("expression"),
                ) else {
                    return;
                };
                (name, Some(self.call_spelled(object)))
            }
            "member_binding_expression" => {
                let (Some(name), Some(object)) =
                    (function.child_by_field_name("name"), bound_object(function))
                else {
                    return;
                };
                (name, Some(self.call_spelled(object)))
            }
            _ => return,
        };
        let Some(name) = simple_name(named, self.source) else {
            return;
        };
        if spelled.is_none() && (name == "nameof" || self.locals.contains_key(&name)) {
            return;
        }
        self.registration(named, &name, node.child_by_field_name("arguments"));
        let mut call = CallRef::new(self.site(), name, None, line(named.start_position().row));
        call.calls_a_method = true;
        call.arguments = argument_count(node.child_by_field_name("arguments"));
        self.push_call(call, spelled);
    }

    // constraint: Microsoft.Extensions.DependencyInjection constructs the implementation type a registration names
    // with no factory or instance, the last type argument of the generic form, which takes no argument but a key, and
    // the last `typeof` of the form whose every argument but a key is a `typeof`,
    // `ServiceCollectionServiceExtensions.cs`, `ServiceCollectionServiceExtensions.Keyed.cs` and
    // `ServiceCollectionDescriptorExtensions.cs` at v10.0.1
    /// Records the construction a container makes of the class that a call of `method`, written as `named` with
    /// `arguments`, registers.
    fn registration(&mut self, named: Node<'_>, method: &str, arguments: Option<Node<'_>>) {
        let Some(keyed) = registers(method) else {
            return;
        };
        let arguments = (arguments.into_iter())
            .flat_map(named_child_nodes)
            .filter(|argument| argument.kind() == "argument")
            .filter_map(|argument| named_child_nodes(argument).last());
        let implementation = if named.kind() == "generic_name" {
            if arguments.count() != usize::from(keyed) {
                return;
            }
            named_child_nodes(named)
                .find(|part| part.kind() == "type_argument_list")
                .and_then(|types| named_child_nodes(types).last())
        } else {
            last_typeof(arguments, keyed)
        };
        let Some((ty, class)) = implementation.and_then(|ty| Some((ty, self.type_written(ty)?)))
        else {
            return;
        };
        let class = super::last_name(&self.names.type_named(&class)).to_owned();
        let mut call = CallRef::new(self.site(), class, None, line(ty.start_position().row));
        call.made_by_a_container = true;
        self.raw.calls.push(call);
    }

    // constraint: an object creation runs a constructor of the class it names, C# standard `expressions.md`
    // 12.8.17.2, which the graph binds through a call of the class's name
    fn creation(&mut self, node: Node<'_>) {
        let Some((ty, name)) = node
            .child_by_field_name("type")
            .and_then(|ty| Some((ty, self.type_written(ty)?)))
        else {
            return;
        };
        let simple = self.names.type_named(&name);
        let simple = super::last_name(&simple).to_owned();
        let mut call = CallRef::new(self.site(), simple, None, line(ty.start_position().row));
        call.arguments = argument_count(node.child_by_field_name("arguments"));
        self.raw.calls.push(call);
    }

    // constraint: `base(...)` runs a constructor of the class the caller's class derives from, and `this(...)` another
    // constructor of the caller's class, C# standard `classes.md` 15.11.2
    fn constructor_call(&mut self, node: Node<'_>) {
        let Some(open) = self.types.last() else {
            return;
        };
        let (callee, receiver) = if node.child(1).is_some_and(|word| word.kind() == "base") {
            match &open.base {
                Some(base) => (base.clone(), "base"),
                None => return,
            }
        } else {
            (open.name.clone(), "this")
        };
        let arguments = named_child_nodes(node).find(|part| part.kind() == "argument_list");
        let mut call = CallRef::new(
            self.site(),
            callee,
            Some(receiver.to_owned()),
            line(node.start_position().row),
        );
        // constraint: the graph counts the object of a call with a receiver among its arguments, `base` or `this` here
        call.arguments = argument_count(arguments).saturating_add(1);
        self.raw.calls.push(call);
    }

    // constraint: a base class written with arguments in a type with a primary constructor runs that class's
    // constructor, as `: base(...)` does, and is recorded as an object creation is, since the type it is written in
    // has no method to read `base` from
    fn primary_base_call(&mut self, node: Node<'_>) {
        let mut previous = None;
        for part in named_child_nodes(node) {
            if part.kind() == "argument_list"
                && let Some((ty, base)) = previous.and_then(|ty| Some((ty, self.type_written(ty)?)))
            {
                let callee = super::last_name(&self.names.type_named(&base)).to_owned();
                let mut call =
                    CallRef::new(self.site(), callee, None, line(ty.start_position().row));
                call.arguments = argument_count(Some(part));
                self.raw.calls.push(call);
            }
            previous = Some(part);
        }
    }

    // constraint: a member access reads the member that lookup finds in the type its expression has, C# standard
    // `expressions.md` 12.8.7, the declared one, where a call runs the override of its value's type, so a type that a
    // test narrows a name to serves calls alone
    /// What `object`, the expression a call is written on, spells of its type: the type a type test or a local's `this`
    /// initializer narrows a simple name to there where no local declared since shadows the name, else what
    /// [`Self::spelled`] reads.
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

    /// What `object`, the expression a call or a member access is written on, spells of its type.
    fn spelled(&self, object: Node<'_>) -> Spelled {
        match object.kind() {
            "this" => Spelled::This,
            "base" => Spelled::Base,
            "identifier" => {
                self.identifier_spelled(object.start_byte(), &text(object, self.source))
            }
            "predefined_type" => Spelled::Type(text(object, self.source)),
            "generic_name" => self
                .type_written(object)
                .map_or(Spelled::Value, Spelled::Type),
            "member_access_expression" => self.access_spelled(object),
            _ => self
                .expression_type(object)
                .map_or(Spelled::Value, Spelled::Type),
        }
    }

    // constraint: an implicitly typed local is of its initializer's type, C# standard `statements.md` 13.6.2.2; a cast
    // and an `as` expression are of the type they write, `expressions.md` 12.9.8 and 12.15.13; and `GetService<T>` and
    // `GetRequiredService<T>` of Microsoft.Extensions.DependencyInjection return their type argument,
    // `ServiceProviderServiceExtensions.cs`:21 and :61 at v10.0.1
    /// The type the expression `node` writes for its own value: the class an object creation names, the type a cast or
    /// an `as` expression converts to, and the type argument of a `GetService<T>` or `GetRequiredService<T>` call.
    fn expression_type(&self, node: Node<'_>) -> Option<String> {
        match node.kind() {
            "parenthesized_expression" => named_child_nodes(node)
                .next()
                .and_then(|inner| self.expression_type(inner)),
            "object_creation_expression" => node
                .child_by_field_name("type")
                .and_then(|ty| self.type_written(ty)),
            "cast_expression" => node
                .child_by_field_name("type")
                .and_then(|ty| self.value_type(ty)),
            "as_expression" => node
                .child_by_field_name("right")
                .and_then(|ty| self.value_type(ty)),
            "invocation_expression" => self.service_located(node),
            _ => None,
        }
    }

    /// The service type a `provider.GetService<T>()` or `provider.GetRequiredService<T>()` call written as `call` asks
    /// for.
    fn service_located(&self, call: Node<'_>) -> Option<String> {
        let method = call
            .child_by_field_name("function")
            .filter(|function| function.kind() == "member_access_expression")?
            .child_by_field_name("name")?;
        let mut parts = named_child_nodes(method);
        let name = text(parts.next()?, self.source);
        if !matches!(name.as_str(), "GetService" | "GetRequiredService") {
            return None;
        }
        let mut arguments = named_child_nodes(parts.next()?);
        let service = arguments.next()?;
        arguments
            .next()
            .is_none()
            .then(|| self.value_type(service))
            .flatten()
    }

    fn identifier_spelled(&self, at: usize, name: &str) -> Spelled {
        match self
            .locals
            .get(name)
            .or_else(|| self.initializer_parameter(at, name))
        {
            Some(Some(ty)) => Spelled::Type(ty.clone()),
            Some(None) => Spelled::Value,
            None if starts_upper(name) => Spelled::Named(name.to_owned()),
            None => Spelled::Field(name.to_owned()),
        }
    }

    fn access_spelled(&self, access: Node<'_>) -> Spelled {
        let (Some(object), Some(name)) = (
            access.child_by_field_name("expression"),
            access.child_by_field_name("name"),
        ) else {
            return Spelled::Value;
        };
        let name = text(name, self.source);
        match object.kind() {
            "this" => Spelled::Field(name),
            "base" => Spelled::BaseField(name),
            _ => self
                .type_chain(access)
                .map_or(Spelled::Value, Spelled::Type),
        }
    }

    /// The dotted name `node` writes where it may name a type, `Fx.Models.User` or `Outer.Inner`: identifiers alone,
    /// the first no local and every one starting in upper case.
    fn type_chain(&self, node: Node<'_>) -> Option<String> {
        let written = std::str::from_utf8(&self.source[node.byte_range()]).ok()?;
        let first = written.split('.').next()?;
        let identifiers = written.split('.').all(|part| {
            starts_upper(part) && part.chars().all(|c| c.is_alphanumeric() || c == '_')
        });
        (identifiers && !self.locals.contains_key(first)).then(|| written.to_owned())
    }

    // constraint: a member access names a member of what it is written on, C# standard `expressions.md` 12.8.7; one
    // that qualifies another access with names alone names a namespace or a type, which records no use of a member
    // constraint: `a?.b` reads the member `b` of the value `a` holds where `a` is not null, C# standard
    // `expressions.md` 12.8.8
    fn member_binding(&mut self, binding: Node<'_>) {
        let Some(parent) = binding.parent() else {
            return;
        };
        if parent.kind() == "invocation_expression"
            && parent.child_by_field_name("function") == Some(binding)
        {
            return;
        }
        let (Some(object), Some(member)) = (
            bound_object(binding),
            (binding.child_by_field_name("name")).and_then(|name| simple_name(name, self.source)),
        ) else {
            return;
        };
        let whole = (parent.kind() == "conditional_access_expression"
            && parent.child_by_field_name("condition") != Some(binding))
        .then_some(parent);
        let site = UseRef::new(
            self.site(),
            member,
            Receiver::Path(String::new()),
            line(binding.start_position().row),
        );
        self.push_use(
            site,
            access_of(whole.unwrap_or(binding)),
            Some(self.spelled(object)),
        );
    }

    fn member_access(&mut self, node: Node<'_>) {
        let Some(parent) = node.parent() else {
            return;
        };
        if parent.kind() == "invocation_expression"
            && parent.child_by_field_name("function") == Some(node)
        {
            return;
        }
        let (Some(object), Some(name)) = (
            node.child_by_field_name("expression"),
            node.child_by_field_name("name"),
        ) else {
            return;
        };
        let qualifies = matches!(
            parent.kind(),
            "member_access_expression" | "conditional_access_expression"
        ) && parent
            .child_by_field_name("expression")
            .or_else(|| parent.child_by_field_name("condition"))
            == Some(node);
        if qualifies && self.type_chain(node).is_some() {
            return;
        }
        let Some(member) = simple_name(name, self.source) else {
            return;
        };
        let access = access_of(node);
        let line = line(name.start_position().row);
        let (receiver, spelled) = match object.kind() {
            "this" => (Receiver::Own, None),
            "base" => (
                Receiver::Path(String::new()),
                Some(
                    self.types
                        .last()
                        .and_then(|open| open.base.clone())
                        .map_or(Spelled::Value, Spelled::Type),
                ),
            ),
            _ => (Receiver::Path(String::new()), Some(self.spelled(object))),
        };
        self.push_use(
            UseRef::new(self.site(), member, receiver, line),
            access,
            spelled,
        );
    }

    // constraint: an attribute's name names its class with or without the `Attribute` suffix, C# standard
    // `attributes.md`:318
    fn attribute(&mut self, node: Node<'_>) {
        let Some(name) = node
            .child_by_field_name("name")
            .and_then(|name| self.type_written(name))
        else {
            return;
        };
        let name = self.names.type_named(&name);
        let name = super::last_name(&name);
        let simple = name.split('`').next().unwrap_or(name);
        let class = if simple.ends_with("Attribute") {
            name.to_owned()
        } else {
            format!("{simple}Attribute{}", &name[simple.len()..])
        };
        let site = UseRef::new(
            self.site(),
            class,
            Receiver::Bare,
            line(node.start_position().row),
        );
        self.push_use(site, Access::Type, None);
    }

    fn identifier(&mut self, node: Node<'_>) {
        let Some(parent) = node.parent() else {
            return;
        };
        if declares(node, parent) || names_a_call(node, parent) {
            return;
        }
        if let Some(top) = type_written_at(node) {
            if names_a_type_use(top) {
                self.type_named(node, parent, Access::Type);
            }
            return;
        }
        let name = text(node, self.source);
        if self.locals.contains_key(&name)
            || self.types.last().is_some_and(|open| !open.record)
                && self
                    .initializer_parameter(node.start_byte(), &name)
                    .is_some()
        {
            return;
        }
        if let Some(creation) = initialized_by(node, parent) {
            let created = creation
                .child_by_field_name("type")
                .and_then(|ty| self.type_written(ty));
            if let Some(created) = created {
                let site = UseRef::new(
                    self.site(),
                    name,
                    Receiver::Bare,
                    line(node.start_position().row),
                );
                self.push_use(site, Access::Write, Some(Spelled::Type(created)));
            }
            return;
        }
        let name = super::with_arity(name, type_arguments_of(parent));
        let object = parent.kind() == "member_access_expression"
            && parent.child_by_field_name("expression") == Some(node);
        let access = if object && starts_upper(&name) {
            Access::Read
        } else {
            access_of(node)
        };
        let site = UseRef::new(
            self.site(),
            name,
            Receiver::Bare,
            line(node.start_position().row),
        );
        self.push_use(site, access, None);
    }

    fn type_named(&mut self, node: Node<'_>, parent: Node<'_>, access: Access) {
        let name = text(node, self.source);
        if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return;
        }
        let name = super::with_arity(name, type_arguments_of(parent));
        let name = super::last_name(&self.names.type_named(&name)).to_owned();
        let site = UseRef::new(
            self.site(),
            name,
            Receiver::Bare,
            line(node.start_position().row),
        );
        self.push_use(site, access, None);
    }

    fn locals_declared(&mut self, node: Node<'_>) {
        if node.parent().is_some_and(|parent| {
            matches!(
                parent.kind(),
                "field_declaration" | "event_field_declaration"
            )
        }) {
            return;
        }
        let written = node
            .child_by_field_name("type")
            .and_then(|ty| self.value_type(ty));
        for declarator in
            named_child_nodes(node).filter(|part| part.kind() == "variable_declarator")
        {
            let Some(name) = declarator
                .child_by_field_name("name")
                .map(|name| text(name, self.source))
            else {
                continue;
            };
            // constraint: `this` in an instance member is a value of the type it is written in, C# standard
            // `expressions.md` 12.8.14, so a local it initializes holds one, whose calls run that type's overrides;
            // a member access on the local still reads what lookup finds in the type the local writes, 12.8.7, which
            // alone reaches an explicit interface member implementation, `interfaces.md` 19.6.2
            let own = (child_nodes(declarator).any(|value| value.kind() == "this"))
                .then(|| self.types.last().map(|open| open.name.clone()))
                .flatten();
            let ty = (written.clone()).or_else(|| own.clone()).or_else(|| {
                named_child_nodes(declarator).find_map(|value| self.expression_type(value))
            });
            self.bind_local(node, name.clone(), ty);
            if written.is_some()
                && let Some(own) = own
            {
                let end = self.scopes.last().map_or(usize::MAX, |(end, ..)| *end);
                (self.narrowed).push((declarator.end_byte()..end, name, own, self.scopes.len()));
            }
        }
    }

    // constraint: `x && y` evaluates `y` only where `x` is true, C# standard `expressions.md` 12.17.2, and `E is T`
    // is true only where the value of `E` converts to `T`, 12.15.12.1, so a name that `x` tests holds a `T` in `y`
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
        // constraint: `is` binds tighter than `&&`, C# standard `expressions.md` 12.4.2, where tree-sitter-c-sharp
        // 0.24 reads `x is T && y` as `x` matched against a constant pattern `T && y`
        let tested = (node.parent())
            .filter(|pattern| pattern.kind() == "constant_pattern")
            .and_then(|pattern| pattern.parent())
            .filter(|test| test.kind() == "is_pattern_expression")
            .and_then(|test| test.child_by_field_name("expression"));
        if let Some(tested) = tested {
            let mut ty = node;
            while is_and(ty)
                && let Some(left) = ty.child_by_field_name("left")
            {
                ty = left;
            }
            self.narrowed_to(tested, Some(ty), ty.end_byte()..node.end_byte());
        }
    }

    /// Narrows the simple name `test` tests the type of, or each one the operands of a `&&` `test` writes test, from
    /// the end of its test to the byte `end`.
    fn narrow(&mut self, test: Node<'_>, end: usize) {
        let (value, ty) = match test.kind() {
            "binary_expression" if is_and(test) => {
                self.chained.insert(test.id());
                for operand in named_child_nodes(test) {
                    self.narrow(operand, end);
                }
                return;
            }
            "parenthesized_expression" => {
                if let Some(inner) = named_child_nodes(test).next() {
                    self.narrow(inner, end);
                }
                return;
            }
            "is_expression" => (
                test.child_by_field_name("left"),
                test.child_by_field_name("right"),
            ),
            "is_pattern_expression" => (
                test.child_by_field_name("expression"),
                test.child_by_field_name("pattern").and_then(pattern_type),
            ),
            _ => return,
        };
        if let Some(value) = value {
            self.narrowed_to(value, ty, test.end_byte()..end);
        }
    }

    /// Narrows `value` to the type `ty` over the bytes `over`, where `value` is a simple name and the walk names `ty`.
    fn narrowed_to(&mut self, value: Node<'_>, ty: Option<Node<'_>>, over: Range<usize>) {
        if value.kind() == "identifier"
            && let Some(ty) = ty.and_then(|ty| self.value_type(ty))
        {
            (self.narrowed).push((over, text(value, self.source), ty, self.scopes.len()));
        }
    }

    // constraint: a simple assignment stores the value assigned in the variable its left operand names, C# standard
    // `expressions.md` 12.24.2, so a name narrowed to a type holds that type only up to an assignment to it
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

    fn local_declared(&mut self, node: Node<'_>) {
        let name = match node.kind() {
            "foreach_statement" => node.child_by_field_name("left"),
            _ => node.child_by_field_name("name"),
        };
        let Some(name) = name.filter(|name| name.kind() == "identifier") else {
            return;
        };
        let ty = node
            .child_by_field_name("type")
            .and_then(|ty| self.value_type(ty));
        self.bind_local(node, text(name, self.source), ty);
    }

    // constraint: a local's scope is the block, the statement or the lambda that declares it, a parameter's the
    // member, the local function or the lambda it belongs to, C# standard `basic-concepts.md` 7.7.1
    /// Binds the local `name` that `node` declares, to the end of its scope.
    pub(super) fn bind_local(&mut self, node: Node<'_>, name: String, ty: Option<String>) {
        let mut scope = Some(node);
        while let Some(at) = scope
            && !matches!(
                at.kind(),
                "block"
                    | "lambda_expression"
                    | "anonymous_method_expression"
                    | "catch_clause"
                    | "for_statement"
                    | "foreach_statement"
                    | "using_statement"
                    | "fixed_statement"
                    | "switch_section"
                    | "local_function_statement"
                    | "accessor_declaration"
                    | "method_declaration"
                    | "constructor_declaration"
                    | "destructor_declaration"
                    | "operator_declaration"
                    | "conversion_operator_declaration"
                    | "indexer_declaration"
                    | "property_declaration"
            )
        {
            scope = at.parent();
        }
        let end = scope.map_or(usize::MAX, |scope| scope.end_byte());
        let outer = self.locals.insert(name.clone(), ty);
        self.scopes.push((end, name, outer));
    }

    /// The type `node` writes, with the count of its type arguments but without them, its nullability and array
    /// ranks, ``Fx.Models.User`1`` for `Fx.Models.User<T>[]?`, or `None` for a predefined type, a tuple, a pointer and
    /// `var`.
    pub(super) fn type_written(&self, node: Node<'_>) -> Option<String> {
        match node.kind() {
            "identifier" => Some(text(node, self.source)),
            "generic_name" => {
                let mut parts = named_child_nodes(node);
                let name = parts.find(|part| part.kind() == "identifier")?;
                let arguments = parts.find(|part| part.kind() == "type_argument_list");
                Some(super::with_arity(text(name, self.source), arguments))
            }
            "qualified_name" => {
                let parts: Vec<String> = named_child_nodes(node)
                    .filter_map(|part| self.type_written(part))
                    .collect();
                (!parts.is_empty()).then(|| parts.join("."))
            }
            "alias_qualified_name" => node
                .child_by_field_name("name")
                .and_then(|name| self.type_written(name)),
            "nullable_type" | "array_type" | "ref_type" | "scoped_type" => node
                .child_by_field_name("type")
                .and_then(|ty| self.type_written(ty)),
            _ => None,
        }
    }

    // constraint: a value of a predefined type is of the struct or the class its keyword stands for, and an array of
    // one deriving from `System.Array`, C# standard `types.md` 8.2.5 and `arrays.md` 17.2.2, which no file of the
    // repository declares
    /// The class a value declared with the type `node` is of, as a receiver names it: its
    /// [`Self::value_class`], followed by the arguments [`arguments::written`] spells where the type writes them.
    pub(super) fn value_type(&self, node: Node<'_>) -> Option<String> {
        Some(
            self.value_class(node)?
                + &arguments::written(node, self.source, &|name| self.names.aliased(name))
                    .unwrap_or_default(),
        )
    }

    /// The class a value declared with the type `node` is of, without its type arguments: the type
    /// [`Self::type_written`] reads, else the `System` type a predefined type's keyword stands for, `String` for
    /// `string`, and `Array` for an array.
    pub(super) fn value_class(&self, node: Node<'_>) -> Option<String> {
        match node.kind() {
            "predefined_type" => std::str::from_utf8(&self.source[node.byte_range()])
                .ok()
                .map(|keyword| system_type(keyword).to_owned()),
            "array_type" => Some("Array".to_owned()),
            "nullable_type" => node
                .child_by_field_name("type")
                .and_then(|ty| self.value_class(ty)),
            _ => self.type_written(node),
        }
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
            Some(Spelled::Base) => call.receiver = Some("base".to_owned()),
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
            Spelled::Field(_) | Spelled::BaseField(_) | Spelled::Named(_) => self.owners(),
            _ => Vec::new(),
        };
        self.pending.push((at, is_use, owners, spelled));
    }
}

// constraint: tree-sitter-c-sharp 0.24 reads the type of `x is T` as a constant pattern where `T` is a simple name
/// The type the pattern `pattern` tests a value against, where it names one.
fn pattern_type(pattern: Node<'_>) -> Option<Node<'_>> {
    match pattern.kind() {
        "type_pattern" | "declaration_pattern" => pattern.child_by_field_name("type"),
        "constant_pattern" => named_child_nodes(pattern)
            .next()
            .filter(|ty| matches!(ty.kind(), "identifier" | "generic_name")),
        _ => None,
    }
}

// constraint: everything after a conditional access's `?` reads the value its condition holds, C# standard
// `expressions.md` 12.8.8, and tree-sitter-c-sharp 0.25 puts that whole chain inside the access, `a?.b.c()` as `a` and
// `.b.c()`, a further `?` nesting to the right, its `grammar.js`:1940-1944
/// The expression whose value the member binding `binding` reads: the condition of the conditional access whose chain
/// it starts, `a` of `a?.b.c()`.
fn bound_object(binding: Node<'_>) -> Option<Node<'_>> {
    let mut at = binding;
    loop {
        let parent = at.parent()?;
        if parent.kind() == "conditional_access_expression" {
            let condition = parent.child_by_field_name("condition")?;
            if condition != at {
                return Some(condition);
            }
        }
        at = parent;
    }
}

/// Whether `node` is a binary expression of `&&`.
fn is_and(node: Node<'_>) -> bool {
    node.child_by_field_name("operator")
        .is_some_and(|operator| operator.kind() == "&&")
}

/// The type argument list of `parent` where it is the generic name an identifier starts, `<int>` of `Box<int>`.
fn type_arguments_of(parent: Node<'_>) -> Option<Node<'_>> {
    if parent.kind() != "generic_name" {
        return None;
    }
    named_child_nodes(parent).find(|part| part.kind() == "type_argument_list")
}

/// The name a call's or an access's `name` writes, without its type arguments.
/// The type the last `typeof` of `arguments` writes, where each of them but a keyed method's key, the second, is a
/// `typeof`.
fn last_typeof<'t>(arguments: impl Iterator<Item = Node<'t>>, keyed: bool) -> Option<Node<'t>> {
    let mut written = None;
    for (at, argument) in arguments.enumerate() {
        if keyed && at == 1 {
            continue;
        }
        if argument.kind() != "typeof_expression" {
            return None;
        }
        written = Some(argument.child_by_field_name("type")?);
    }
    written
}

/// Whether a method of `name` registers a service with Microsoft.Extensions.DependencyInjection, `AddScoped` or
/// `TryAddKeyedSingleton`, and if so whether it takes a key.
fn registers(name: &str) -> Option<bool> {
    let added = name
        .strip_prefix("Try")
        .unwrap_or(name)
        .strip_prefix("Add")?;
    let (keyed, lifetime) = added
        .strip_prefix("Keyed")
        .map_or((false, added), |lifetime| (true, lifetime));
    matches!(lifetime, "Singleton" | "Scoped" | "Transient").then_some(keyed)
}

fn simple_name(name: Node<'_>, source: &[u8]) -> Option<String> {
    match name.kind() {
        "identifier" => Some(text(name, source)),
        "generic_name" => named_child_nodes(name)
            .find(|part| part.kind() == "identifier")
            .map(|part| text(part, source)),
        _ => None,
    }
}

// constraint: an assignment in an object initializer names an accessible field or property of the object created,
// C# standard `expressions.md` 12.8.17.3
/// The object creation whose object initializer assigns the member `node` names, with `parent` the node's parent.
fn initialized_by<'t>(node: Node<'t>, parent: Node<'t>) -> Option<Node<'t>> {
    if parent.kind() != "assignment_expression" || parent.child_by_field_name("left") != Some(node)
    {
        return None;
    }
    let initializer = parent
        .parent()
        .filter(|initializer| initializer.kind() == "initializer_expression")?;
    initializer
        .parent()
        .filter(|creation| creation.kind() == "object_creation_expression")
}

fn starts_upper(name: &str) -> bool {
    name.starts_with(|first: char| first.is_uppercase())
}

fn argument_count(arguments: Option<Node<'_>>) -> u8 {
    arguments.map_or(0, |arguments| {
        u8::try_from(
            named_child_nodes(arguments)
                .filter(|argument| argument.kind() == "argument")
                .count(),
        )
        .unwrap_or(u8::MAX)
    })
}

/// The outermost node of the type that `node`, an identifier, is part of where it is written as a type, its generic
/// name, qualified name, nullable or array type, or `None` where it is written as an expression.
fn type_written_at(node: Node<'_>) -> Option<Node<'_>> {
    let mut top = node;
    while let Some(parent) = top.parent() {
        let part_of = match parent.kind() {
            "generic_name" => named_child_nodes(parent).next() == Some(top),
            "qualified_name" | "nullable_type" | "array_type" | "ref_type" | "scoped_type" => true,
            _ => false,
        };
        if !part_of {
            break;
        }
        top = parent;
    }
    let parent = top.parent()?;
    let in_field = |field| parent.child_by_field_name(field) == Some(top);
    let typed = in_field("type")
        || in_field("returns")
        || matches!(
            parent.kind(),
            "base_list" | "type_argument_list" | "type_parameter_constraint" | "typeof_expression"
        )
        || (parent.kind() == "as_expression" && in_field("right"));
    typed.then_some(top)
}

// constraint: an object creation records a call of the class it names, and a cast, a pattern and a declaration
// name the type they write
/// Whether the type written at `top` is one the extraction records as a use.
fn names_a_type_use(top: Node<'_>) -> bool {
    top.parent()
        .is_some_and(|parent| parent.kind() != "object_creation_expression")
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
        "postfix_unary_expression" | "prefix_unary_expression"
            if (0..parent.child_count())
                .filter_map(|at| parent.child(at))
                .any(|part| matches!(part.kind(), "++" | "--")) =>
        {
            Access::Update
        }
        _ => Access::Read,
    }
}

/// Whether the identifier `node` is the callee of a call, which the call records.
fn names_a_call(node: Node<'_>, parent: Node<'_>) -> bool {
    let callee = |at: Node<'_>| {
        at.parent().is_some_and(|call| {
            call.kind() == "invocation_expression"
                && call.child_by_field_name("function") == Some(at)
        })
    };
    match parent.kind() {
        "generic_name" => callee(parent) || named_access_name(parent),
        _ => callee(node),
    }
}

/// Whether `node` is the name a member access or a member binding writes after its `.`.
fn named_access_name(node: Node<'_>) -> bool {
    node.parent().is_some_and(|parent| {
        matches!(
            parent.kind(),
            "member_access_expression" | "member_binding_expression"
        ) && parent.child_by_field_name("name") == Some(node)
    })
}

/// Whether the identifier `node` is a name its parent declares, a label, a named argument, or a name a member access
/// or an attribute records itself, rather than an expression that reads one.
fn declares(node: Node<'_>, parent: Node<'_>) -> bool {
    if named_access_name(node) || parent.child_by_field_name("name") == Some(node) {
        return true;
    }
    match parent.kind() {
        "foreach_statement" => parent.child_by_field_name("left") == Some(node),
        "name_colon"
        | "name_equals"
        | "labeled_statement"
        | "goto_statement"
        | "type_parameter"
        | "type_parameter_constraints_clause"
        | "using_directive"
        | "extern_alias_directive"
        | "explicit_interface_specifier"
        | "single_variable_designation"
        | "parenthesized_variable_designation" => true,
        _ => false,
    }
}
