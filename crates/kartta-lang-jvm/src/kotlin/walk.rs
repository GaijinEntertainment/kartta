use std::collections::HashMap;
use std::ops::Range;

use kartta_lang::tree::{
    Closures, child_nodes, line, named_child_nodes, preorder, text, uncommented,
};
use kartta_lang::{
    Accessor, CallRef, FILE_SCOPE, RawDirective, RawExtraction, Symbol, SymbolFlags, SymbolId,
    SymbolKind,
};
use tree_sitter::{Node, Tree};

use crate::arguments;
use crate::walk::deferred::{self, Pending, Spelled};
use crate::walk::names::Names;
use crate::walk::{
    BANNER, PACKAGE_IMPORT, PACKAGE_MEMBER_IMPORT, STATIC_IMPORT, STATIC_MEMBERS_IMPORT,
    TYPE_IMPORT,
};

mod body;

/// What the `tree` of `source` declares, calls and uses. `left_out` is where `source` names a type the tree leaves out,
/// in source order, each a use of the symbol around it.
pub(crate) fn raw_walk(
    tree: &Tree,
    source: &[u8],
    mut left_out: Vec<Range<usize>>,
) -> RawExtraction {
    left_out.reverse();
    let mut walk = Walk {
        source,
        flags: SymbolFlags::empty().with_generated(BANNER.opens(source)),
        types: Vec::new(),
        sites: Vec::new(),
        closures: Closures::default(),
        names: Names::default(),
        locals: HashMap::new(),
        scopes: Vec::new(),
        receivers: Vec::new(),
        type_parameters: Vec::new(),
        pending: Vec::new(),
        parents: Vec::new(),
        unseen_until: 0,
        accessors: Vec::new(),
        left_out,
        left_out_from: (0, 0),
        raw: RawExtraction::default(),
    };
    preorder(tree.root_node(), |node| walk.visit(node));
    walk.finish()
}

/// A class, an interface or an object whose body is open at the node the walk visits.
struct OpenType {
    id: SymbolId,
    start: usize,
    end: usize,
    qualified: String,
    name: String,
    /// The simple name of the class whose constructor its header calls.
    base: Option<String>,
}

/// A local whose scope is open: the byte its scope ends at, its name, and what the name was bound to before, which
/// the walk restores as it leaves the scope.
type Scope = (usize, String, Option<Option<String>>);

/// A receiver in scope: the byte its scope ends at, the label that names it, `None` for what a `this` without a label
/// names, and what it spells of its type.
type OpenReceiver = (usize, Option<String>, Spelled);

/// A type parameter in scope: the byte its scope ends at, its name, and its bound as [`Walk::declared`] reads it. One
/// with no name hides those before it.
type TypeParameter = (usize, String, String);

struct Walk<'s> {
    source: &'s [u8],
    flags: SymbolFlags,
    types: Vec<OpenType>,
    /// The symbols whose declaration is open at the node the walk visits, with the byte each ends at.
    sites: Vec<(Range<usize>, SymbolId)>,
    closures: Closures,
    names: Names,
    /// The locals and parameters in scope at the node the walk visits, with the type each is declared as where the
    /// walk can name it.
    locals: HashMap<String, Option<String>>,
    /// The locals whose scope is open, innermost last.
    scopes: Vec<Scope>,
    /// The receivers in scope at the node the walk visits, innermost last.
    receivers: Vec<OpenReceiver>,
    /// The type parameters of the declarations open at the node the walk visits, innermost last.
    type_parameters: Vec<TypeParameter>,
    pending: Vec<Pending>,
    /// The types each type declaration extends or implements, as written, which the walk names once it has seen the
    /// whole file.
    parents: Vec<(SymbolId, Vec<String>)>,
    /// The byte up to which a bare call may run on a value that no definition around it shows.
    unseen_until: usize,
    /// The bytes of each accessor's body of the property the walk is in, or last was in.
    accessors: Vec<(Range<usize>, Accessor)>,
    /// Where the source names a type the tree leaves out past the node the walk visits, the next one last.
    left_out: Vec<Range<usize>>,
    /// The byte and the row of the last such type the walk recorded.
    left_out_from: (usize, usize),
    raw: RawExtraction,
}

impl Walk<'_> {
    fn visit(&mut self, node: Node<'_>) -> bool {
        let start = node.start_byte();
        self.left_out_types(start);
        while self.types.last().is_some_and(|open| open.end <= start) {
            self.types.pop();
        }
        while self.sites.last().is_some_and(|(span, _)| span.end <= start) {
            self.sites.pop();
        }
        while self.scopes.last().is_some_and(|&(end, _, _)| end <= start) {
            if let Some((_, name, outer)) = self.scopes.pop() {
                match outer {
                    Some(outer) => self.locals.insert(name, outer),
                    None => self.locals.remove(&name),
                };
            }
        }
        while self.receivers.last().is_some_and(|&(end, ..)| end <= start) {
            self.receivers.pop();
        }
        while (self.type_parameters.last()).is_some_and(|&(end, ..)| end <= start) {
            self.type_parameters.pop();
        }

        let kind = node.kind();
        if !self.type_parameters.is_empty() && self.hides_type_parameters(node, kind) {
            self.type_parameters
                .push((node.end_byte(), String::new(), String::new()));
        }
        if matches!(
            kind,
            "class_declaration" | "function_declaration" | "property_declaration"
        ) {
            self.open_type_parameters(node);
        }
        if let Some(end) = self.unseen_receiver(node, kind) {
            self.unseen_until = self.unseen_until.max(end);
        }

        let goes_on = match kind {
            "package_header" => {
                self.raw.package = named_child_nodes(node)
                    .find(|part| matches!(part.kind(), "identifier" | "qualified_identifier"))
                    .map(|name| dotted(name, self.source));
                false
            }
            "import" => {
                self.import(node);
                false
            }
            "type_alias" => {
                self.type_alias(node);
                false
            }
            "class_declaration" | "object_declaration" => {
                self.type_declaration(node);
                true
            }
            "function_declaration" | "secondary_constructor" => {
                self.function(node);
                true
            }
            "property_declaration" => {
                self.property(node);
                true
            }
            "enum_entry" => {
                self.enum_entry(node);
                true
            }
            _ if self.sites.is_empty() => true,
            _ => self.body_in_closures(node, kind),
        };
        self.open_receivers(node, kind);
        goes_on
    }

    /// Visits `node` inside a symbol's declaration, and marks each call and each use it records that a closure inside
    /// that declaration holds, or a body of an accessor of the property it declares.
    fn body_in_closures(&mut self, node: Node<'_>, kind: &str) -> bool {
        let (calls, uses) = (self.raw.calls.len(), self.raw.uses.len());
        let goes_on = self.body(node);
        self.mark_place(node.start_byte(), calls, uses);
        if node.start_byte() < self.unseen_until {
            for call in &mut self.raw.calls[calls..] {
                call.on_an_unseen_value = true;
            }
        }
        if matches!(kind, "lambda_literal" | "anonymous_function") {
            self.closures.open(node);
        }
        goes_on
    }

    /// Marks each call from `calls` on and each use from `uses` on, all recorded at the byte `at`, with the closure
    /// inside its symbol's declaration and the accessor's body that hold it.
    fn mark_place(&mut self, at: usize, calls: usize, uses: usize) {
        if self.raw.calls.len() == calls && self.raw.uses.len() == uses {
            return;
        }
        let holder_start = self.sites.last().map_or(0, |(span, _)| span.start);
        if self.closures.hold(at, holder_start) {
            for call in &mut self.raw.calls[calls..] {
                call.in_closure = true;
            }
            for site in &mut self.raw.uses[uses..] {
                site.in_closure = true;
            }
        }
        if let Some(accessor) = self.accessor_at(at) {
            for call in &mut self.raw.calls[calls..] {
                call.accessor = Some(accessor);
            }
            for site in &mut self.raw.uses[uses..] {
                site.accessor = Some(accessor);
            }
        }
    }

    /// The accessor whose body holds the byte `at`, of the property the walk is in, or last was in.
    fn accessor_at(&self, at: usize) -> Option<Accessor> {
        (self.accessors.iter())
            .find(|(body, _)| body.contains(&at))
            .map(|&(_, accessor)| accessor)
    }

    // constraint: the implicit receivers of a bare call are those of the declarations around it, a function literal's,
    // an anonymous object's and a smart cast's among them, Kotlin specification overload-resolution.md:27-45; a smart
    // cast holds past the branch of its test where the other branch leaves, type-inference.md:201-210
    /// The byte up to which a bare call past the start of `node`, of the kind `kind`, may run on a value that no symbol
    /// around the call shows: the end of `node` where its code runs on a function literal's receiver, on an object that
    /// makes no symbol or on the value an extension local to a body extends, and the end of the symbol around it where
    /// `node` tests or casts `this`, which may then be of another type; `None` where it brings no such value.
    fn unseen_receiver(&self, node: Node<'_>, kind: &str) -> Option<usize> {
        let brings_one = match kind {
            "lambda_literal" | "anonymous_function" | "object_literal" => true,
            "companion_object" => {
                child_nodes(node).any(|part| part.kind() == "delegation_specifiers")
            }
            "class_declaration" | "object_declaration" => self.is_local(node),
            "function_declaration" | "property_declaration" => {
                extended_type(node, declared_name(node)?).is_some() && self.is_local(node)
            }
            "is_expression" | "as_expression" | "when_subject" => {
                let tested = named_child_nodes(node).next()?;
                return (self.sites.last())
                    .filter(|_| tested.kind() == "this_expression")
                    .map(|(span, _)| span.end);
            }
            _ => false,
        };
        brings_one.then(|| node.end_byte())
    }

    /// Whether the declaration `node` is local to a body, and makes no symbol.
    fn is_local(&self, node: Node<'_>) -> bool {
        !is_top_level(node) && self.owner_of(node).is_none()
    }

    fn finish(self) -> RawExtraction {
        deferred::finish(self.raw, &self.names, self.parents, self.pending)
    }

    /// The symbol whose declaration holds the node the walk visits.
    fn site(&self) -> SymbolId {
        self.sites.last().map_or(FILE_SCOPE, |&(_, id)| id)
    }

    /// The symbols of the types around the node the walk visits, innermost first.
    fn owners(&self) -> Vec<SymbolId> {
        self.types.iter().rev().map(|open| open.id).collect()
    }

    fn open_site(&mut self, node: Node<'_>, id: SymbolId) {
        self.sites.push((node.byte_range(), id));
        self.locals.clear();
        self.scopes.clear();
    }

    // constraint: an import names a package, a type or an object, or a member of a package or of an object, Kotlin
    // specification packages.md:32-34, which its path does not tell apart; by the naming convention a type's name
    // starts in upper case and a package's or a member's in lower case
    fn import(&mut self, node: Node<'_>) {
        let Some(name) = named_child_nodes(node)
            .find(|part| matches!(part.kind(), "identifier" | "qualified_identifier"))
        else {
            return;
        };
        let spec = dotted(name, self.source);
        let alias = child_nodes(node)
            .skip_while(|part| part.kind() != "as")
            .find(|part| part.kind() == "identifier")
            .map(|alias| identifier(alias, self.source));
        let (prefix, last) = spec.rsplit_once('.').unwrap_or(("", spec.as_str()));
        let form = match (
            child_nodes(node).any(|part| part.kind() == "*"),
            starts_upper(last),
        ) {
            (true, true) => STATIC_MEMBERS_IMPORT,
            (true, false) => PACKAGE_IMPORT,
            (false, true) => TYPE_IMPORT,
            (false, false) if starts_upper(prefix.rsplit('.').next().unwrap_or_default()) => {
                STATIC_IMPORT
            }
            (false, false) => PACKAGE_MEMBER_IMPORT,
        };
        match form {
            TYPE_IMPORT => self
                .names
                .import_as(alias.as_deref().unwrap_or(last), &spec),
            PACKAGE_IMPORT => self.names.import_on_demand(),
            STATIC_IMPORT if alias.is_none() => self.names.import_static(&spec),
            _ => {}
        }
        let mut directive = RawDirective::new(form, spec, line(node.start_position().row));
        directive.names.extend(alias);
        self.raw.directives.push(directive);
    }

    // constraint: a companion object's members are reached through the name of the class that declares it, Kotlin
    // specification declarations.md:69, so they are members of that class
    /// The type whose body declares `node` as a member, or `None` for a declaration inside a body of code, an object
    /// expression or an enum entry's body, which makes no symbol.
    fn owner_of(&self, node: Node<'_>) -> Option<&OpenType> {
        let mut body = node.parent()?;
        // constraint: the grammar parses a body that holds its member on the line of its brace, `{ fun f() {} }`, as an
        // error around a well formed member
        if body.kind() == "ERROR" {
            body = body.parent()?;
        }
        if !matches!(body.kind(), "class_body" | "enum_class_body") {
            return None;
        }
        let mut declaration = body.parent()?;
        if declaration.kind() == "companion_object" {
            declaration = declaration.parent()?.parent()?;
        }
        self.types
            .last()
            .filter(|open| open.start == declaration.start_byte())
    }

    /// The name `name` qualified by the file's package.
    fn in_package(&self, name: &str) -> String {
        self.raw
            .package
            .as_deref()
            .map_or_else(|| name.to_owned(), |package| format!("{package}.{name}"))
    }

    fn type_declaration(&mut self, node: Node<'_>) {
        if !is_top_level(node) && self.owner_of(node).is_none() {
            return;
        }
        let Some(name) = node
            .child_by_field_name("name")
            .map(|name| identifier(name, self.source))
        else {
            return;
        };
        let (qualified, owner) = self.types.last().map_or_else(
            || (self.in_package(&name), None),
            |outer| {
                (
                    format!("{}.{name}", outer.qualified),
                    Some(outer.name.clone()),
                )
            },
        );
        let mut symbol = self.symbol(node, &name, type_kind(node));
        symbol.qualified_name.clone_from(&qualified);
        symbol.owner = owner;
        symbol.exported = exported(node);
        symbol.signature = signature_before(node, body_of(node), self.source);
        if let Some(parameters) = child_nodes(node)
            .filter(|part| part.kind() == "primary_constructor")
            .flat_map(named_child_nodes)
            .find(|part| part.kind() == "class_parameters")
        {
            (symbol.fewest_arguments, symbol.most_arguments) = class_parameter_counts(parameters);
        }
        let id = self.raw.push_symbol(symbol);
        self.open_site(node, id);
        self.names.declare_type(&name, &qualified);
        let mut parents = Vec::new();
        let mut invocation = None;
        for specifier in child_nodes(node)
            .filter(|part| part.kind() == "delegation_specifiers")
            .flat_map(named_child_nodes)
        {
            parents.extend(type_written(specifier, self.source));
            invocation = invocation.or_else(|| {
                named_child_nodes(specifier).find(|part| part.kind() == "constructor_invocation")
            });
        }
        if !parents.is_empty() {
            self.parents.push((id, parents));
        }
        let base = invocation
            .and_then(|invocation| type_written(invocation, self.source))
            .map(|written| written.rsplit('.').next().unwrap_or(&written).to_owned());
        self.types.push(OpenType {
            id,
            start: node.start_byte(),
            end: node.end_byte(),
            qualified,
            name,
            base: base.clone(),
        });
        self.class_parameters(node);
        if let (Some(invocation), Some(base)) = (invocation, base) {
            self.base_constructor_call(invocation, base);
        }
    }

    // constraint: a supertype specifier that passes arguments calls the constructor of the class it names, Kotlin
    // specification declarations.md:177
    fn base_constructor_call(&mut self, invocation: Node<'_>, base: String) {
        let mut call = CallRef::new(
            self.site(),
            base,
            Some("super".to_owned()),
            line(invocation.start_position().row),
        );
        call.arguments = named_child_nodes(invocation)
            .filter(|part| part.kind() == "value_arguments")
            .flat_map(named_child_nodes)
            .filter(|argument| argument.kind() == "value_argument")
            .count()
            .try_into()
            .unwrap_or(u8::MAX);
        self.raw.calls.push(call);
    }

    // constraint: a parameter of a primary constructor written with `val` or `var` declares a property of the class,
    // Kotlin specification declarations.md:158
    fn class_parameters(&mut self, node: Node<'_>) {
        let Some(open) = self.types.last() else {
            return;
        };
        let (qualifier, owner) = (open.qualified.clone(), open.name.clone());
        let parameters = child_nodes(node)
            .filter(|part| part.kind() == "primary_constructor")
            .flat_map(named_child_nodes)
            .filter(|part| part.kind() == "class_parameters")
            .flat_map(named_child_nodes)
            .filter(|part| {
                part.kind() == "class_parameter"
                    && child_nodes(*part).any(|token| matches!(token.kind(), "val" | "var"))
            });
        for parameter in parameters {
            let Some(name) = named_child_nodes(parameter)
                .find(|part| part.kind() == "identifier")
                .map(|name| identifier(name, self.source))
            else {
                continue;
            };
            if let Some(written) = named_child_nodes(parameter).find_map(|part| self.declared(part))
            {
                self.names.declare_field(&qualifier, &name, &written);
            }
            let mut symbol = self.symbol(parameter, &name, SymbolKind::Field);
            symbol.qualified_name = format!("{qualifier}.{name}");
            symbol.owner = Some(owner.clone());
            symbol.exported = exported(parameter);
            symbol.signature = signature_before(parameter, None, self.source);
            self.raw.push_symbol(symbol);
        }
    }

    // constraint: a secondary constructor creates an instance of its class, Kotlin specification declarations.md:179,
    // so it is a method named as the class, as a Java constructor is
    fn function(&mut self, node: Node<'_>) {
        let constructor = node.kind() == "secondary_constructor";
        let owner = self
            .owner_of(node)
            .map(|owner| (owner.qualified.clone(), owner.name.clone()));
        let name = if constructor {
            owner.as_ref().map(|(_, name)| name.clone())
        } else {
            node.child_by_field_name("name")
                .map(|name| identifier(name, self.source))
        };
        let Some(name) = name else {
            return;
        };
        let (kind, qualified) = match &owner {
            Some((qualifier, _)) => (
                SymbolKind::Method,
                member_qualified_name(node, qualifier, &name, self.source),
            ),
            None if is_top_level(node) => (SymbolKind::Function, self.in_package(&name)),
            // constraint: a function a body declares is local to it, Kotlin specification declarations.md, so a call
            // of its name in that body calls no declaration of the name outside
            None => {
                if let Some(parent) = node.parent() {
                    self.bind_local(parent, name, None);
                }
                return;
            }
        };
        let mut symbol = self.symbol(node, &name, kind);
        symbol.qualified_name = qualified;
        symbol.owner = owner.map(|(_, owner)| owner);
        symbol.exported = exported(node);
        symbol.signature = signature_before(node, body_of(node), self.source);
        (symbol.fewest_arguments, symbol.most_arguments) = child_nodes(node)
            .find(|part| part.kind() == "function_value_parameters")
            .map_or((0, 0), parameter_counts);
        let id = self.raw.push_symbol(symbol);
        if let Some(name) = node.child_by_field_name("name") {
            self.extends(id, node, name);
        }
        self.open_site(node, id);
    }

    // constraint: a type nested in another sees no type parameter of it, while an inner class and a local one do,
    // Kotlin specification type-system.md:1093-1098 and `FirTypeResolveTransformer.kt`:510 of Kotlin 2.4.21
    /// Whether the code of `node`, of the kind `kind`, sees no type parameter of the declarations around it.
    fn hides_type_parameters(&self, node: Node<'_>, kind: &str) -> bool {
        match kind {
            "object_declaration" | "companion_object" => true,
            "class_declaration" => !has_modifier(node, "inner") && self.owner_of(node).is_some(),
            _ => false,
        }
    }

    // constraint: a type parameter with no bound written is bounded by `Any?`, Kotlin specification
    // type-system.md:346-349, and a bound may name any parameter of its declaration, a later one included,
    // `FirTypeResolveTransformer.kt`:312-316 of Kotlin 2.4.21
    fn open_type_parameters<'t>(&mut self, declaration: Node<'t>) {
        let list = |kind: &'static str| {
            child_nodes(declaration)
                .filter(move |part| part.kind() == kind)
                .flat_map(named_child_nodes)
        };
        let name_of = |part| {
            named_child_nodes(part)
                .find(|part| part.kind() == "identifier")
                .map(|name| identifier(name, self.source))
        };
        let parameters: Vec<_> = list("type_parameters")
            .filter_map(|parameter| Some((parameter, name_of(parameter)?)))
            .collect();
        let bound_in = |(parameter, name): &(Node<'t>, String)| {
            let constraints =
                list("type_constraints").filter(|&part| name_of(part).as_ref() == Some(name));
            std::iter::once(*parameter)
                .chain(constraints)
                .flat_map(named_child_nodes)
                .find(|&part| type_written(part, self.source).is_some())
        };
        let named_by = |bound| {
            let written = type_written(bound, self.source)?;
            parameters.iter().find(|(_, name)| *name == written)
        };
        for parameter in &parameters {
            let bound = std::iter::successors(Some(parameter), |&next| named_by(bound_in(next)?))
                .take(parameters.len())
                .last()
                .and_then(bound_in)
                .filter(|&bound| named_by(bound).is_none())
                .and_then(|bound| self.declared(bound))
                .unwrap_or_else(|| "Any".to_owned());
            self.type_parameters
                .push((declaration.end_byte(), parameter.1.clone(), bound));
        }
    }

    /// The upper bound of the type parameter `name` in scope at the node the walk visits, `Any` where none is written;
    /// `None` where none of that name is in scope.
    fn bound_of(&self, name: &str) -> Option<&str> {
        (self.type_parameters.iter().rev())
            .take_while(|(_, parameter, _)| !parameter.is_empty())
            .find(|(_, parameter, _)| parameter == name)
            .map(|(.., bound)| bound.as_str())
    }

    /// The type `node` writes without its type arguments, or for a type parameter in scope its bound without them.
    fn declared_class(&self, node: Node<'_>) -> Option<String> {
        let written = type_written(node, self.source)?;
        Some(self.class_of_the_bound(&written).unwrap_or(written))
    }

    fn class_of_the_bound(&self, parameter: &str) -> Option<String> {
        (self.bound_of(parameter)).map(|bound| bound[..arguments::start(bound)].to_owned())
    }

    // constraint: a value of a type parameter is of each of its upper bounds, Kotlin specification
    // type-system.md:326-349
    /// The type `node` writes, as [`type_written`] reads it, followed by the arguments [`arguments::written`] spells
    /// where it writes them, or for a type parameter in scope its bound.
    fn declared(&self, node: Node<'_>) -> Option<String> {
        let written = type_written(node, self.source)?;
        if let Some(bound) = self.bound_of(&written) {
            return Some(bound.to_owned());
        }
        Some(written + &arguments::written(node, self.source).unwrap_or_default())
    }

    /// Keeps the type that `node`, the declaration of the symbol `id` by the name `name`, extends as the symbol's
    /// parents, and after a type parameter its upper bound; the calls in a declaration that extends a function type,
    /// which no parent can name, may run on a value no symbol shows.
    fn extends(&mut self, id: SymbolId, node: Node<'_>, name: Node<'_>) {
        let Some(extended) = extended_type(node, name) else {
            return;
        };
        if let Some(written) = type_written(extended, self.source) {
            let bound = self.class_of_the_bound(&written);
            let parents = std::iter::once(written).chain(bound).collect();
            self.parents.push((id, parents));
        } else {
            self.unseen_until = self.unseen_until.max(node.end_byte());
        }
    }

    fn property(&mut self, node: Node<'_>) {
        if !is_top_level(node) && self.owner_of(node).is_none() {
            self.local_property(node);
            return;
        }
        let Some(declaration) =
            child_nodes(node).find(|part| part.kind() == "variable_declaration")
        else {
            return;
        };
        let Some(name) = named_child_nodes(declaration)
            .find(|part| part.kind() == "identifier")
            .map(|name| identifier(name, self.source))
        else {
            return;
        };
        let owner = self
            .owner_of(node)
            .map(|owner| (owner.qualified.clone(), owner.name.clone()));
        let (kind, qualified) = match &owner {
            Some((qualifier, _)) => (
                SymbolKind::Field,
                member_qualified_name(node, qualifier, &name, self.source),
            ),
            None if is_top_level(node) && has_modifier(node, "const") => {
                (SymbolKind::Constant, self.in_package(&name))
            }
            None if is_top_level(node) => (SymbolKind::Variable, self.in_package(&name)),
            None => return,
        };
        if let (Some((qualifier, _)), Some(written)) =
            (&owner, self.declared_type(node, declaration))
        {
            self.names.declare_field(qualifier, &name, &written);
            // constraint: the last pass reads a field's declared type under its qualified name's qualifier, the
            // companion's for a member of an interface's companion
            if let Some((own, _)) = qualified.rsplit_once('.')
                && own != qualifier
            {
                self.names.declare_field(own, &name, &written);
            }
        }
        let mut symbol = self.symbol(node, &name, kind);
        symbol.qualified_name = qualified;
        symbol.owner = owner.map(|(_, owner)| owner);
        symbol.exported = exported(node);
        symbol.signature = signature_through(node, declaration, self.source);
        if let Some(signature) = &mut symbol.signature {
            self.write_accessors(node, signature);
        }
        let id = self.raw.push_symbol(symbol);
        self.extends(id, node, declaration);
        self.open_site(node, id);
        self.accessors.clear();
        self.accessors.extend(accessor_bodies(node));
    }

    /// Writes after the head `signature` of the property `node` its accessors, each body cut to `{…}` or `= …`:
    /// ` get() = … private set`.
    fn write_accessors(&self, node: Node<'_>, signature: &mut String) {
        for accessor in
            named_child_nodes(node).filter(|part| matches!(part.kind(), "getter" | "setter"))
        {
            let mut parts = child_nodes(accessor);
            let Some(word) = parts.find(|part| matches!(part.kind(), "get" | "set")) else {
                continue;
            };
            let body = parts.find(|part| part.kind() == "function_body");
            let end = body.map_or_else(|| accessor.end_byte(), |body| body.start_byte());
            let modifiers = uncommented(
                accessor,
                accessor.start_byte()..word.start_byte(),
                self.source,
            );
            let parameters = uncommented(accessor, word.end_byte()..end, self.source);
            let cut = match body.and_then(|body| body.child(0)).map(|body| body.kind()) {
                Some("block") => " {…}",
                Some(_) => " = …",
                None => "",
            };
            for part in modifiers.split_whitespace().chain([word.kind()]) {
                signature.push(' ');
                signature.push_str(part);
            }
            signature.push_str(parameters.trim());
            signature.push_str(cut);
        }
    }

    fn enum_entry(&mut self, node: Node<'_>) {
        let Some(owner) = self.owner_of(node) else {
            return;
        };
        let Some(name) = named_child_nodes(node)
            .find(|part| part.kind() == "identifier")
            .map(|name| identifier(name, self.source))
        else {
            return;
        };
        let qualified = format!("{}.{name}", owner.qualified);
        let owner = owner.name.clone();
        let mut symbol = self.symbol(node, &name, SymbolKind::EnumVariant);
        symbol.qualified_name = qualified;
        symbol.owner = Some(owner);
        symbol.exported = true;
        let id = self.raw.push_symbol(symbol);
        self.open_site(node, id);
    }

    fn type_alias(&mut self, node: Node<'_>) {
        if !is_top_level(node) {
            return;
        }
        let Some(name) = node
            .child_by_field_name("type")
            .map(|name| identifier(name, self.source))
        else {
            return;
        };
        let mut symbol = self.symbol(node, &name, SymbolKind::TypeAlias);
        symbol.qualified_name = self.in_package(&name);
        symbol.exported = exported(node);
        symbol.signature = signature_before(node, None, self.source);
        symbol.value_types = named_child_nodes(node)
            .filter_map(|part| type_written(part, self.source))
            .collect();
        self.names.declare_type(&name, &symbol.qualified_name);
        self.raw.push_symbol(symbol);
    }

    fn symbol(&self, node: Node<'_>, name: &str, kind: SymbolKind) -> Symbol {
        let mut symbol = Symbol::new(
            name,
            kind,
            line(node.start_position().row),
            line(node.end_position().row),
        );
        symbol.flags = self.flags;
        symbol
    }
}

/// The bytes of each body `property` gives an accessor of its own.
fn accessor_bodies(property: Node<'_>) -> impl Iterator<Item = (Range<usize>, Accessor)> {
    named_child_nodes(property).filter_map(|part| {
        let accessor = match part.kind() {
            "getter" => Accessor::Getter,
            "setter" => Accessor::Setter,
            _ => return None,
        };
        let body = named_child_nodes(part).find(|inner| inner.kind() == "function_body")?;
        Some((body.byte_range(), accessor))
    })
}

// constraint: Kotlin brings into a class's scope the companion objects of its superclasses and never an interface's,
// Kotlin specification scoping.md:88-96 and overload-resolution.md:42-44, so a member of an interface's companion is
// qualified through the companion, the name a Kotlin import spells, and no implementer of the interface inherits it
/// The qualified name of the member `node`, named `name`, of the type qualified as `qualifier`: through the type, or
/// for a member of an interface's companion object through the companion, `fx.Channel.Factory.BUFFERED`, named
/// `Companion` where it is unnamed.
fn member_qualified_name(node: Node<'_>, qualifier: &str, name: &str, source: &[u8]) -> String {
    let Some(companion) = naming_companion(node) else {
        return format!("{qualifier}.{name}");
    };
    companion.child_by_field_name("name").map_or_else(
        || format!("{qualifier}.Companion.{name}"),
        |companion| format!("{qualifier}.{}.{name}", identifier(companion, source)),
    )
}

/// The companion object whose body declares `node` where it is an interface's or `node` is an extension function, or
/// `None` where no such body does.
fn naming_companion(node: Node<'_>) -> Option<Node<'_>> {
    let mut body = node.parent()?;
    if body.kind() == "ERROR" {
        body = body.parent()?;
    }
    let companion = body
        .parent()
        .filter(|companion| companion.kind() == "companion_object")?;
    let declaration = companion.parent()?.parent()?;
    let is_an_extension = || {
        node.kind() == "function_declaration"
            && declared_name(node).is_some_and(|name| extended_type(node, name).is_some())
    };
    (type_kind(declaration) == SymbolKind::Interface || is_an_extension()).then_some(companion)
}

fn is_top_level(node: Node<'_>) -> bool {
    node.parent()
        .is_some_and(|parent| parent.kind() == "source_file")
}

fn starts_upper(name: &str) -> bool {
    name.starts_with(|first: char| first.is_uppercase())
}

fn type_kind(node: Node<'_>) -> SymbolKind {
    if node.kind() == "object_declaration" {
        SymbolKind::Class
    } else if child_nodes(node).any(|part| part.kind() == "interface")
        || has_modifier(node, "annotation")
    {
        SymbolKind::Interface
    } else if has_modifier(node, "enum") {
        SymbolKind::Enum
    } else {
        SymbolKind::Class
    }
}

// constraint: a function declared with a receiver type before its name is an extension of that type, Kotlin
// specification declarations.md:1130-1131
/// The type that `node`, a declaration of the name `name`, is an extension of, or `None` for a declaration of no
/// receiver type.
fn extended_type<'t>(node: Node<'t>, name: Node<'_>) -> Option<Node<'t>> {
    child_nodes(node)
        .take_while(|part| part.id() != name.id())
        .find(|part| part.kind().ends_with("_type"))
}

/// What names the declaration `node` of a function or a property.
fn declared_name(node: Node<'_>) -> Option<Node<'_>> {
    node.child_by_field_name("name")
        .or_else(|| child_nodes(node).find(|part| part.kind() == "variable_declaration"))
}

/// The body of a class, an object or a function, which its signature stops before.
fn body_of(node: Node<'_>) -> Option<Node<'_>> {
    child_nodes(node).find(|part| {
        matches!(
            part.kind(),
            "class_body" | "enum_class_body" | "function_body" | "block"
        )
    })
}

// constraint: a declaration is public by default, and one marked `private` or `internal` is visible only in its scope,
// file or module, Kotlin specification declarations.md:1923, 1928 and 1954
fn exported(node: Node<'_>) -> bool {
    !has_modifier(node, "private") && !has_modifier(node, "internal")
}

/// Whether the modifiers of the declaration `node` hold the keyword `keyword`.
fn has_modifier(node: Node<'_>, keyword: &str) -> bool {
    child_nodes(node)
        .find(|part| part.kind() == "modifiers")
        .is_some_and(|modifiers| {
            named_child_nodes(modifiers)
                .any(|modifier| child_nodes(modifier).any(|token| token.kind() == keyword))
        })
}

/// The declaration's text before `body`, or the whole of it without one, its comments dropped.
fn signature_before(node: Node<'_>, body: Option<Node<'_>>, source: &[u8]) -> Option<String> {
    let end = body.map_or_else(|| node.end_byte(), |body| body.start_byte());
    let text = uncommented(node, node.start_byte()..end, source);
    let text = text.trim_end();
    (!text.is_empty()).then(|| text.to_owned())
}

/// The declaration's text through `last`, its comments dropped: a property's up to its type.
fn signature_through(node: Node<'_>, last: Node<'_>, source: &[u8]) -> Option<String> {
    let text = uncommented(node, node.start_byte()..last.end_byte(), source);
    let text = text.trim_end();
    (!text.is_empty()).then(|| text.to_owned())
}

// constraint: a parameter with a default value may be left out of a call, and a `vararg` parameter takes any number of
// arguments, Kotlin specification declarations.md:993 and 1096
/// The fewest and the most arguments a call passes the parameters `parameters` declare.
fn parameter_counts(parameters: Node<'_>) -> (u8, u8) {
    let (mut required, mut all, mut variable, mut vararg) = (0_u8, 0_u8, false, false);
    for part in child_nodes(parameters) {
        match part.kind() {
            "parameter_modifiers" => {
                vararg = child_nodes(part)
                    .flat_map(child_nodes)
                    .any(|token| token.kind() == "vararg");
            }
            "parameter" if vararg => {
                variable = true;
                vararg = false;
            }
            "parameter" => {
                required = required.saturating_add(1);
                all = all.saturating_add(1);
            }
            "=" => required = required.saturating_sub(1),
            _ => {}
        }
    }
    (required, if variable { u8::MAX } else { all })
}

// constraint: a primary constructor's parameters take variable arguments and default values as a function's do, Kotlin
// specification declarations.md:188
/// The fewest and the most arguments a primary constructor's parameters take, as [`parameter_counts`] reads a
/// function's.
fn class_parameter_counts(parameters: Node<'_>) -> (u8, u8) {
    let (mut required, mut all, mut variable) = (0_u8, 0_u8, false);
    for parameter in named_child_nodes(parameters).filter(|part| part.kind() == "class_parameter") {
        if child_nodes(parameter)
            .filter(|part| part.kind() == "modifiers")
            .flat_map(child_nodes)
            .flat_map(child_nodes)
            .any(|token| token.kind() == "vararg")
        {
            variable = true;
            continue;
        }
        all = all.saturating_add(1);
        if !child_nodes(parameter).any(|part| part.kind() == "=") {
            required = required.saturating_add(1);
        }
    }
    (required, if variable { u8::MAX } else { all })
}

/// The type `node` writes, without its type arguments and its `?`, `fx.model.User` for `fx.model.User<T>?`, or `None`
/// for a function type; a supertype specifier's type, whether or not it calls a constructor.
pub(super) fn type_written(node: Node<'_>, source: &[u8]) -> Option<String> {
    match node.kind() {
        "user_type" => {
            let parts: Vec<String> = named_child_nodes(node)
                .filter(|part| part.kind() == "identifier")
                .map(|part| identifier(part, source))
                .collect();
            (!parts.is_empty()).then(|| parts.join("."))
        }
        "nullable_type"
        | "non_nullable_type"
        | "parenthesized_type"
        | "delegation_specifier"
        | "constructor_invocation"
        | "explicit_delegation" => named_child_nodes(node)
            .next()
            .and_then(|inner| type_written(inner, source)),
        _ => None,
    }
}

// constraint: a name written between backticks is the name the backticks hold, Kotlin specification syntax.md
/// The identifier `node` names, without the backticks that may quote it.
pub(super) fn identifier(node: Node<'_>, source: &[u8]) -> String {
    let written = text(node, source);
    if let Some(inner) = written
        .strip_prefix('`')
        .and_then(|inner| inner.strip_suffix('`'))
    {
        return inner.to_owned();
    }
    written
}

/// The dotted name a package header or an import writes, its identifiers joined by `.`.
pub(super) fn dotted(node: Node<'_>, source: &[u8]) -> String {
    if node.kind() == "identifier" {
        return identifier(node, source);
    }
    named_child_nodes(node)
        .filter(|part| part.kind() == "identifier")
        .map(|part| identifier(part, source))
        .collect::<Vec<_>>()
        .join(".")
}
