use kartta_lang::tree::{line, named_child_nodes, text};
use kartta_lang::{Access, CallRef, Receiver, UseRef};
use tree_sitter::Node;

use super::Walk;
use super::names::Spelled;
use crate::arguments;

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
            "conditional_access_expression" => self.conditional_access(node),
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
                (name, Some(self.spelled(object)))
            }
            "conditional_access_expression" => {
                let (Some(binding), Some(object)) = (
                    named_child_nodes(function).last(),
                    function.child_by_field_name("condition"),
                ) else {
                    return;
                };
                match binding.child_by_field_name("name") {
                    Some(name) if binding.kind() == "member_binding_expression" => {
                        (name, Some(self.spelled(object)))
                    }
                    _ => return,
                }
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
        let Some(name) = node
            .child_by_field_name("type")
            .and_then(|ty| self.type_written(ty))
        else {
            return;
        };
        let simple = self.names.type_named(&name);
        let simple = super::last_name(&simple).to_owned();
        let mut call = CallRef::new(self.site(), simple, None, line(node.start_position().row));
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
                && let Some(base) = previous.and_then(|ty| self.type_written(ty))
            {
                let callee = super::last_name(&self.names.type_named(&base)).to_owned();
                let mut call =
                    CallRef::new(self.site(), callee, None, line(part.start_position().row));
                call.arguments = argument_count(Some(part));
                self.raw.calls.push(call);
            }
            previous = Some(part);
        }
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
    fn conditional_access(&mut self, node: Node<'_>) {
        if node.parent().is_some_and(|call| {
            call.kind() == "invocation_expression"
                && call.child_by_field_name("function") == Some(node)
        }) {
            return;
        }
        let (Some(object), Some(binding)) = (
            node.child_by_field_name("condition"),
            named_child_nodes(node).last(),
        ) else {
            return;
        };
        let Some(member) = (binding.kind() == "member_binding_expression")
            .then(|| binding.child_by_field_name("name"))
            .flatten()
            .and_then(|name| simple_name(name, self.source))
        else {
            return;
        };
        let site = UseRef::new(
            self.site(),
            member,
            Receiver::Path(String::new()),
            line(binding.start_position().row),
        );
        self.push_use(site, access_of(node), Some(self.spelled(object)));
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
            let ty = match written {
                Some(_) => written.clone(),
                None => named_child_nodes(declarator).find_map(|value| self.expression_type(value)),
            };
            self.bind_local(node, name, ty);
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
    /// [`Self::type_written`] reads, else a predefined type's keyword, `string`, and `Array` for an array.
    pub(super) fn value_class(&self, node: Node<'_>) -> Option<String> {
        match node.kind() {
            "predefined_type" => Some(text(node, self.source)),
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
