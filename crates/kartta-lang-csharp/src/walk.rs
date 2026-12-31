use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::ops::Range;

use kartta_lang::tree::{
    Closures, child_nodes, line, named_child_nodes, preorder, text, uncommented,
};
use kartta_lang::{
    Accessor, Banner, FILE_SCOPE, RawDirective, RawExtraction, Symbol, SymbolFlags, SymbolId,
    SymbolKind,
};
use tree_sitter::{Node, Tree};

use crate::arguments;
use crate::overrides::is_name_char;
use crate::walk::names::{Alias, Names, Pending};
use crate::walk::passed::{PendingArguments, Stated};

mod body;
pub(crate) mod names;
mod passed;

/// `using a.b;`, its specifier the namespace's name and its one name the namespace whose declaration holds it, where
/// one does.
pub(crate) const NAMESPACE_USING: u32 = 0;
/// `using static a.b.C;`, its specifier the type's name as written and its names, where the declaration of a namespace
/// holds it, that namespace and the type's qualified name.
pub(crate) const STATIC_USING: u32 = 1;
/// `using X = a.b.C;`, its specifier the name it aliases and its one name the alias.
pub(crate) const ALIAS_USING: u32 = 2;

pub(crate) const BANNER: Banner = Banner::new().with_lines(&["//"]).with_block("/*", "*/");

/// What the walk extracts from the tree of `source`, every symbol marked generated where `generated` holds.
pub(crate) fn raw_walk(tree: &Tree, source: &[u8], generated: bool) -> RawExtraction {
    let mut walk = Walk {
        source,
        flags: SymbolFlags::empty().with_generated(generated),
        namespaces: Vec::new(),
        types: Vec::new(),
        sites: Vec::new(),
        closures: Closures::default(),
        names: Names::default(),
        locals: HashMap::new(),
        variables: Vec::new(),
        scopes: Vec::new(),
        narrowed: Vec::new(),
        chained: HashSet::new(),
        pending: Vec::new(),
        pending_arguments: Vec::new(),
        declarators: Vec::new(),
        parents: Vec::new(),
        raw: RawExtraction::default(),
        initializer: 0..0,
        accessors: Vec::new(),
    };
    preorder(tree.root_node(), |node| walk.visit(node));
    passed::finish(&mut walk.raw, &walk.names, source, walk.pending_arguments);
    names::finish(walk.raw, &walk.names, walk.parents, walk.pending)
}

/// A namespace whose declaration is open at the node the walk visits: the byte it ends at and its name from the root.
/// A file-scoped namespace ends with the file.
type OpenNamespace = (usize, String);

/// A type declaration whose body is open at the node the walk visits.
struct OpenType<'s, 't> {
    id: SymbolId,
    start: usize,
    end: usize,
    qualified: String,
    name: String,
    /// The type of its `this`, as [`arguments::whole`] writes it.
    this: String,
    /// The names of which its body declares several methods.
    overloaded: HashSet<&'s [u8]>,
    /// The simple name of the class it derives from, the first type its base list names.
    base: Option<String>,
    members_public: bool,
    /// Its primary constructor's parameters, each with the type it declares where the walk can name it.
    parameters: Vec<(String, Local<'t>)>,
    /// Whether it is a record, whose primary constructor's parameters are its properties too.
    record: bool,
}

/// A local, a parameter or a member the walk knows the type of.
#[derive(Clone, Default)]
struct Local<'t> {
    /// The class a value of it is of, as a receiver names it, where the walk can name it.
    class: Option<String>,
    stated: Stated<'t>,
}

/// A local whose scope is open: the byte its scope ends at, its name, and what the name was bound to before, which
/// the walk restores as it leaves the scope.
type Scope<'t> = (usize, String, Option<Local<'t>>);

/// A simple name a type test narrows, or a local that writes its type and is set to `this` narrows for its calls: the
/// bytes it holds over, the name, the type it narrows the name to, and the count of scopes open at the test or the
/// declaration, past which a local of the name shadows it.
type Narrowed = (Range<usize>, String, String, usize);

struct Walk<'s, 't> {
    source: &'s [u8],
    flags: SymbolFlags,
    namespaces: Vec<OpenNamespace>,
    types: Vec<OpenType<'s, 't>>,
    /// The symbols whose declaration is open at the node the walk visits, with the byte each ends at.
    sites: Vec<(Range<usize>, SymbolId)>,
    closures: Closures,
    names: Names<'t>,
    /// The locals and parameters in scope at the node the walk visits, with the type each is declared as where the
    /// walk can name it.
    locals: HashMap<String, Local<'t>>,
    /// The type parameters in scope at the node the walk visits, by the byte the scope of each ends at.
    variables: Vec<(usize, String)>,
    /// The locals whose scope is open, innermost last.
    scopes: Vec<Scope<'t>>,
    /// The simple names a type test or a local's `this` initializer narrows for calls, innermost last.
    narrowed: Vec<Narrowed>,
    /// The `&&` expressions inside a chain whose type tests the walk read at the chain's head, by their node ids, until
    /// the walk reaches each.
    chained: HashSet<usize>,
    pending: Vec<Pending>,
    pending_arguments: Vec<PendingArguments>,
    /// The fields of the field declaration the walk is in whose declarators it has not reached yet, by the byte each
    /// declarator starts at.
    declarators: Vec<(usize, SymbolId)>,
    /// The types each type declaration derives from, as written, which the walk names once it has seen the whole
    /// file.
    parents: Vec<(SymbolId, Vec<String>)>,
    raw: RawExtraction,
    /// The bytes of the member initializer the walk is in, or last was in.
    initializer: Range<usize>,
    /// The bytes of each accessor's body of the property the walk is in, or last was in.
    accessors: Vec<(Range<usize>, Accessor)>,
}

impl<'s, 't> Walk<'s, 't> {
    fn visit(&mut self, node: Node<'t>) -> bool {
        let start = node.start_byte();
        while self.types.last().is_some_and(|open| open.end <= start) {
            self.types.pop();
        }
        while self.variables.last().is_some_and(|&(end, _)| end <= start) {
            self.variables.pop();
        }
        while self.namespaces.last().is_some_and(|&(end, _)| end <= start) {
            self.namespaces.pop();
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
        while self
            .narrowed
            .last()
            .is_some_and(|(over, ..)| over.end <= start)
        {
            self.narrowed.pop();
        }

        match node.kind() {
            "using_directive" => {
                self.using(node);
                false
            }
            "namespace_declaration" | "file_scoped_namespace_declaration" => {
                self.namespace(node);
                true
            }
            "class_declaration"
            | "struct_declaration"
            | "interface_declaration"
            | "enum_declaration"
            | "record_declaration"
            | "delegate_declaration" => {
                self.type_declaration(node);
                true
            }
            "method_declaration"
            | "constructor_declaration"
            | "destructor_declaration"
            | "operator_declaration"
            | "conversion_operator_declaration"
            | "indexer_declaration" => {
                self.method(node);
                true
            }
            "property_declaration" | "event_declaration" => {
                self.property(node);
                true
            }
            "field_declaration" | "event_field_declaration" => {
                self.fields(node);
                true
            }
            "enum_member_declaration" => {
                self.enum_member(node);
                true
            }
            "variable_declarator" => {
                self.declarator(node);
                true
            }
            _ if self.sites.is_empty() => true,
            _ => self.body_in_closures(node),
        }
    }

    /// Visits `node` inside a symbol's declaration, and marks each call and each use it records that a closure inside
    /// that declaration holds, or a body of an accessor of the property it declares.
    fn body_in_closures(&mut self, node: Node<'t>) -> bool {
        let (calls, uses) = (self.raw.calls.len(), self.raw.uses.len());
        let goes_on = self.body(node);
        let holder_start = self.sites.last().map_or(0, |(span, _)| span.start);
        let recorded = self.raw.calls.len() > calls || self.raw.uses.len() > uses;
        if recorded && self.closures.hold(node.start_byte(), holder_start) {
            for call in &mut self.raw.calls[calls..] {
                call.in_closure = true;
            }
            for site in &mut self.raw.uses[uses..] {
                site.in_closure = true;
            }
        }
        if recorded && let Some(accessor) = self.accessor_at(node.start_byte()) {
            for call in &mut self.raw.calls[calls..] {
                call.accessor = Some(accessor);
            }
            for site in &mut self.raw.uses[uses..] {
                site.accessor = Some(accessor);
            }
        }
        if matches!(
            node.kind(),
            "lambda_expression" | "anonymous_method_expression" | "local_function_statement"
        ) {
            self.closures.open(node);
        }
        goes_on
    }

    /// The accessor whose body holds the byte `at`, of the property the walk is in, or last was in.
    fn accessor_at(&self, at: usize) -> Option<Accessor> {
        (self.accessors.iter())
            .find(|(body, _)| body.contains(&at))
            .map(|&(_, accessor)| accessor)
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

    /// Opens the site of the field a field declaration's `declarator` declares, so its initializer's calls are the
    /// field's.
    fn declarator(&mut self, declarator: Node<'_>) {
        let start = declarator.start_byte();
        if let Some(at) = self.declarators.iter().position(|&(at, _)| at == start) {
            let (_, id) = self.declarators.swap_remove(at);
            self.sites.push((declarator.byte_range(), id));
            self.initializer = declarator.byte_range();
        }
    }

    // constraint: a file-scoped namespace holds every declaration after it to the end of its file, and a namespace's
    // members are those of every declaration of its name, C# standard `namespaces.md`:156-169 and
    // `basic-concepts.md`:156
    fn namespace(&mut self, node: Node<'_>) {
        let Some(name) = node
            .child_by_field_name("name")
            .map(|name| name_text(name, self.source))
        else {
            return;
        };
        let qualified = match self.namespaces.last() {
            Some((_, outer)) => format!("{outer}.{name}"),
            None => name,
        };
        if self.raw.package.is_none() {
            self.raw.package = Some(qualified.clone());
        }
        let end = match node.kind() {
            "file_scoped_namespace_declaration" => self.source.len(),
            _ => node.end_byte(),
        };
        self.namespaces.push((end, qualified));
    }

    fn using(&mut self, node: Node<'_>) {
        let alias = node.child_by_field_name("name");
        let Some(target) = named_child_nodes(node).rfind(|part| Some(*part) != alias) else {
            return;
        };
        let mut spec = name_text(target, self.source);
        spec.retain(|c| !c.is_whitespace());
        let (form, names) = if let Some(alias) = alias {
            let alias = name_text(alias, self.source);
            let written = Alias {
                target: spec.clone(),
                class: self.value_type(target).unwrap_or_else(|| spec.clone()),
                ty: arguments::whole(target, self.source, &self.names, &|_| false),
            };
            self.names.alias(alias.clone(), written);
            (ALIAS_USING, vec![alias])
        } else {
            let is_static = child_nodes(node).any(|part| part.kind() == "static");
            let form = if is_static {
                STATIC_USING
            } else {
                NAMESPACE_USING
            };
            let holder = self.namespaces.last().map(|(_, holder)| holder.clone());
            let imported = holder.as_ref().filter(|_| is_static);
            let imported = imported.and_then(|_| self.type_written(target));
            (form, holder.into_iter().chain(imported).collect())
        };
        let mut directive = RawDirective::new(form, spec, line(node.start_position().row));
        directive.names = names;
        self.raw.directives.push(directive);
    }

    /// The type whose body declares `node` as a member, or `None` for a declaration inside a body of code, which
    /// makes no symbol.
    fn owner_of(&self, node: Node<'_>) -> Option<&OpenType<'s, 't>> {
        let body = node.parent()?;
        if !matches!(
            body.kind(),
            "declaration_list" | "enum_member_declaration_list"
        ) {
            return None;
        }
        let declaration = body.parent()?;
        self.types
            .last()
            .filter(|open| open.start == declaration.start_byte())
    }

    /// Whether `node` is declared in a namespace or at the top of its file, outside every type.
    fn in_namespace(node: Node<'_>) -> bool {
        node.parent().is_some_and(|parent| match parent.kind() {
            "compilation_unit" | "file_scoped_namespace_declaration" => true,
            "declaration_list" => parent
                .parent()
                .is_some_and(|outer| outer.kind() == "namespace_declaration"),
            _ => false,
        })
    }

    fn type_declaration(&mut self, node: Node<'t>) {
        let top_level = Self::in_namespace(node);
        if !top_level && self.owner_of(node).is_none() {
            return;
        }
        let Some(name) = node.child_by_field_name("name").map(|name| {
            let parameters =
                named_child_nodes(node).find(|part| part.kind() == "type_parameter_list");
            with_arity(name_text(name, self.source), parameters)
        }) else {
            return;
        };
        let kind = match node.kind() {
            "interface_declaration" => SymbolKind::Interface,
            "enum_declaration" => SymbolKind::Enum,
            "struct_declaration" => SymbolKind::Struct,
            "record_declaration" if child_nodes(node).any(|part| part.kind() == "struct") => {
                SymbolKind::Struct
            }
            _ => SymbolKind::Class,
        };
        let outer = self.types.last().filter(|_| !top_level);
        let (qualified, exported) = match outer {
            Some(outer) => (
                format!("{}.{name}", outer.qualified),
                member_exported(node, outer),
            ),
            None => (
                self.namespaces.last().map_or_else(
                    || name.clone(),
                    |(_, namespace)| format!("{namespace}.{name}"),
                ),
                has_modifier(node, "public"),
            ),
        };
        let owner = outer.map(|outer| outer.name.clone());
        let mut symbol = self.symbol(node, &name, kind);
        symbol.qualified_name.clone_from(&qualified);
        symbol.owner = owner;
        symbol.exported = exported;
        symbol.signature = self.signature(node);
        let parameters = named_child_nodes(node).find(|part| part.kind() == "parameter_list");
        // constraint: a type declared with a parameter list has a primary constructor of those parameters, C# standard
        // `classes.md`:6054 and, for a record, :7153, where a delegate's are those of its invocation
        if node.kind() != "delegate_declaration"
            && let Some(parameters) = parameters
        {
            (symbol.fewest_arguments, symbol.most_arguments) = parameter_counts(parameters, false);
        }
        let id = self.raw.push_symbol(symbol);
        self.open_site(node, id);
        let around = self.variables.len();
        self.open_variables(node);

        if node.kind() == "delegate_declaration" {
            return;
        }
        let parents: Vec<String> = named_child_nodes(node)
            .filter(|part| part.kind() == "base_list")
            .flat_map(named_child_nodes)
            .filter_map(|ty| self.type_written(ty))
            .collect();
        let base = (kind == SymbolKind::Class)
            .then(|| parents.first())
            .flatten()
            .map(|written| last_name(written).to_owned());
        if !parents.is_empty() {
            self.parents.push((id, parents));
        }
        let this = constructed_by_itself(&name, &self.variables[around..]);
        self.types.push(OpenType {
            id,
            start: node.start_byte(),
            end: node.end_byte(),
            qualified,
            name,
            this,
            overloaded: overloaded_names(node, parameters.is_some(), self.source),
            base,
            members_public: kind == SymbolKind::Interface,
            parameters: Vec::new(),
            record: node.kind() == "record_declaration",
        });
        self.primary_parameters(node, parameters);
    }

    // constraint: a constructor is named as its class, and a finalizer as its class after a `~`, C# standard
    // `classes.md` 15.11 and 15.13; an operator is named by the operator it declares, an indexer `this`
    fn method(&mut self, node: Node<'t>) {
        let Some(owner) = self.owner_of(node) else {
            return;
        };
        let name = match node.kind() {
            "constructor_declaration" => owner.name.clone(),
            "destructor_declaration" => format!("~{}", owner.name),
            "indexer_declaration" => "this".to_owned(),
            "operator_declaration" => match node.child_by_field_name("operator") {
                Some(operator) => format!("operator {}", text(operator, self.source)),
                None => return,
            },
            "conversion_operator_declaration" => match node.child_by_field_name("type") {
                Some(ty) => format!("operator {}", name_text(ty, self.source)),
                None => return,
            },
            _ => match node.child_by_field_name("name") {
                Some(name) => name_text(name, self.source),
                None => return,
            },
        };
        let qualified = format!("{}.{name}", owner.qualified);
        let owner_name = owner.name.clone();
        let exported = member_exported(node, owner);
        let mut symbol = self.symbol(node, &name, SymbolKind::Method);
        symbol.qualified_name = qualified;
        symbol.owner = Some(owner_name);
        symbol.exported = exported;
        symbol.signature = self.signature(node);
        let parameters = node.child_by_field_name("parameters");
        let this_type = parameters.and_then(|parameters| extended_type(parameters, self.source));
        (symbol.fewest_arguments, symbol.most_arguments) = parameters
            .map_or((0, 0), |parameters| {
                parameter_counts(parameters, this_type.is_some())
            });
        let extended = this_type.and_then(|ty| self.extended_class(node, ty));
        self.open_variables(node);
        if let Some(parameters) =
            parameters.filter(|_| is_overloadable(node) && self.is_overloaded(node))
        {
            symbol.parameter_types = Some(self.parameter_types(node, parameters));
        }
        let id = self.raw.push_symbol(symbol);
        if let Some(extended) = extended {
            self.parents.push((id, vec![extended]));
        }
        self.open_site(node, id);
    }

    // constraint: a call infers the type a type parameter of a generic method takes, and every type converts to
    // `object`, C# standard `expressions.md` 12.6.3 and `conversions.md` 10.2.8 and 10.2.9, so a type parameter no
    // constraint clause names takes any value
    /// The class a value converts to that the extension method `method` takes for its `this` parameter of the type
    /// `ty`: its [`Self::value_class`], or `Object` for a type parameter of `method` that no constraint clause of
    /// `method` names.
    fn extended_class(&self, method: Node<'_>, ty: Node<'_>) -> Option<String> {
        let bare = match ty.kind() {
            "nullable_type" => ty.child_by_field_name("type")?,
            _ => ty,
        };
        let name = name_text(bare, self.source);
        let names_it = |node: Node<'_>| name_text(node, self.source) == name;
        let unconstrained = bare.kind() == "identifier"
            && (method.child_by_field_name("type_parameters")).is_some_and(|list| {
                named_child_nodes(list)
                    .filter_map(|parameter| parameter.child_by_field_name("name"))
                    .any(names_it)
            })
            && !named_child_nodes(method)
                .filter(|part| part.kind() == "type_parameter_constraints_clause")
                .any(|clause| named_child_nodes(clause).next().is_some_and(names_it));
        if unconstrained {
            Some("Object".to_owned())
        } else {
            self.value_class(ty)
        }
    }

    fn property(&mut self, node: Node<'t>) {
        let Some(owner) = self.owner_of(node) else {
            return;
        };
        let Some(name) = node
            .child_by_field_name("name")
            .map(|name| name_text(name, self.source))
        else {
            return;
        };
        let (type_name, owner_name) = (owner.qualified.clone(), owner.name.clone());
        let exported = member_exported(node, owner);
        if let Some(ty) = node.child_by_field_name("type")
            && let Some(written) = self.value_type(ty)
        {
            (self.names).declare_field(&type_name, &name, (&written, ty));
        }
        let mut symbol = self.symbol(node, &name, SymbolKind::Field);
        symbol.qualified_name = format!("{type_name}.{name}");
        symbol.owner = Some(owner_name);
        symbol.exported = exported;
        symbol.signature = self.signature(node);
        if let Some(signature) = &mut symbol.signature {
            self.write_accessors(node, signature);
        }
        let id = self.raw.push_symbol(symbol);
        self.open_site(node, id);
        if let Some(value) = node
            .child_by_field_name("value")
            .filter(|value| value.kind() != "arrow_expression_clause")
        {
            self.initializer = value.byte_range();
        }
        self.accessors.clear();
        self.accessors.extend(accessor_bodies(node));
    }

    // constraint: an initializer of a field, a property or an event reads a primary constructor's parameter ahead of a
    // member of its name, C# standard `classes.md`:6114; outside a record the parameter is no member, so a read of its
    // name there records no use
    /// The type the primary constructor of the innermost type declares its parameter `name` as, where the byte `at` is
    /// in a member initializer of that type and the type's constructor declares one.
    fn initializer_parameter(&self, at: usize, name: &str) -> Option<&Local<'t>> {
        if !self.initializer.contains(&at) {
            return None;
        }
        let open = self.types.last()?;
        open.parameters
            .iter()
            .find_map(|(parameter, written)| (parameter == name).then_some(written))
    }

    fn fields(&mut self, node: Node<'t>) {
        let Some(owner) = self.owner_of(node) else {
            return;
        };
        let Some(declaration) =
            named_child_nodes(node).find(|part| part.kind() == "variable_declaration")
        else {
            return;
        };
        let (qualifier, owner_name) = (owner.qualified.clone(), owner.name.clone());
        let exported = member_exported(node, owner);
        let declared = declaration
            .child_by_field_name("type")
            .map(|ty| uncommented(node, node.start_byte()..ty.end_byte(), self.source));
        let declared = declared.as_deref().unwrap_or_default();
        let written = declaration
            .child_by_field_name("type")
            .and_then(|ty| Some((self.value_type(ty)?, ty)));
        for declarator in
            named_child_nodes(declaration).filter(|part| part.kind() == "variable_declarator")
        {
            let Some(name_node) = declarator.child_by_field_name("name") else {
                continue;
            };
            let name = name_text(name_node, self.source);
            let mut symbol = self.symbol(node, &name, SymbolKind::Field);
            symbol.qualified_name = format!("{qualifier}.{name}");
            symbol.owner = Some(owner_name.clone());
            symbol.exported = exported;
            let as_written = String::from_utf8_lossy(&self.source[name_node.byte_range()]);
            symbol.signature = Some(format!("{declared} {as_written}"));
            if let Some((written, ty)) = &written {
                (self.names).declare_field(&qualifier, &name, (written, *ty));
            }
            let id = self.raw.push_symbol(symbol);
            if self.declarators.is_empty() {
                self.open_site(node, id);
            }
            self.declarators.push((declarator.start_byte(), id));
        }
    }

    fn enum_member(&mut self, node: Node<'_>) {
        let Some(owner) = self.owner_of(node) else {
            return;
        };
        let Some(name) = node
            .child_by_field_name("name")
            .map(|name| name_text(name, self.source))
        else {
            return;
        };
        let qualified = format!("{}.{name}", owner.qualified);
        let owner_name = owner.name.clone();
        let mut symbol = self.symbol(node, &name, SymbolKind::EnumVariant);
        symbol.qualified_name = qualified;
        symbol.owner = Some(owner_name);
        symbol.exported = true;
        let id = self.raw.push_symbol(symbol);
        self.open_site(node, id);
    }

    /// Whether the innermost open type declares several methods, or several constructors, of the name `node` declares.
    fn is_overloaded(&self, node: Node<'_>) -> bool {
        (node.child_by_field_name("name")).is_some_and(|name| {
            (self.types.last())
                .is_some_and(|owner| owner.overloaded.contains(&self.source[name.byte_range()]))
        })
    }

    // constraint: a primary constructor's parameters are in scope throughout its type's body, where the type's members
    // shadow them, C# standard `classes.md`:6106-6114, so a member reads one through the type it declares as it reads
    // a field, and a member of its name declared after it takes its place; a record's positional parameters are its
    // public properties too, Roslyn `SynthesizedRecordPropertySymbol.cs`:32; a partial type's body is that of every
    // part, `classes.md`:991, so another part reads its parameters through a private field the walk declares for each
    fn primary_parameters(&mut self, node: Node<'t>, parameters: Option<Node<'t>>) {
        let Some(parameters) = parameters else {
            return;
        };
        let Some(owner) = self.types.last() else {
            return;
        };
        if self.is_overloaded(node) {
            let types = self.parameter_types(node, parameters);
            self.raw.symbols[owner.id.0 as usize].parameter_types = Some(types);
        }
        let record = node.kind() == "record_declaration";
        let declared = record || has_modifier(node, "partial");
        let (qualifier, owner_name) = (
            owner.qualified.clone(),
            declared.then(|| owner.name.clone()),
        );
        for parameter in named_child_nodes(parameters).filter(|part| part.kind() == "parameter") {
            let Some(name) = parameter
                .child_by_field_name("name")
                .map(|name| name_text(name, self.source))
            else {
                continue;
            };
            let local = self.declared_as(parameter.child_by_field_name("type"));
            if let (Some(written), Stated::Type(ty)) = (&local.class, &local.stated) {
                (self.names).declare_field(&qualifier, &name, (written, *ty));
            }
            if let Some(open) = self.types.last_mut() {
                open.parameters.push((name.clone(), local));
            }
            if !declared {
                continue;
            }
            let mut symbol = self.symbol(parameter, &name, SymbolKind::Field);
            symbol.qualified_name = format!("{qualifier}.{name}");
            symbol.owner.clone_from(&owner_name);
            symbol.exported = record;
            symbol.signature = Some(text(parameter, self.source));
            self.raw.push_symbol(symbol);
        }
    }

    // constraint: a reader of the signature tells an accessor with a body from one without by the `;` right after its
    // word, so one without a body writes it there whatever space the source puts before it, `get ;` as `get;`
    /// Writes after the head `signature` of a property or an event its accessors, each up to its body, which reads
    /// `{…}` or `=> …;`, and one without a body with its `;`, ` { get {…} private set; }`, or ` => …` for a property
    /// whose expression body is its get accessor's.
    fn write_accessors(&self, node: Node<'_>, signature: &mut String) {
        let Some(list) = node.child_by_field_name("accessors") else {
            if (node.child_by_field_name("value"))
                .is_some_and(|value| value.kind() == "arrow_expression_clause")
            {
                signature.push_str(" => …");
            }
            return;
        };
        signature.push_str(" {");
        for accessor in named_child_nodes(list).filter(|part| part.kind() == "accessor_declaration")
        {
            let body = accessor.child_by_field_name("body");
            let end = body.map_or_else(|| accessor.end_byte(), |body| body.start_byte());
            let head = uncommented(accessor, accessor.start_byte()..end, self.source);
            let head = head.trim_end().trim_end_matches(';').trim_end();
            let cut = match body.map(|body| body.kind()) {
                Some("block") => " {…}",
                Some(_) => " => …;",
                None => ";",
            };
            let _ = write!(signature, " {head}{cut}");
        }
        signature.push_str(" }");
    }

    /// The declaration's text up to its body, its accessors or its expression body, without its comments, and with each
    /// using alias in its base list read as what it stands for, since the graph compares the base types' arguments with
    /// those of receivers in other files.
    fn signature(&self, node: Node<'_>) -> Option<String> {
        let end = ["body", "accessors", "value"]
            .into_iter()
            .find_map(|field| node.child_by_field_name(field))
            .or_else(|| {
                named_child_nodes(node).find(|part| {
                    matches!(
                        part.kind(),
                        "declaration_list"
                            | "enum_member_declaration_list"
                            | "arrow_expression_clause"
                    )
                })
            })
            .map_or_else(|| node.end_byte(), |body| body.start_byte());
        let part = |range| uncommented(node, range, self.source);
        let text = (named_child_nodes(node).find(|child| child.kind() == "base_list"))
            .and_then(|list| {
                let written = arguments::unaliased(list, self.source, &self.names)?;
                let head = part(node.start_byte()..list.start_byte());
                Some(Cow::Owned(
                    head.into_owned() + &written + &part(list.end_byte()..end),
                ))
            })
            .unwrap_or_else(|| part(node.start_byte()..end));
        let text = text.trim_end().trim_end_matches(';').trim_end();
        (!text.is_empty()).then(|| text.to_owned())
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

/// The bytes of each body `property` gives an accessor of its own, its expression body among them, which is its get
/// accessor's.
fn accessor_bodies(property: Node<'_>) -> impl Iterator<Item = (Range<usize>, Accessor)> {
    let expression = (property.child_by_field_name("value"))
        .filter(|value| value.kind() == "arrow_expression_clause")
        .map(|body| (body.byte_range(), Accessor::Getter));
    (property.child_by_field_name("accessors").into_iter())
        .flat_map(named_child_nodes)
        .filter_map(|part| {
            let accessor = match part.child_by_field_name("name")?.kind() {
                "get" => Accessor::Getter,
                "set" | "init" => Accessor::Setter,
                _ => return None,
            };
            Some((part.child_by_field_name("body")?.byte_range(), accessor))
        })
        .chain(expression)
}

/// The type of `this` in the type `name`, which declares the type parameters `variables`, as [`arguments::whole`]
/// writes it.
fn constructed_by_itself(name: &str, variables: &[(usize, String)]) -> String {
    let variables = variables.iter().map(|(_, variable)| format!("${variable}"));
    (variables.reduce(|list, variable| list + "," + &variable))
        .map_or_else(|| name.to_owned(), |list| format!("{name}<{list}>"))
}

/// The names of which the type `node` declares several methods, or several constructors, a primary one among them where
/// `has_a_primary` holds.
fn overloaded_names<'s>(
    node: Node<'_>,
    has_a_primary: bool,
    source: &'s [u8],
) -> HashSet<&'s [u8]> {
    let mut seen = HashSet::new();
    let methods = named_child_nodes(node)
        .filter(|part| part.kind() == "declaration_list")
        .flat_map(named_child_nodes)
        .filter(|member| is_overloadable(*member));
    (has_a_primary.then_some(node).into_iter())
        .chain(methods)
        .filter_map(|declared| declared.child_by_field_name("name"))
        .map(|name| &source[name.byte_range()])
        .filter(|name| !seen.insert(*name))
        .collect()
}

// constraint: a construction runs an instance constructor, C# standard `expressions.md` 12.8.17.2, and a static one
// runs once for its type, `classes.md` 15.12
/// Whether `member` is a method or a constructor that the types of a call's arguments can select.
fn is_overloadable(member: Node<'_>) -> bool {
    match member.kind() {
        "method_declaration" => true,
        "constructor_declaration" => !has_modifier(member, "static"),
        _ => false,
    }
}

// constraint: interface and enumeration members are public unless an interface member says otherwise, a class or
// struct member defaults to private, C# standard `basic-concepts.md`:359-364, and a member is visible outside its
// assembly only when it is public, protected or protected internal; an explicit interface implementation is reached
// through its interface
fn member_exported(node: Node<'_>, owner: &OpenType<'_, '_>) -> bool {
    if owner.members_public {
        return !has_modifier(node, "private");
    }
    if child_nodes(node).any(|part| part.kind() == "explicit_interface_specifier") {
        return true;
    }
    (has_modifier(node, "public") || has_modifier(node, "protected"))
        && !has_modifier(node, "private")
}

// constraint: the fully qualified name of a generic type encodes its count of type parameters, so types of one name
// and another count are distinct types, C# standard `basic-concepts.md`:1086 and `classes.md`:976, and a name written
// with type arguments names a type of their count, `basic-concepts.md`:1006; the documentation ID writes the count
// after a backtick, `MyList`1`, `documentation-comments.md`:761
/// `name` followed by a backtick and the count of type parameters or type arguments `list` writes, ``Box`2`` for
/// `Box` and `<K, V>` or `<,>`, and `name` alone where there is no list.
pub(crate) fn with_arity(mut name: String, list: Option<Node<'_>>) -> String {
    if let Some(list) = list {
        let commas = child_nodes(list).filter(|part| part.kind() == ",").count();
        let _ = write!(name, "`{}", commas + 1);
    }
    name
}

/// The names that keep the prefix `@`, since each means something else without it: a discard, the walk's own receivers
/// and the operator that calls no method.
const NAMES_KEEPING_PREFIX: &[&str] = &["_", "this", "base", "nameof"];

// constraint: the prefix `@` of an identifier is no part of it, C# standard `lexical-structure.md`:544
/// The name `node` writes, without the prefix `@` of each of its identifiers, `Fx.class` for `Fx.@class`.
pub(crate) fn name_text(node: Node<'_>, source: &[u8]) -> String {
    let written = text(node, source);
    if !written.contains('@') {
        return written;
    }
    let mut parts = written.split('@');
    let mut name = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let end = part.find(|c| !is_name_char(c)).unwrap_or(part.len());
        if NAMES_KEEPING_PREFIX.contains(&&part[..end]) {
            name.push('@');
        }
        name.push_str(part);
    }
    name
}

/// The last name of the type `written`, `User` for `Fx.Models.User`.
pub(crate) fn last_name(written: &str) -> &str {
    written.rsplit('.').next().unwrap_or(written)
}

fn has_modifier(node: Node<'_>, modifier: &str) -> bool {
    child_nodes(node)
        .filter(|child| child.kind() == "modifier")
        .any(|child| child_nodes(child).any(|word| word.kind() == modifier))
}

// constraint: the `this` modifier on the first parameter of a method makes it an extension method of that parameter's
// type, C# standard `classes.md`:3476, which a call on a value of the type may call, `expressions.md`:2438-2465
/// The type of the parameter that the parameters `parameters` make an extension method extend, or `None` for those of
/// any other method.
fn extended_type<'t>(parameters: Node<'t>, source: &[u8]) -> Option<Node<'t>> {
    named_child_nodes(parameters)
        .find(|part| part.kind() == "parameter")
        .filter(|first| {
            child_nodes(*first)
                .any(|child| child.kind() == "modifier" && &source[child.byte_range()] == b"this")
        })
        .and_then(|first| first.child_by_field_name("type"))
}

// constraint: a parameter with a default value is optional, a `params` parameter takes any number of arguments, and an
// extension method's `this` parameter takes the object of a call written on a value, which the graph counts beside a
// method's parameters, C# standard `classes.md` 15.6.2 and 15.6.10; a call written on no value passes that object as an
// argument, which the graph counts back from the extension's parent
/// The fewest and the most arguments a call passes the parameters `parameters` declare, those of an extension method
/// where `extension` holds.
fn parameter_counts(parameters: Node<'_>, extension: bool) -> (u8, u8) {
    let (mut required, mut optional, mut variable) = (0_u8, 0_u8, false);
    for part in child_nodes(parameters) {
        match part.kind() {
            "parameter" if child_nodes(part).any(|child| child.kind() == "=") => {
                optional = optional.saturating_add(1);
            }
            "parameter" => required = required.saturating_add(1),
            "params" => variable = true,
            _ => {}
        }
    }
    let most = if variable {
        u8::MAX
    } else {
        required
            .saturating_add(optional)
            .saturating_sub(u8::from(extension))
    };
    (required.saturating_sub(u8::from(extension)), most)
}
