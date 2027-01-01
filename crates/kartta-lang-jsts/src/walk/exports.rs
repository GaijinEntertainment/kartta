use kartta_lang::tree::{signature_from, text};
use kartta_lang::{RawDirective, RawExtraction, RawReExport, SymbolKind};
use tree_sitter::Node;

use super::{Binding, Emitter, Scope};
use crate::syntax::{child_nodes, named_child_nodes, parents, start_line, trim_quotes, unquote};

const IMPORT_FORM: u32 = 0;
/// An import whose clause binds a default name: `names` holds the names [`IMPORT_FORM`] would, then that name.
pub(crate) const DEFAULT_IMPORT_FORM: u32 = 1;
/// A fact of the whole file, with an empty specifier: it is a module, whose top-level definitions another file reaches
/// only through what it exports.
pub(crate) const MODULE_FORM: u32 = 2;
/// A fact of the whole file, with an empty specifier: `names` holds the index among the file's uses of each use that
/// binds only where the file is a script.
pub(crate) const SCRIPT_USES_FORM: u32 = 3;
/// The names that the import whose directive comes just before binds past its default name, with an empty specifier:
/// `names` holds each imported name, or [`EVERY_EXPORT`], then the name it binds.
pub(crate) const NAMED_IMPORT_FORM: u32 = 4;
/// What an `import * as` and an `import … = require` take, as [`NAMED_IMPORT_FORM`] writes it, and an `export *`
/// hands on.
pub(crate) const EVERY_EXPORT: &str = "*";

/// Records the indices among `raw`'s uses of those that bind only where the file is a script.
pub(super) fn mark_script_uses(raw: &mut RawExtraction, uses: &[usize]) {
    let mut directive = RawDirective::new(SCRIPT_USES_FORM, String::new(), 1);
    directive.names = uses.iter().map(usize::to_string).collect();
    raw.directives.push(directive);
}

/// Records that `raw` is the extraction of a module.
pub(crate) fn mark_module(raw: &mut RawExtraction) {
    raw.directives
        .push(RawDirective::new(MODULE_FORM, String::new(), 1));
}

impl Emitter<'_> {
    pub(super) fn import_statement(&mut self, node: Node<'_>) {
        let Some(source) = node.child_by_field_name("source").or_else(|| {
            child_nodes(node)
                .find(|clause| clause.kind() == "import_require_clause")
                .and_then(|clause| clause.child_by_field_name("source"))
        }) else {
            return;
        };
        let specifier = unquote(text(source, self.source));
        self.push_directive(specifier, start_line(node), Some(node));
        if let Some(default) = default_import(node)
            && let Some(directive) = self.raw.directives.last_mut()
        {
            directive.form = DEFAULT_IMPORT_FORM;
            directive.names.push(text(default, self.source));
        }
        let named = self.named_imports(node);
        if !named.is_empty() {
            let mut directive =
                RawDirective::new(NAMED_IMPORT_FORM, String::new(), start_line(node));
            directive.names = named;
            self.raw.directives.push(directive);
        }
    }

    /// What `statement` imports under each name it binds past its default name, then that name, as
    /// [`NAMED_IMPORT_FORM`] holds them.
    fn named_imports(&self, statement: Node<'_>) -> Vec<String> {
        let mut named = Vec::new();
        let imports = child_nodes(statement)
            .flat_map(|clause| std::iter::once(clause).chain(child_nodes(clause)));
        for imports in imports {
            match imports.kind() {
                "namespace_import" | "import_require_clause" => named.extend(
                    (named_child_nodes(imports).find(|name| name.kind() == "identifier"))
                        .into_iter()
                        .flat_map(|name| [EVERY_EXPORT.to_owned(), text(name, self.source)]),
                ),
                "named_imports" => named.extend(
                    (child_nodes(imports).filter_map(|specifier| self.named_import(specifier)))
                        .flatten(),
                ),
                _ => {}
            }
        }
        named
    }

    /// The name that `specifier` imports, then the one it binds.
    fn named_import(&self, specifier: Node<'_>) -> Option<[String; 2]> {
        let name = specifier.child_by_field_name("name")?;
        let local = specifier.child_by_field_name("alias").unwrap_or(name);
        Some([unquote(text(name, self.source)), text(local, self.source)])
    }

    /// Declares the names `binder`, an import or a declarator that [`binds_a_require`], binds until `until`.
    pub(super) fn declare_imported(&mut self, binder: Node<'_>, until: usize) {
        imported_names(binder, &mut |name| {
            let is_a_namespace =
                (name.parent()).is_some_and(|clause| clause.kind() == "namespace_import");
            let binding = if is_a_namespace {
                Binding::Namespace
            } else {
                Binding::Definition
            };
            self.declare(name.byte_range(), until, binding);
        });
    }

    pub(super) fn export_statement(&mut self, node: Node<'_>) {
        self.exported_ids = (
            (node.child_by_field_name("declaration"))
                .and_then(|declaration| {
                    if declaration.kind() == "ambient_declaration" {
                        named_child_nodes(declaration).next()
                    } else {
                        Some(declaration)
                    }
                })
                .map(|declaration| declaration.id()),
            node.child_by_field_name("value").map(|value| value.id()),
        );

        let Some(source) = node.child_by_field_name("source") else {
            let local_names = export_specifiers(node)
                .filter_map(|export| export.child_by_field_name("name"))
                .chain(handed_out(node))
                .map(|name| text(name, self.source));
            self.exported_names.extend(local_names);
            self.own_exports(node);
            self.default_export(node);
            return;
        };

        let specifier = unquote(text(source, self.source));
        for export in export_specifiers(node) {
            let Some(name) = export.child_by_field_name("name") else {
                continue;
            };
            let source_name = text(name, self.source);
            let local_name = (export.child_by_field_name("alias"))
                .map_or_else(|| source_name.clone(), |alias| text(alias, self.source));
            self.raw
                .re_exports
                .push(RawReExport::new(local_name, source_name, specifier.clone()));
        }
        let names_a_clause = child_nodes(node).any(|clause| clause.kind() == "export_clause");
        if !names_a_clause {
            let namespace = (child_nodes(node).find(|clause| clause.kind() == "namespace_export"))
                .and_then(|clause| named_child_nodes(clause).next())
                .map_or_else(
                    || EVERY_EXPORT.to_owned(),
                    |name| unquote(text(name, self.source)),
                );
            let everything =
                RawReExport::new(namespace, EVERY_EXPORT.to_owned(), specifier.clone());
            self.raw.re_exports.push(everything);
        }

        self.push_directive(specifier, start_line(node), None);
    }

    // constraint: an import or a `require` of a bare specifier keeps the names its binder binds, for the resolver to
    // tell which hold a package outside the repository; a relative, a root-relative and a `#` specifier name a file of
    // the repository even where none resolves
    pub(super) fn push_directive(
        &mut self,
        specifier: String,
        line: u32,
        binder: Option<Node<'_>>,
    ) {
        let mut directive = RawDirective::new(IMPORT_FORM, specifier, line);
        if let Some(binder) = binder
            && !directive.spec.starts_with(['.', '/', '#'])
        {
            imported_names(binder, &mut |name| {
                directive.names.push(text(name, self.source));
            });
        }
        self.raw.directives.push(directive);
    }

    // constraint: an export specifier exports the local binding of its first name, under its second where it has one
    // (ECMA-262 ExportEntriesForModule, `spec.html:30144-30155`)
    fn own_exports(&mut self, node: Node<'_>) {
        for export in export_specifiers(node) {
            let Some(name) = export.child_by_field_name("name") else {
                continue;
            };
            let source_name = text(name, self.source);
            let local_name = (export.child_by_field_name("alias")).map_or_else(
                || source_name.clone(),
                |alias| unquote(text(alias, self.source)),
            );
            (self.raw.re_exports).push(RawReExport::new(local_name, source_name, String::new()));
        }
    }

    fn default_export(&mut self, node: Node<'_>) {
        if !child_nodes(node).any(|child| child.kind() == "default") {
            return;
        }
        let Some(target) =
            (node.child_by_field_name("value")).or_else(|| node.child_by_field_name("declaration"))
        else {
            return;
        };

        let named = if target.kind() == "identifier" {
            Some(target)
        } else {
            (target.child_by_field_name("name")).filter(|_| target.kind().ends_with("_declaration"))
        };
        if let Some(name) = named {
            (self.raw.re_exports).push(RawReExport::new(
                "default".to_owned(),
                text(name, self.source),
                String::new(),
            ));
            return;
        }

        let anonymous = target.child_by_field_name("name").is_none();
        let kind = match target.kind() {
            "arrow_function"
            | "function_expression"
            | "function"
            | "generator_function"
            | "function_declaration"
            | "generator_function_declaration" => SymbolKind::Function,
            "class" | "class_declaration" if anonymous => SymbolKind::Class,
            _ => return,
        };

        let mut symbol = self.unowned("default".to_owned(), kind, node);
        symbol.exported = true;
        if kind == SymbolKind::Function {
            symbol.signature = signature_from(node.start_byte(), target, self.source);
            let id = self.raw.push_symbol(symbol);
            let this_of = self.lexical_this(target);
            self.scopes
                .push(Scope::spanning(target, target, id, this_of));
        } else {
            symbol.parents = parents(target, self.source);
            let id = self.raw.push_symbol(symbol);
            self.scopes
                .push(Scope::spanning(target, target, id, Some(id)));
        }
    }
}

// constraint: TypeScript binds a JavaScript file as a CommonJS module where any of its calls is a `require` of one
// argument or an `Object.defineProperty` of a literal key on `exports` or `module.exports` (`binder.ts:3005-3023`,
// `:3598-3603`; `utilities.ts` isRequireCall, isBindableObjectDefinePropertyCall)
/// Whether `call` makes a JavaScript file a module `module.exports` hands out.
pub(super) fn marks_commonjs(call: Node<'_>, source: &[u8]) -> bool {
    let (Some(function), Some(arguments)) = (
        call.child_by_field_name("function"),
        call.child_by_field_name("arguments"),
    ) else {
        return false;
    };
    let mut arguments =
        named_child_nodes(arguments).filter(|argument| argument.kind() != "comment");
    match function.kind() {
        "identifier" => function.utf8_text(source) == Ok("require") && arguments.count() == 1,
        "member_expression" => {
            static_access(function, source).is_some_and(|(object, name)| {
                name == "defineProperty" && object.utf8_text(source) == Ok("Object")
            }) && arguments
                .next()
                .is_some_and(|target| is_exports(target, source))
                && arguments
                    .next()
                    .is_some_and(|key| matches!(key.kind(), "string" | "number"))
                && arguments.count() == 1
        }
        _ => false,
    }
}

// constraint: TypeScript binds a JavaScript file as a CommonJS module where it assigns to `module.exports`, or to a
// property of it or of `exports` that names and literal keys reach (`binder.ts:3217-3244`; `utilities.ts`
// getAssignmentDeclarationPropertyAccessKind)
// shortcut: a computed key on `exports` at the top level and a write through a variable that holds `exports` mark one
// too (`binder.ts:3418-3422`), and go unread — read them once a tree holds a file no other mark makes a module
/// Whether `assignment` makes a JavaScript file a module `module.exports` hands out.
pub(super) fn writes_an_export(assignment: Node<'_>, source: &[u8]) -> bool {
    let mut target = assignment.child_by_field_name("left");
    while let Some((object, name)) = target.and_then(|target| static_access(target, source)) {
        let root = object.utf8_text(source);
        if root == Ok("exports") || (root == Ok("module") && name == "exports") {
            return true;
        }
        target = Some(object);
    }
    false
}

/// Whether `node` is `exports` or `module.exports`.
fn is_exports(node: Node<'_>, source: &[u8]) -> bool {
    node.utf8_text(source) == Ok("exports")
        || static_access(node, source).is_some_and(|(object, name)| {
            name == "exports" && object.utf8_text(source) == Ok("module")
        })
}

/// The object and the name of `access`, a property taken by its name or by a literal key.
fn static_access<'t, 's>(access: Node<'t>, source: &'s [u8]) -> Option<(Node<'t>, &'s str)> {
    let object = access.child_by_field_name("object")?;
    let name = match access.kind() {
        "member_expression" => access
            .child_by_field_name("property")
            .filter(|property| property.kind() == "property_identifier")?
            .utf8_text(source)
            .ok()?,
        "subscript_expression" => {
            let key = access.child_by_field_name("index")?;
            let literal = key.utf8_text(source).ok()?;
            match key.kind() {
                "string" => trim_quotes(literal),
                "number" => literal,
                _ => return None,
            }
        }
        _ => return None,
    };
    Some((object, name))
}

// constraint: an import that `type` or `typeof` marks binds a type alone, which no call names
fn default_import(statement: Node<'_>) -> Option<Node<'_>> {
    if child_nodes(statement).any(|child| matches!(child.kind(), "type" | "typeof")) {
        return None;
    }
    child_nodes(statement)
        .find(|clause| clause.kind() == "import_clause")
        .and_then(|clause| child_nodes(clause).find(|name| name.kind() == "identifier"))
}

/// Whether `declarator` takes the module a `require` of a string names, as `const fs = require("fs")` does.
pub(super) fn binds_a_require(declarator: Node<'_>, source: &[u8]) -> bool {
    declarator
        .child_by_field_name("value")
        .filter(|value| value.kind() == "call_expression")
        .is_some_and(|call| {
            call.child_by_field_name("function")
                .is_some_and(|function| {
                    function.kind() == "identifier" && &source[function.byte_range()] == b"require"
                })
                && (call.child_by_field_name("arguments")).is_some_and(|arguments| {
                    named_child_nodes(arguments).any(|argument| argument.kind() == "string")
                })
        })
}

// constraint: an import binds its default name, its namespace's name, the name an `import … = require` gives
// its module, and each named import by its alias, else by its name; a declarator that takes a `require` binds each
// name of its pattern, a property key and a default value none
pub(super) fn imported_names(node: Node<'_>, bound: &mut impl FnMut(Node<'_>)) {
    let mut waiting = vec![node];
    while let Some(node) = waiting.pop() {
        let field = |name| node.child_by_field_name(name);
        let inner = match node.kind() {
            "identifier" | "shorthand_property_identifier_pattern" => {
                bound(node);
                continue;
            }
            "import_specifier" => field("alias").or_else(|| field("name")),
            "variable_declarator" => field("name"),
            "pair_pattern" => field("value"),
            "assignment_pattern" | "object_assignment_pattern" => field("left"),
            _ => None,
        };
        if let Some(inner) = inner {
            waiting.push(inner);
            continue;
        }
        if matches!(
            node.kind(),
            "import_statement"
                | "import_clause"
                | "import_require_clause"
                | "namespace_import"
                | "named_imports"
                | "object_pattern"
                | "array_pattern"
                | "rest_pattern"
        ) {
            waiting.extend(child_nodes(node).rev());
        }
    }
}

// constraint: `export default name` and TypeScript's `export = name` hand out what `name` holds
fn handed_out(node: Node<'_>) -> Option<Node<'_>> {
    node.child_by_field_name("value")
        .or_else(|| {
            child_nodes(node)
                .find(|child| child.kind() == "=")?
                .next_named_sibling()
        })
        .filter(|value| value.kind() == "identifier")
}

fn export_specifiers(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    (child_nodes(node).filter(|clause| clause.kind() == "export_clause"))
        .flat_map(child_nodes)
        .filter(|specifier| specifier.kind() == "export_specifier")
}
