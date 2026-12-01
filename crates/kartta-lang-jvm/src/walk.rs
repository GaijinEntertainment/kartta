use kartta_lang::tree::{
    child_nodes, line, named_child_nodes, preorder, signature, text, uncommented,
};
use kartta_lang::{Banner, RawDirective, RawExtraction, Symbol, SymbolFlags, SymbolKind};
use tree_sitter::{Node, Tree};

/// `import a.b.C;`, its specifier the type's name.
pub(crate) const TYPE_IMPORT: u32 = 0;
/// `import a.b.*;`, its specifier the package's name.
pub(crate) const PACKAGE_IMPORT: u32 = 1;
/// `import static a.b.C.m;`, its specifier the member's name.
pub(crate) const STATIC_IMPORT: u32 = 2;
/// `import static a.b.C.*;`, its specifier the type's name.
pub(crate) const STATIC_MEMBERS_IMPORT: u32 = 3;

const BANNER: Banner = Banner::new(&["@generated", "DO NOT EDIT"])
    .with_lines(&["//"])
    .with_block("/*", "*/");

pub(crate) fn raw_walk(tree: &Tree, source: &[u8]) -> RawExtraction {
    let mut walk = Walk {
        source,
        flags: SymbolFlags::empty().with_generated(BANNER.opens(source)),
        types: Vec::new(),
        raw: RawExtraction::default(),
    };
    preorder(tree.root_node(), |node| walk.visit(node));
    walk.raw
}

/// A type declaration whose body is open at the node the walk visits.
struct OpenType {
    start: usize,
    end: usize,
    qualified: String,
    name: String,
    members_public: bool,
}

struct Walk<'s> {
    source: &'s [u8],
    flags: SymbolFlags,
    types: Vec<OpenType>,
    raw: RawExtraction,
}

impl Walk<'_> {
    fn visit(&mut self, node: Node<'_>) -> bool {
        let start = node.start_byte();
        while self.types.last().is_some_and(|open| open.end <= start) {
            self.types.pop();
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
            _ => true,
        }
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
        self.raw.directives.push(RawDirective::new(
            form,
            text(name, self.source),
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
        self.raw.push_symbol(symbol);

        self.types.push(OpenType {
            start: node.start_byte(),
            end: node.end_byte(),
            qualified,
            name,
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
        self.raw.push_symbol(symbol);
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
        let mut cursor = node.walk();
        for declarator in node.children_by_field_name("declarator", &mut cursor) {
            let Some(name) = declarator
                .child_by_field_name("name")
                .map(|name| text(name, self.source))
            else {
                continue;
            };
            let mut symbol = self.symbol(node, &name, SymbolKind::Field);
            symbol.qualified_name = format!("{qualifier}.{name}");
            symbol.owner = Some(owner_name.clone());
            symbol.exported = exported;
            symbol.signature = Some(format!("{declared} {name}"));
            self.raw.push_symbol(symbol);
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
        self.raw.push_symbol(symbol);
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
