use std::collections::HashMap;

use kartta_lang::tree::{
    child_nodes, line, named_child_nodes, preorder, signature, text, uncommented,
};
use kartta_lang::{
    Banner, FILE_SCOPE, RawDirective, RawExtraction, Receiver, Symbol, SymbolFlags, SymbolId,
    SymbolKind,
};
use tree_sitter::{Node, Tree};

use crate::walk::names::Names;

mod body;
pub(crate) mod names;

/// `import a.b.C;`, its specifier the type's name.
pub(crate) const TYPE_IMPORT: u32 = 0;
/// `import a.b.*;`, its specifier the package's name.
pub(crate) const PACKAGE_IMPORT: u32 = 1;
/// `import static a.b.C.m;`, its specifier the member's name.
pub(crate) const STATIC_IMPORT: u32 = 2;
/// `import static a.b.C.*;`, its specifier the type's name.
pub(crate) const STATIC_MEMBERS_IMPORT: u32 = 3;
/// Kotlin's `import a.b.f` of a function or a property its package declares at the top level, its specifier the
/// member's name.
pub(crate) const PACKAGE_MEMBER_IMPORT: u32 = 4;

pub(crate) const BANNER: Banner = Banner::new(&["@generated", "DO NOT EDIT"])
    .with_lines(&["//"])
    .with_block("/*", "*/");

pub(crate) fn raw_walk(tree: &Tree, source: &[u8]) -> RawExtraction {
    let mut walk = Walk {
        source,
        flags: SymbolFlags::empty().with_generated(BANNER.opens(source)),
        types: Vec::new(),
        sites: Vec::new(),
        names: Names::default(),
        locals: HashMap::new(),
        scopes: Vec::new(),
        pending: Vec::new(),
        declarators: Vec::new(),
        parents: Vec::new(),
        raw: RawExtraction::default(),
    };
    preorder(tree.root_node(), |node| walk.visit(node));
    walk.finish()
}

/// A type declaration whose body is open at the node the walk visits.
struct OpenType {
    id: SymbolId,
    start: usize,
    end: usize,
    qualified: String,
    name: String,
    /// The simple name of the class it extends.
    base: Option<String>,
    members_public: bool,
}

/// What the expression a call or a field access is written on spells of its type, before the walk has seen the
/// whole file.
enum Spelled {
    This,
    Super,
    /// A type, as written.
    Type(String),
    /// A field of the site's type or of a type around it, by its name.
    Field(String),
    /// A field of the site's type's base, by its name, written on `super`.
    SuperField(String),
    /// A simple name in upper case no local declares: a field of the site's type or of a type around it where one
    /// declares it, else a type.
    Named(String),
    /// A constant the type written first declares, by its name.
    Constant(String, String),
    /// A value of a type the walk cannot name.
    Value,
}

/// A local whose scope is open: the byte its scope ends at, its name, and what the name was bound to before, which
/// the walk restores as it leaves the scope.
type Scope = (usize, String, Option<Option<String>>);

/// A call or a use whose receiver waits for the whole file: its index among the calls, or among the uses where the
/// flag is set, the symbols of the types around its site, innermost first, and what it is written on.
type Pending = (usize, bool, Vec<SymbolId>, Spelled);

struct Walk<'s> {
    source: &'s [u8],
    flags: SymbolFlags,
    types: Vec<OpenType>,
    /// The symbols whose declaration is open at the node the walk visits, with the byte each ends at.
    sites: Vec<(usize, SymbolId)>,
    names: Names,
    /// The local variables and parameters in scope at the node the walk visits, with the type each is declared as
    /// where the walk can name it.
    locals: HashMap<String, Option<String>>,
    /// The locals whose scope is open, innermost last.
    scopes: Vec<Scope>,
    pending: Vec<Pending>,
    /// The fields of the field declaration the walk is in whose declarators it has not reached yet, by the byte each
    /// declarator starts at.
    declarators: Vec<(usize, SymbolId)>,
    /// The types each type declaration extends or implements, as written, which the walk names once it has seen the
    /// whole file.
    parents: Vec<(SymbolId, Vec<String>)>,
    raw: RawExtraction,
}

impl Walk<'_> {
    fn visit(&mut self, node: Node<'_>) -> bool {
        let start = node.start_byte();
        while self.types.last().is_some_and(|open| open.end <= start) {
            self.types.pop();
        }
        while self.sites.last().is_some_and(|&(end, _)| end <= start) {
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

        match node.kind() {
            "package_declaration" => {
                self.raw.package = named_child_nodes(node)
                    .find(|part| matches!(part.kind(), "identifier" | "scoped_identifier"))
                    .map(|name| text(name, self.source));
                false
            }
            "import_declaration" => {
                self.import(node);
                false
            }
            "class_declaration"
            | "interface_declaration"
            | "enum_declaration"
            | "record_declaration"
            | "annotation_type_declaration" => {
                self.type_declaration(node);
                true
            }
            "method_declaration"
            | "constructor_declaration"
            | "compact_constructor_declaration"
            | "annotation_type_element_declaration" => {
                self.method(node);
                true
            }
            "field_declaration" | "constant_declaration" => {
                self.fields(node);
                true
            }
            "enum_constant" => {
                self.enum_constant(node);
                true
            }
            "variable_declarator" => {
                self.declarator(node);
                true
            }
            _ if self.sites.is_empty() => true,
            _ => self.body(node),
        }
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
        self.sites.push((node.end_byte(), id));
        self.locals.clear();
        self.scopes.clear();
    }

    /// The extraction, each receiver the walk held back read now that every type and field of the file is known.
    /// The type the type `owner` declares its field `name` as, as written.
    fn declared_field(&self, SymbolId(owner): SymbolId, name: &str) -> Option<&str> {
        self.names
            .declared_field(&self.raw.symbols[owner as usize].qualified_name, name)
    }

    /// The class, from the root, of the field `name` as the innermost of `owners` that declares one declares it.
    fn field_class(
        &self,
        owners: &[SymbolId],
        name: &str,
        package: Option<&str>,
    ) -> Option<String> {
        owners.iter().find_map(|&owner| {
            let written = self.declared_field(owner, name)?;
            let scope = &self.raw.symbols[owner.0 as usize].qualified_name;
            Some(self.names.receiver_in(written, package, scope))
        })
    }

    /// The class, from the root, of the constant `name` as the type `owner` names where it is written in `scope`
    /// declares it, where the file declares that type.
    fn constant_class(&self, owner: &str, name: &str, scope: &str) -> Option<String> {
        let package = self.raw.package.as_deref();
        let owner = self.names.receiver_in(owner, package, scope);
        let owner = owner.strip_prefix('.')?;
        let written = self.names.declared_field(owner, name)?;
        Some(self.names.receiver_in(written, package, owner))
    }

    fn finish(mut self) -> RawExtraction {
        let package = self.raw.package.as_deref();
        for (SymbolId(at), written) in std::mem::take(&mut self.parents) {
            let child = &self.raw.symbols[at as usize].qualified_name;
            let parents = written
                .iter()
                .map(|written| self.names.parent(written, package, child))
                .collect();
            self.raw.symbols[at as usize].parents = parents;
        }
        for symbol in &mut self.raw.symbols {
            if symbol.kind != SymbolKind::Field {
                continue;
            }
            let Some((owner, name)) = symbol.qualified_name.rsplit_once('.') else {
                continue;
            };
            let class = self
                .names
                .declared_field(owner, name)
                .map(|written| self.names.receiver_in(written, package, owner))
                .filter(|class| class.starts_with('.'));
            if let Some(class) = class {
                symbol.value_types = vec![class];
            }
        }
        for (at, is_use, owners, spelled) in std::mem::take(&mut self.pending) {
            let SymbolId(site) = if is_use {
                self.raw.uses[at].site_of
            } else {
                self.raw.calls[at].site_of
            };
            let scope = self
                .raw
                .symbols
                .get(site as usize)
                .map_or("", |site| site.qualified_name.as_str());
            let receiver = match spelled {
                Spelled::Type(written) => Some(self.names.receiver_in(&written, package, scope)),
                Spelled::Field(name) => self
                    .field_class(&owners, &name, package)
                    .or_else(|| (!is_use).then(|| format!("->{name}"))),
                // constraint: a constant no type around the site declares is one it inherits, as a lower case field is
                Spelled::Named(name) => match self.field_class(&owners, &name, package) {
                    Some(class) => Some(class),
                    None if body::names_a_constant(&name) => (!is_use).then(|| format!("->{name}")),
                    None => Some(self.names.receiver_in(&name, package, scope)),
                },
                // constraint: `super.f` is the field `f` of the superclass, JLS 15.11.2, which the graph reaches
                // through the fields the site's type inherits unless that type declares a field `f` that hides it
                Spelled::SuperField(name) => {
                    let hidden = owners
                        .first()
                        .is_some_and(|&owner| self.declared_field(owner, &name).is_some());
                    (!hidden && !is_use).then(|| format!("->{name}"))
                }
                Spelled::Constant(owner, name) => self.constant_class(&owner, &name, scope),
                Spelled::This | Spelled::Super | Spelled::Value => None,
            };
            if is_use {
                let owner = receiver
                    .as_deref()
                    .and_then(|receiver| receiver.rsplit('.').next());
                self.raw.uses[at].receiver = Receiver::Path(owner.unwrap_or_default().to_owned());
            } else {
                self.raw.calls[at].receiver = Some(receiver.unwrap_or_default());
            }
        }
        self.raw
    }

    fn import(&mut self, node: Node<'_>) {
        let Some(name) = named_child_nodes(node)
            .find(|part| matches!(part.kind(), "identifier" | "scoped_identifier"))
        else {
            return;
        };
        let parts = || child_nodes(node).map(|part| part.kind());
        let form = match (
            parts().any(|kind| kind == "static"),
            parts().any(|kind| kind == "asterisk"),
        ) {
            (false, false) => TYPE_IMPORT,
            (false, true) => PACKAGE_IMPORT,
            (true, false) => STATIC_IMPORT,
            (true, true) => STATIC_MEMBERS_IMPORT,
        };
        let spec = text(name, self.source);
        match form {
            TYPE_IMPORT => self.names.import(&spec),
            PACKAGE_IMPORT => self.names.import_on_demand(),
            STATIC_IMPORT => self.names.import_static(&spec),
            _ => {}
        }
        self.raw.directives.push(RawDirective::new(
            form,
            spec,
            line(node.start_position().row),
        ));
    }

    /// The type whose body declares `node` as a member, or `None` for a declaration inside a body of code, an
    /// anonymous class's included, which makes no symbol.
    fn owner_of(&self, node: Node<'_>) -> Option<&OpenType> {
        let body = node.parent()?;
        let declaration = match body.kind() {
            "class_body" | "interface_body" | "annotation_type_body" | "enum_body" => {
                body.parent()?
            }
            "enum_body_declarations" => body.parent()?.parent()?,
            _ => return None,
        };
        self.types
            .last()
            .filter(|open| open.start == declaration.start_byte())
    }

    fn type_declaration(&mut self, node: Node<'_>) {
        let top_level = node
            .parent()
            .is_some_and(|parent| parent.kind() == "program");
        if !top_level && self.owner_of(node).is_none() {
            return;
        }
        let Some(name) = node
            .child_by_field_name("name")
            .map(|name| text(name, self.source))
        else {
            return;
        };
        let kind = match node.kind() {
            "interface_declaration" | "annotation_type_declaration" => SymbolKind::Interface,
            "enum_declaration" => SymbolKind::Enum,
            _ => SymbolKind::Class,
        };
        let (qualified, exported) = match self.types.last() {
            Some(outer) => (
                format!("{}.{name}", outer.qualified),
                member_exported(node, outer),
            ),
            None => (
                self.raw
                    .package
                    .as_deref()
                    .map_or_else(|| name.clone(), |package| format!("{package}.{name}")),
                has_modifier(node, "public"),
            ),
        };
        let owner = self.types.last().map(|outer| outer.name.clone());
        let mut symbol = self.symbol(node, &name, kind);
        symbol.qualified_name.clone_from(&qualified);
        symbol.owner = owner;
        symbol.exported = exported;
        symbol.signature = signature(node, self.source);
        let id = self.raw.push_symbol(symbol);
        self.open_site(node, id);

        self.names.declare_type(&name, &qualified);
        let parents: Vec<String> = ["superclass", "interfaces"]
            .into_iter()
            .filter_map(|field| node.child_by_field_name(field))
            .chain(child_nodes(node).filter(|part| part.kind() == "extends_interfaces"))
            .flat_map(|clause| self.parent_types(clause))
            .collect();
        if !parents.is_empty() {
            self.parents.push((id, parents));
        }
        let base = node
            .child_by_field_name("superclass")
            .and_then(|superclass| named_child_nodes(superclass).next())
            .and_then(|ty| self.type_written(ty))
            .map(|written| written.rsplit('.').next().unwrap_or(&written).to_owned());
        self.types.push(OpenType {
            id,
            start: node.start_byte(),
            end: node.end_byte(),
            qualified,
            name,
            base,
            members_public: kind == SymbolKind::Interface,
        });
        if node.kind() == "record_declaration" {
            self.record_components(node);
        }
    }

    fn method(&mut self, node: Node<'_>) {
        let Some(owner) = self.owner_of(node) else {
            return;
        };
        let Some(name) = node
            .child_by_field_name("name")
            .map(|name| text(name, self.source))
        else {
            return;
        };
        let qualified = format!("{}.{name}", owner.qualified);
        let owner_name = owner.name.clone();
        let exported = member_exported(node, owner);
        let mut symbol = self.symbol(node, &name, SymbolKind::Method);
        symbol.qualified_name = qualified;
        symbol.owner = Some(owner_name);
        symbol.exported = exported;
        symbol.signature = signature(node, self.source);
        (symbol.fewest_arguments, symbol.most_arguments) = node
            .child_by_field_name("parameters")
            .map_or((0, 0), parameter_counts);
        let id = self.raw.push_symbol(symbol);
        self.open_site(node, id);
    }

    fn fields(&mut self, node: Node<'_>) {
        let Some(owner) = self.owner_of(node) else {
            return;
        };
        let (qualifier, owner_name) = (owner.qualified.clone(), owner.name.clone());
        let exported = member_exported(node, owner);
        let declared = node
            .child_by_field_name("type")
            .map(|ty| uncommented(node, node.start_byte()..ty.end_byte(), self.source));
        let declared = declared.as_deref().unwrap_or_default();
        let written = node
            .child_by_field_name("type")
            .and_then(|ty| self.type_written(ty));
        let mut cursor = node.walk();
        for declarator in node.children_by_field_name("declarator", &mut cursor) {
            let Some(name) = declarator
                .child_by_field_name("name")
                .map(|name| text(name, self.source))
            else {
                continue;
            };
            if let Some(written) = written
                .as_deref()
                .filter(|_| declarator.child_by_field_name("dimensions").is_none())
            {
                self.names.declare_field(&qualifier, &name, written);
            }
            let mut symbol = self.symbol(node, &name, SymbolKind::Field);
            symbol.qualified_name = format!("{qualifier}.{name}");
            symbol.owner = Some(owner_name.clone());
            symbol.exported = exported;
            symbol.signature = Some(format!("{declared} {name}"));
            let id = self.raw.push_symbol(symbol);
            if self.declarators.is_empty() {
                self.open_site(node, id);
            }
            self.declarators.push((declarator.start_byte(), id));
        }
    }

    /// The types a `superclass`, `super_interfaces` or `extends_interfaces` clause names, as written.
    fn parent_types(&self, clause: Node<'_>) -> Vec<String> {
        named_child_nodes(clause)
            .flat_map(|part| {
                if part.kind() == "type_list" {
                    named_child_nodes(part).collect()
                } else {
                    vec![part]
                }
            })
            .filter_map(|ty| self.type_written(ty))
            .collect()
    }

    /// Opens the site of the field a field declaration's `declarator` declares, so its initializer's calls are the
    /// field's.
    fn declarator(&mut self, declarator: Node<'_>) {
        let start = declarator.start_byte();
        if let Some(at) = self.declarators.iter().position(|&(at, _)| at == start) {
            let (_, id) = self.declarators.swap_remove(at);
            self.sites.push((declarator.end_byte(), id));
        }
    }

    fn enum_constant(&mut self, node: Node<'_>) {
        let Some(owner) = self.owner_of(node) else {
            return;
        };
        let Some(name) = node
            .child_by_field_name("name")
            .map(|name| text(name, self.source))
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

    // constraint: a record's components are its private final fields, JLS 8.10.3
    fn record_components(&mut self, node: Node<'_>) {
        let Some(parameters) = node.child_by_field_name("parameters") else {
            return;
        };
        let Some(owner) = self.types.last() else {
            return;
        };
        let (qualifier, owner_name) = (owner.qualified.clone(), owner.name.clone());
        for component in
            named_child_nodes(parameters).filter(|part| part.kind() == "formal_parameter")
        {
            let Some(name) = component
                .child_by_field_name("name")
                .map(|name| text(name, self.source))
            else {
                continue;
            };
            if let Some(written) = component
                .child_by_field_name("type")
                .and_then(|ty| self.type_written(ty))
            {
                self.names.declare_field(&qualifier, &name, &written);
            }
            let mut symbol = self.symbol(component, &name, SymbolKind::Field);
            symbol.qualified_name = format!("{qualifier}.{name}");
            symbol.owner = Some(owner_name.clone());
            symbol.signature = Some(text(component, self.source));
            self.raw.push_symbol(symbol);
        }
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

// constraint: a member of an interface or an annotation interface is public unless it is private, JLS 9.3 and 9.4,
// and an enum constant always is, JLS 8.9.3; any other member is visible outside its package only when it is public or
// protected, JLS 6.6.1
fn member_exported(node: Node<'_>, owner: &OpenType) -> bool {
    if owner.members_public {
        return !has_modifier(node, "private");
    }
    has_modifier(node, "public") || has_modifier(node, "protected")
}

fn has_modifier(node: Node<'_>, modifier: &str) -> bool {
    child_nodes(node)
        .find(|child| child.kind() == "modifiers")
        .is_some_and(|modifiers| child_nodes(modifiers).any(|child| child.kind() == modifier))
}

/// The fewest and the most arguments a call passes the parameters `parameters` declare; a variable arity parameter
/// takes any number, JLS 8.4.1.
fn parameter_counts(parameters: Node<'_>) -> (u8, u8) {
    let (mut fixed, mut variable) = (0_u8, false);
    for parameter in named_child_nodes(parameters) {
        match parameter.kind() {
            "formal_parameter" => fixed = fixed.saturating_add(1),
            "spread_parameter" => variable = true,
            _ => {}
        }
    }
    (fixed, if variable { u8::MAX } else { fixed })
}
