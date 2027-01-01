mod arguments;
mod calls;
mod context;
mod exports;
mod literals;
mod locals;
mod uses;

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use kartta_lang::tree::{Closures, bytes, preorder, signature, signature_from, text};
use kartta_lang::{
    Callable, CallableRole, FILE_SCOPE, RawExtraction, Symbol, SymbolFlags, SymbolId, SymbolKind,
};
use tree_sitter::{Node, Tree};

pub(crate) use self::calls::MEMBER_ACCESS;
use self::context::{literal_annotation, parameter_name, parameters_of, untyped_name};
pub(crate) use self::exports::{
    EVERY_EXPORT, MODULE_FORM, NAMED_IMPORT_FORM, SCRIPT_USES_FORM, mark_module,
};
use self::exports::{binds_a_require, writes_an_export};
use self::literals::Literals;
use self::locals::Locals;
use self::uses::{constructor_of, named_from, names_a_value};
use crate::flavor::Flavor;
use crate::syntax::{
    BLOCK_STATEMENTS, child_nodes, declaration_start_line, declarator_kind, declared_var, end_line,
    function_value, is_function_type, is_member_exported, is_strict, member_name,
    named_child_nodes, parents, trim_quotes, type_name,
};

/// The names `program`'s top level binds to a value, by a declaration or an import, an exported declaration included.
pub(crate) fn top_level_names<'s>(program: Node<'_>, source: &'s [u8]) -> HashSet<&'s [u8]> {
    let mut names = HashSet::new();
    let mut bound = |name: Node<'_>| {
        names.insert(&source[name.byte_range()]);
    };
    for statement in named_child_nodes(program) {
        let declaration = if statement.kind() == "export_statement" {
            statement.child_by_field_name("declaration")
        } else {
            Some(statement)
        };
        let Some(declaration) = declaration else {
            continue;
        };
        match declaration.kind() {
            "import_statement" => exports::imported_names(declaration, &mut bound),
            "lexical_declaration" | "variable_declaration" => {
                for declarator in named_child_nodes(declaration) {
                    exports::imported_names(declarator, &mut bound);
                }
            }
            "function_declaration"
            | "generator_function_declaration"
            | "class_declaration"
            | "abstract_class_declaration"
            | "enum_declaration" => {
                if let Some(name) = declaration.child_by_field_name("name") {
                    bound(name);
                }
            }
            _ => {}
        }
    }
    names
}

/// The extraction of `tree`, and whether a statement of it makes a JavaScript file a module `module.exports` hands out.
pub(crate) fn walk(
    tree: &Tree,
    source: &[u8],
    generated: bool,
    flavor: Flavor,
) -> (RawExtraction, bool) {
    let mut emitter = Emitter::new(source, generated, flavor);
    emitter.hoist(tree.root_node());

    preorder(tree.root_node(), |node| {
        emitter.overloads.observe(node);
        if node.is_named() {
            emitter.handle(node);
        }
        true
    });

    // constraint: `export { helper }` may follow or precede the declaration it exports, so it applies once the walk has
    // seen every declaration
    emitter.locals.settle(&mut emitter.raw);
    let mut raw = emitter.raw;
    emitter.literals.settle(&mut raw);
    if !emitter.script_uses.is_empty() {
        exports::mark_script_uses(&mut raw, &emitter.script_uses);
    }
    if emitter.parameter_calls {
        calls::settle_parameter_calls(&mut raw);
    }
    for symbol in &mut raw.symbols {
        if symbol.owner.is_none() && emitter.exported_names.contains(&symbol.name) {
            symbol.exported = true;
        }
    }
    (raw, emitter.commonjs)
}

#[derive(Default)]
struct OverloadRun {
    signatures: Vec<SymbolId>,
    end: usize,
}

impl OverloadRun {
    fn covers(&self, node: Node<'_>) -> bool {
        !self.signatures.is_empty() && node.start_byte() < self.end
    }

    fn observe(&mut self, node: Node<'_>) {
        if self.signatures.is_empty() || self.covers(node) {
            return;
        }
        match node.kind() {
            "comment" | "decorator" => self.end = node.end_byte(),
            "export_statement"
            | "function_signature"
            | "function_declaration"
            | "generator_function_declaration"
            | "method_signature"
            | "method_definition" => {}
            kind if node.is_named() || kind == "}" => self.signatures.clear(),
            _ => {}
        }
    }
}

#[derive(Clone, Copy)]
struct Scope {
    end: usize,
    id: SymbolId,
    function_start: usize,
    this_of: Option<SymbolId>,
}

impl Scope {
    fn spanning(
        span: Node<'_>,
        function: Node<'_>,
        id: SymbolId,
        this_of: Option<SymbolId>,
    ) -> Self {
        Self {
            end: span.end_byte(),
            id,
            function_start: function.start_byte(),
            this_of,
        }
    }
}

struct TypeScope<'s> {
    end: usize,
    owner: Option<String>,
    /// `None` where the scope is no class.
    fields: Option<Fields<'s>>,
}

/// The fields a class declares.
#[derive(Default)]
struct Fields<'s> {
    /// What each field holds where its annotation or, with none, its initializer says it, by its side and its name.
    held: HashMap<(Side, &'s [u8]), Held>,
    /// Where the `this` of the member the walk entered last is of the class, and the side it stands for there; `None`
    /// before the first member and in one that has a `this` of its own.
    this: Option<(Range<usize>, Side)>,
}

/// The side of a class a member belongs to: its instances or the class itself.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Side {
    Instance,
    Static,
}

struct DeclScope {
    end: usize,
    kind: SymbolKind,
    exported: bool,
}

type Span = (usize, usize);

/// The binding a name a declaration holds gets for what the declaration says it holds, if anything.
type ValueBinding = fn(Option<Held>) -> Binding;

/// What a value's declaration says it holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Held {
    /// The span of the one type the declaration spells.
    Type(Span),
    /// The span of the name its `new` constructs.
    Constructed(Span),
    /// The index in [`Emitter::receivers`] of the path of calls the call that initializes it spells, or of the types
    /// an annotation of no one named type spells.
    Receiver(usize),
    /// The first byte of the object literal that initializes it.
    Literal(usize),
}

/// What a name the file declares stands for where a use spells it; a value carries what its declaration says it
/// holds, if anything.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Binding {
    Value(Option<Held>),
    /// A variable, a constant or a function a body declares by one name, local to that body: a call of the name calls
    /// it.
    Local(SymbolId, Option<Held>),
    Module(Option<Held>),
    /// A parameter, of the one type or the union its annotation or, with no annotation, the function type of its
    /// context spells: a call of the name calls the value a caller passes.
    Parameter(Option<Held>),
    Type,
    /// A name an import or a `require` binds, or a function or a class the module declares at its top level: a name
    /// taken as a value uses it, and a member taken of it keeps the name as its receiver.
    Definition,
    /// The name an `import * as` binds: a [`Binding::Definition`] whose members are what the module exports.
    Namespace,
    /// A function a block outside every body declares, the span reaching over each block that declares the name, which
    /// only Annex B.3.3 makes the module's name, in a script that is not strict code: a [`Binding::Definition`] there,
    /// and in a module a binding of those blocks alone.
    Script(Span),
}

// constraint: a binding lives until the innermost scope around its declaration ends — a function, a block, a catch
// clause, a loop, a `switch` — so bindings close in the order they opened and each restores the one it shadowed; a
// `var` is held to its block too, so a call after the block keeps the name, a miss rather than a wrong empty receiver;
// a binding of the module's top level never closes, so nothing records it
struct Declared {
    name: Range<usize>,
    until: usize,
    shadowed: Option<Binding>,
}

struct Emitter<'s> {
    source: &'s [u8],
    scopes: Vec<Scope>,
    types: Vec<TypeScope<'s>>,
    decls: Vec<DeclScope>,
    scope_spans: Vec<Range<usize>>,
    function_spans: Vec<Range<usize>>,
    declared: Vec<Declared>,
    locals: Locals<'s>,
    literals: Literals<'s>,
    closures: Closures,
    bindings: HashMap<&'s [u8], Binding>,
    /// What each name the module declares or imports at its top level stands for, wherever in the file a use spells it.
    module_bindings: HashMap<&'s [u8], Binding>,
    /// The span of each type alias and interface the module declares at its top level, by its name.
    type_declarations: HashMap<&'s [u8], Range<usize>>,
    /// The receiver each value a call initializes or a union annotates spells, by the index its [`Held::Receiver`]
    /// carries.
    receivers: Vec<String>,
    exported_ids: (Option<usize>, Option<usize>),
    exported_names: Vec<String>,
    /// The end of the `declare global` block the walk is in, whose declarations every file sees.
    global_until: usize,
    file_is_generated: bool,
    /// The flavor of the code the walk reads, which says whether it counts what a call passes and a definition takes.
    flavor: Flavor,
    parameter_calls: bool,
    /// Whether a statement makes the file a module `module.exports` hands out, were it JavaScript.
    commonjs: bool,
    /// The index in the extraction's uses of each use a [`Binding::Script`] binds.
    script_uses: Vec<usize>,
    overloads: OverloadRun,
    raw: RawExtraction,
}

impl<'s> Emitter<'s> {
    fn new(source: &'s [u8], file_is_generated: bool, flavor: Flavor) -> Self {
        Self {
            source,
            scopes: Vec::new(),
            types: Vec::new(),
            decls: Vec::new(),
            scope_spans: Vec::new(),
            function_spans: Vec::new(),
            declared: Vec::new(),
            locals: Locals::default(),
            literals: Literals::default(),
            closures: Closures::default(),
            bindings: HashMap::new(),
            module_bindings: HashMap::new(),
            type_declarations: HashMap::new(),
            receivers: Vec::new(),
            exported_ids: (None, None),
            exported_names: Vec::new(),
            global_until: 0,
            file_is_generated,
            flavor,
            parameter_calls: false,
            commonjs: false,
            script_uses: Vec::new(),
            overloads: OverloadRun::default(),
            raw: RawExtraction::default(),
        }
    }

    fn handle(&mut self, node: Node<'_>) {
        self.close_scopes(node.start_byte());
        let caller = self.scopes.last().map_or(FILE_SCOPE, |scope| scope.id);

        match node.kind() {
            "function_declaration" | "generator_function_declaration" => {
                let id = self.function_declaration(node);
                self.declare_function(node, id);
            }
            "method_definition" => self.method_definition(node),
            "function_expression" | "generator_function" | "arrow_function" => {
                self.closures.open(node);
                self.declare_parameters(node);
                self.anonymous_function(node, caller);
            }
            "class_declaration" | "abstract_class_declaration" => self.class_declaration(node),
            "class_static_block" => self.static_block(node),
            "statement_block" | "switch_body" | "for_statement" | "catch_clause"
            | "for_in_statement" => {
                self.open_scope(node);
            }
            "interface_declaration" => self.type_with_members(node, SymbolKind::Interface),
            "internal_module" | "module" => self.type_with_members(node, SymbolKind::Namespace),
            "ambient_declaration" if child_nodes(node).any(|child| child.kind() == "global") => {
                self.global_until = node.end_byte();
            }
            "class" => self.class_expression(node),
            "type_alias_declaration" => {
                self.type_alias(node);
                self.push_type_scope(node);
            }
            "enum_declaration" => {
                self.type_declaration(node, SymbolKind::Enum, Vec::new());
            }
            "lexical_declaration" | "variable_declaration" => self.open_declaration(node),
            "variable_declarator" => {
                let local = self.declarator(node);
                self.declare_declarator(node, local);
            }
            "pair" => self.pair_function(node),
            "field_definition" | "public_field_definition" => self.class_field(node),
            "required_parameter" | "optional_parameter" => self.parameter_property(node),
            "method_signature" => {
                let id = self.named_symbol(
                    node,
                    SymbolKind::Method,
                    is_member_exported(node, self.source),
                );
                self.overload_member(node, id, CallableRole::Declaration);
            }
            "abstract_method_signature" => {
                self.named_symbol(
                    node,
                    SymbolKind::Method,
                    is_member_exported(node, self.source),
                );
            }
            "property_signature" => self.property_signature(node),
            "function_signature" => {
                let id = self.named_symbol(node, SymbolKind::Function, self.is_export_target(node));
                self.overload_member(node, id, CallableRole::Declaration);
            }
            "jsx_opening_element" | "jsx_self_closing_element" => self.jsx_call(node, caller),
            "new_expression" => self.new_call(node, caller),
            "call_expression" => self.call(node, caller),
            "member_expression" => self.member_use(node, caller),
            // constraint: an object literal's function is no member of the class or namespace around the literal
            "object" => {
                if self.enclosing_type().is_some() {
                    self.push_type_barrier(node);
                }
                self.literal_keys(node, caller);
            }
            "assignment_expression" if !self.commonjs => {
                self.commonjs = writes_an_export(node, self.source);
            }
            "export_statement" => self.export_statement(node),
            "import_statement" => self.import_statement(node),
            kind if names_a_value(kind) => self.value_use(node, caller),
            _ => {}
        }
    }

    fn open_declaration(&mut self, declaration: Node<'_>) {
        self.decls.push(DeclScope {
            end: declaration.end_byte(),
            kind: declarator_kind(declaration),
            exported: self.is_export_target(declaration),
        });
    }

    // constraint: a body runs once the module has run its top level, so it reads a value the module declares or
    // imports after the body as well as before it
    fn hoist(&mut self, program: Node<'_>) {
        let declarations = named_child_nodes(program).filter_map(|statement| {
            if statement.kind() == "export_statement" {
                statement.child_by_field_name("declaration")
            } else {
                Some(statement)
            }
        });
        let (mut statements, mut strict) = (Vec::new(), None);
        for declaration in declarations {
            match declaration.kind() {
                "lexical_declaration" | "variable_declaration" => named_child_nodes(declaration)
                    .for_each(|declarator| self.declare_declarator(declarator, None)),
                "import_statement" => self.declare_imported(declaration, usize::MAX),
                "function_declaration"
                | "generator_function_declaration"
                | "class_declaration"
                | "abstract_class_declaration" => self.declare_module_name(declaration),
                "type_alias_declaration" | "interface_declaration" => {
                    self.declare_type_name(declaration);
                }
                kind if BLOCK_STATEMENTS.contains(&kind) => {
                    statements.push(declaration);
                    self.hoist_blocks(&mut statements, program, &mut strict);
                }
                _ => {}
            }
        }
        self.module_bindings = std::mem::take(&mut self.bindings);
    }

    // constraint: a `var` that a block outside every body declares belongs to the module, and in a script that is not
    // strict code so does a function the block declares, as ECMAScript's Annex B.3.3 scopes it; a `let`, a `const` and
    // a class stay the block's. Only a path makes some files modules, and the walk sees none, so such a function that
    // no other top-level declaration names binds outside its block as a script's alone
    fn hoist_blocks<'t>(
        &mut self,
        statements: &mut Vec<Node<'t>>,
        program: Node<'t>,
        strict: &mut Option<bool>,
    ) {
        while let Some(statement) = statements.pop() {
            match statement.kind() {
                "variable_declaration" => named_child_nodes(statement)
                    .for_each(|declarator| self.declare_declarator(declarator, None)),
                "for_in_statement" => statements.extend(self.hoist_for_in(statement)),
                "function_declaration" | "generator_function_declaration"
                    if !*strict.get_or_insert_with(|| is_strict(program, self.source)) =>
                {
                    self.declare_script_function(statement);
                }
                kind if BLOCK_STATEMENTS.contains(&kind) => {
                    statements.extend(named_child_nodes(statement).rev());
                }
                _ => {}
            }
        }
    }

    fn hoist_for_in<'t>(&mut self, for_in: Node<'t>) -> Option<Node<'t>> {
        if let Some(left) = declared_var(for_in) {
            self.declare_pattern(left, usize::MAX, Binding::Module);
        }
        for_in.child_by_field_name("body")
    }

    // constraint: a `var` outside every body and namespace is the module's value inside its block too, as the hoist
    // made it for the rest of the file
    fn value_binding(&self, is_var: bool) -> ValueBinding {
        if is_var && self.function_spans.is_empty() && self.types.is_empty() {
            Binding::Module
        } else {
            Binding::Value
        }
    }

    fn close_scopes(&mut self, start: usize) {
        while self.scopes.last().is_some_and(|scope| scope.end <= start) {
            self.scopes.pop();
        }
        while self.types.last().is_some_and(|scope| scope.end <= start) {
            self.types.pop();
        }
        while self.decls.last().is_some_and(|scope| scope.end <= start) {
            self.decls.pop();
        }
        while self
            .scope_spans
            .last()
            .is_some_and(|span| span.end <= start)
        {
            self.scope_spans.pop();
        }
        let in_a_function = !self.function_spans.is_empty();
        while self
            .function_spans
            .last()
            .is_some_and(|span| span.end <= start)
        {
            self.function_spans.pop();
        }
        if in_a_function && self.function_spans.is_empty() {
            self.locals.settle(&mut self.raw);
        }
        while let Some(closed) = self.declared.pop_if(|declared| declared.until <= start) {
            let name = &self.source[closed.name];
            match closed.shadowed {
                Some(binding) => self.bindings.insert(name, binding),
                None => self.bindings.remove(name),
            };
        }
    }

    fn scope_end(&self) -> usize {
        self.scope_spans.last().map_or(usize::MAX, |span| span.end)
    }

    // constraint: a catch clause binds its parameter and a `for … in` or `for … of` with a `let`, `const` or `var`
    // binds its left side, each for the statement alone
    fn open_scope(&mut self, node: Node<'_>) {
        self.scope_spans.push(node.byte_range());
        let bound = match node.kind() {
            "catch_clause" => node.child_by_field_name("parameter"),
            "for_in_statement" if node.child_by_field_name("kind").is_some() => {
                node.child_by_field_name("left")
            }
            _ => None,
        };
        if let Some(bound) = bound {
            let value = self.value_binding(declared_var(node).is_some());
            self.declare_pattern(bound, node.end_byte(), value);
        }
    }

    fn declare(&mut self, name: Range<usize>, until: usize, binding: Binding) {
        let binding = match binding {
            Binding::Value(typed) if until == usize::MAX => Binding::Module(typed),
            binding => binding,
        };
        let source = self.source;
        let shadowed = self.bindings.insert(&source[name.clone()], binding);
        if until != usize::MAX {
            self.declared.push(Declared {
                name,
                until,
                shadowed,
            });
        }
    }

    fn declare_module_name(&mut self, declaration: Node<'_>) {
        if let Some(name) = declaration.child_by_field_name("name") {
            self.declare(name.byte_range(), usize::MAX, Binding::Definition);
        }
    }

    fn declare_script_function(&mut self, declaration: Node<'_>) {
        if let Some(name) = declaration.child_by_field_name("name") {
            let declared = self.bindings.get(&self.source[name.byte_range()]);
            let binding = match (declaration.parent(), declared) {
                (Some(block), None) => Binding::Script((block.start_byte(), block.end_byte())),
                (Some(block), Some(&Binding::Script((start, end)))) => {
                    Binding::Script((start.min(block.start_byte()), end.max(block.end_byte())))
                }
                _ => Binding::Definition,
            };
            self.declare(name.byte_range(), usize::MAX, binding);
        }
    }

    fn declare_type_name(&mut self, declaration: Node<'_>) {
        if let Some(name) = declaration.child_by_field_name("name") {
            let source = self.source;
            (self.type_declarations).insert(&source[name.byte_range()], declaration.byte_range());
        }
    }

    // constraint: a class at the module's top level keeps the binding the hoist gave it, which a value taken of the
    // name uses; one in a nearer scope is a type binding of that scope
    fn class_declaration(&mut self, node: Node<'_>) {
        if let Some(name) = node.child_by_field_name("name")
            && self.scope_end() != usize::MAX
        {
            self.declare(name.byte_range(), self.scope_end(), Binding::Type);
        }
        let id = self.type_declaration(node, SymbolKind::Class, parents(node, self.source));
        self.push_type_scope(node);
        if let Some(id) = id {
            self.scopes.push(Scope::spanning(node, node, id, Some(id)));
        }
        self.declare_fields(node);
    }

    fn class_expression(&mut self, class: Node<'_>) {
        let own_name = class.child_by_field_name("name");
        if let Some(name) = own_name {
            self.declare(name.byte_range(), class.end_byte(), Binding::Type);
        }
        let Some(written) = bound_class_name(class, self.source) else {
            self.push_type_scope(class);
            self.declare_fields(class);
            return;
        };
        let name = own_name.map_or(written, |name| text(name, self.source));
        let mut symbol = self.unowned(name.clone(), SymbolKind::Class, class);
        symbol.parents = parents(class, self.source);
        let id = self.raw.push_symbol(symbol);
        self.types.push(TypeScope {
            end: class.end_byte(),
            owner: Some(name),
            fields: None,
        });
        self.scopes
            .push(Scope::spanning(class, class, id, Some(id)));
        self.declare_fields(class);
    }

    // constraint: a function declared inside a function body is a local of its scope, before its declaration too,
    // while one at module or namespace level keeps its name, because TypeScript merges it with a namespace of that name
    fn declare_function(&mut self, function: Node<'_>, id: Option<SymbolId>) {
        if !self.function_spans.is_empty()
            && let (Some(name), Some(id)) = (function.child_by_field_name("name"), id)
        {
            self.raw.local_symbols.push(id);
            if let Some(scope) = self.scope_spans.last() {
                let source = self.source;
                (self.locals).declare(&source[name.byte_range()], scope.clone(), id);
            }
            self.declare(
                name.byte_range(),
                self.scope_end(),
                Binding::Local(id, None),
            );
        }
        self.declare_parameters(function);
    }

    // constraint: the name of a named function expression is a value of its own body
    fn declare_parameters(&mut self, function: Node<'_>) {
        if matches!(
            function.kind(),
            "function_expression" | "generator_function"
        ) && let Some(name) = function.child_by_field_name("name")
        {
            self.declare(name.byte_range(), function.end_byte(), Binding::Value(None));
        }
        self.function_spans.push(function.byte_range());
        self.scope_spans.push(function.byte_range());
        let until = function.end_byte();
        let parameters = (function.child_by_field_name("parameters").into_iter())
            .flat_map(parameters_of)
            .chain(function.child_by_field_name("parameter"));
        let mut context = None;
        for (at, parameter) in parameters.enumerate() {
            let name = untyped_name(parameter);
            if name.is_some() && context.is_none() {
                let contextual = self.contextual_parameters(function);
                context = Some(contextual.map(|list| parameters_of(list).skip(at)));
            }
            let slot = context.as_mut().and_then(|rest| rest.as_mut()?.next());
            let written = if name.is_some() {
                slot
            } else {
                Some(parameter)
            };
            let name = name.or_else(|| parameter_name(parameter));
            if let Some(name) = name {
                let held = written.and_then(|written| self.annotated(written));
                self.declare(name.byte_range(), until, Binding::Parameter(held));
            } else {
                self.declare_pattern(parameter, until, Binding::Parameter);
            }
        }
    }

    // constraint: a declarator whose value is a class expression binds the class, whose static members a call on the
    // name reaches, so it is a type binding that shadows a value of that name; one that takes a `require` binds as an
    // import does; one that declares `local` binds that local
    fn declare_declarator(&mut self, declarator: Node<'_>, local: Option<SymbolId>) {
        if binds_a_require(declarator, self.source) {
            self.declare_imported(declarator, self.scope_end());
            return;
        }
        let Some(name) = declarator.child_by_field_name("name") else {
            return;
        };
        let binds_a_class = declarator
            .child_by_field_name("value")
            .is_some_and(|value| value.kind() == "class");
        if binds_a_class && name.kind() == "identifier" {
            self.declare(name.byte_range(), self.scope_end(), Binding::Type);
            return;
        }
        let is_var = declarator
            .parent()
            .is_some_and(|declaration| declaration.kind() == "variable_declaration");
        let value = self.value_binding(is_var);
        if name.kind() == "identifier" {
            let held = self.held_by(declarator);
            let binding = local.map_or_else(|| value(held), |id| Binding::Local(id, held));
            let spans = if is_var {
                &self.function_spans
            } else {
                &self.scope_spans
            };
            if let (Some(id), Some(scope)) = (local, spans.last()) {
                let source = self.source;
                (self.locals).declare(&source[name.byte_range()], scope.clone(), id);
            }
            self.declare(name.byte_range(), self.scope_end(), binding);
        } else {
            self.declare_pattern(name, self.scope_end(), value);
        }
    }

    fn held_by(&mut self, declarator: Node<'_>) -> Option<Held> {
        let annotation = declarator.child_by_field_name("type");
        let value = declarator.child_by_field_name("value");
        annotation
            .and_then(|annotation| self.held_type(annotation))
            .map(Held::Type)
            .or_else(|| self.constructed_type(value?).map(Held::Constructed))
            .or_else(|| {
                if let Some(literal) = value.filter(|value| value.kind() == "object") {
                    return Some(Held::Literal(literal.start_byte()));
                }
                // constraint: the call that initializes a value annotated with an alias of its arguments' members often
                // returns such an alias too, whose name would take every method of the arguments from the value
                if annotation.is_some_and(|annotation| self.writes_an_alias(annotation)) {
                    return None;
                }
                let receiver = annotation
                    .and_then(|annotation| self.spelled_union(annotation))
                    .or_else(|| self.returned_path(value?))?;
                Some(self.held_through(receiver))
            })
    }

    fn held_through(&mut self, receiver: String) -> Held {
        self.receivers.push(receiver);
        Held::Receiver(self.receivers.len() - 1)
    }

    // constraint: a pattern binds its identifiers and its shorthand properties; a property key, a default value and a
    // type annotation bind nothing
    fn declare_pattern(&mut self, pattern: Node<'_>, until: usize, value: ValueBinding) {
        let mut waiting = Vec::new();
        let mut next = Some(pattern);
        while let Some(pattern) = next.take().or_else(|| waiting.pop()) {
            let inner = |field| pattern.child_by_field_name(field);
            match pattern.kind() {
                "identifier" | "shorthand_property_identifier_pattern" => {
                    self.declare(pattern.byte_range(), until, value(None));
                }
                "required_parameter" | "optional_parameter" => waiting.extend(inner("pattern")),
                "assignment_pattern" | "object_assignment_pattern" => {
                    waiting.extend(inner("left"));
                }
                "pair_pattern" => waiting.extend(inner("value")),
                "formal_parameters" | "object_pattern" | "array_pattern" | "rest_pattern" => {
                    waiting.extend(named_child_nodes(pattern).rev());
                }
                _ => {}
            }
        }
    }

    fn function_declaration(&mut self, node: Node<'_>) -> Option<SymbolId> {
        let id = self.named_symbol(node, SymbolKind::Function, self.is_export_target(node));
        self.overload_member(node, id, CallableRole::Definition);
        if let Some(id) = id {
            self.scopes.push(Scope::spanning(node, node, id, None));
        }
        self.push_type_barrier(node);
        id
    }

    fn method_definition(&mut self, node: Node<'_>) {
        self.declare_parameters(node);
        let (kind, exported) = if self.enclosing_type().is_some() {
            (SymbolKind::Method, is_member_exported(node, self.source))
        } else {
            (SymbolKind::Function, false)
        };
        let id = self.named_symbol(node, kind, exported);
        self.overload_member(node, id, CallableRole::Definition);
        if let Some(id) = id {
            let literal = node.parent().filter(|parent| parent.kind() == "object");
            if let Some(literal) = literal {
                self.raw.local_symbols.push(id);
                self.literal_accessor(node, literal, id);
            } else {
                self.enter_member(node, declares_its_this(node));
            }
            let this_of = literal.is_none().then_some(id);
            self.scopes.push(Scope::spanning(node, node, id, this_of));
        }
        self.push_type_barrier(node);
    }

    // constraint: an object literal's `get` and `set` of one name define one accessor property of the object (ecma262
    // spec.html:24581-24609), the member TypeScript's object literal type holds under that name (checker.ts:33691)
    fn literal_accessor(&mut self, method: Node<'_>, literal: Node<'_>, id: SymbolId) {
        let Some(name) = (method.child_by_field_name("name"))
            .filter(|name| name.kind() == "property_identifier")
        else {
            return;
        };
        let Some(word) = child_nodes(method).find(|word| matches!(word.kind(), "get" | "set"))
        else {
            return;
        };
        let property = (literal.start_byte(), &self.source[name.byte_range()]);
        self.literals.declare(property, word.kind() == "set", id);
    }

    // constraint: a function expression no name binds opens a scope of the caller around it, for `this`, so the
    // caller's own code starts where the first of the innermost scopes of its id starts
    fn in_closure(&mut self, node: Node<'_>) -> bool {
        let caller = (self.scopes.last())
            .map(|scope| scope.id)
            .filter(|&caller| caller != FILE_SCOPE);
        let holder = (self.scopes.iter().rev())
            .take_while(|scope| Some(scope.id) == caller)
            .last();
        match holder {
            Some(scope) => self.closures.hold(node.start_byte(), scope.function_start),
            None => self.closures.hold_any(node.start_byte()),
        }
    }

    fn anonymous_function(&mut self, node: Node<'_>, caller: SymbolId) {
        let bound =
            (self.scopes.last()).is_some_and(|scope| scope.function_start == node.start_byte());
        if node.kind() != "arrow_function" && !bound {
            self.scopes.push(Scope::spanning(node, node, caller, None));
        }
        self.push_type_barrier(node);
    }

    /// Declares an alias, with the types it names as its value type: `| ?` for `any`, and none for any other type that
    /// has no name to give.
    fn type_alias(&mut self, node: Node<'_>) {
        let named = node.child_by_field_name("value").and_then(|value| {
            if &self.source[value.byte_range()] == b"any" {
                return Some("| ?".to_owned());
            }
            self.spelled_union(value).filter(|union| union != "|")
        });
        let alias = self.type_declaration(node, SymbolKind::TypeAlias, Vec::new());
        if let (Some(alias), Some(named)) = (alias, named) {
            self.raw.symbols[alias.0 as usize].value_types = vec![named];
        }
    }

    fn type_with_members(&mut self, node: Node<'_>, kind: SymbolKind) {
        self.type_declaration(node, kind, parents(node, self.source));
        self.push_type_scope(node);
    }

    fn type_declaration(
        &mut self,
        node: Node<'_>,
        kind: SymbolKind,
        parents: Vec<String>,
    ) -> Option<SymbolId> {
        let name = node.child_by_field_name("name")?;

        let mut symbol = self.member(type_name(name, self.source), kind, node);
        symbol.parents = parents;
        symbol.exported = self.is_export_target(node);
        Some(self.raw.push_symbol(symbol))
    }

    // constraint: a variable, a constant or a function a body declares is local to it, as a class value is not: no use
    // binds a local, and a call binds a local only as a local call, which the walk records for a variable's name alone,
    // where it is written or, for a call before the declaration, once the top-level function around it ends
    fn declarator(&mut self, node: Node<'_>) -> Option<SymbolId> {
        let name = node
            .child_by_field_name("name")
            .filter(|name| name.kind() == "identifier")?;

        let (exported, kind) = (self.decls.last()).map_or((false, SymbolKind::Variable), |decl| {
            (decl.exported, decl.kind)
        });
        let name = text(name, self.source);
        let value = node.child_by_field_name("value");
        let function = value.and_then(|value| function_value(value, self.source));

        let mut symbol = self.member(
            name,
            if function.is_some() {
                SymbolKind::Function
            } else {
                kind
            },
            node,
        );
        symbol.exported = exported;
        symbol.signature =
            function.and_then(|function| signature_from(node.start_byte(), function, self.source));
        symbol.value_types =
            function.map_or_else(Vec::new, |function| self.returned_type(function));
        if node.child_by_field_name("type").is_none() {
            self.count_parameters(&mut symbol, value.filter(|&value| Some(value) == function));
        }
        let id = self.raw.push_symbol(symbol);

        if let (Some(value), Some(function)) = (value, function) {
            let this_of = self.lexical_this(function);
            self.scopes
                .push(Scope::spanning(value, function, id, this_of));
            if self.function_spans.is_empty() {
                return None;
            }
            self.raw.local_symbols.push(id);
            return Some(id);
        }
        if let Some(class) = value.filter(|value| value.kind() == "class") {
            self.scopes
                .push(Scope::spanning(class, class, id, Some(id)));
            return None;
        }
        if self.function_spans.is_empty() {
            return None;
        }
        self.raw.local_symbols.push(id);
        Some(id)
    }

    fn pair_function(&mut self, node: Node<'_>) {
        let Some(value) = node.child_by_field_name("value") else {
            return;
        };
        let Some(function) = function_value(value, self.source) else {
            return;
        };
        let Some(name) = key_name(node, self.source) else {
            return;
        };

        let mut symbol = self.unowned(name, SymbolKind::Function, node);
        symbol.signature = signature_from(node.start_byte(), function, self.source);
        if !typed_by_its_literal(node) {
            self.count_parameters(&mut symbol, Some(value).filter(|&value| value == function));
        }
        let id = self.raw.push_symbol(symbol);
        self.raw.local_symbols.push(id);
        let this_of = self.lexical_this(function);
        self.scopes
            .push(Scope::spanning(value, function, id, this_of));
    }

    fn static_block(&mut self, block: Node<'_>) {
        self.enter_member(block, false);
        self.push_type_barrier(block);
    }

    fn class_field(&mut self, node: Node<'_>) {
        let function = self.function_held_by(node);
        let Some(id) = self.field_symbol(node, function) else {
            return;
        };
        let has_own_this =
            function.is_some_and(|(_, function)| function.kind() != "arrow_function");
        self.enter_member(node, has_own_this);
        if let Some((value, function)) = function {
            self.scopes
                .push(Scope::spanning(value, function, id, Some(id)));
        }
    }

    // constraint: the property is a member of the class, whose name the constructor's barrier hides, and a function
    // expression it defaults to has a `this` of its own
    fn parameter_property(&mut self, parameter: Node<'_>) {
        if !self.is_a_parameter_property(parameter) {
            return;
        }
        let function = self.function_held_by(parameter);
        let barrier = self.types.pop();
        let declared = self.field_symbol(parameter, function);
        self.types.extend(barrier);
        if let (Some(id), Some((value, function))) = (declared, function) {
            let this_of = (function.kind() == "arrow_function").then_some(id);
            self.scopes
                .push(Scope::spanning(value, function, id, this_of));
        }
    }

    /// The value that initializes `field` and the function in it, where it holds one.
    fn function_held_by<'t>(&self, field: Node<'t>) -> Option<(Node<'t>, Node<'t>)> {
        let value = field.child_by_field_name("value")?;
        Some((value, function_value(value, self.source)?))
    }

    fn field_symbol(
        &mut self,
        node: Node<'_>,
        held: Option<(Node<'_>, Node<'_>)>,
    ) -> Option<SymbolId> {
        let name = text(field_name(node)?, self.source);
        if name.is_empty() {
            return None;
        }

        let function = held.map(|(_, function)| function);
        let kind = if function.is_some() {
            SymbolKind::Method
        } else {
            SymbolKind::Field
        };

        let mut symbol = self.member(name, kind, node);
        symbol.exported = is_member_exported(node, self.source);
        symbol.signature =
            function.and_then(|function| signature_from(node.start_byte(), function, self.source));
        symbol.value_types = function.map_or_else(
            || self.held_types(node),
            |function| self.returned_type(function),
        );
        if node.child_by_field_name("type").is_none() {
            let itself = held.filter(|(value, function)| value == function);
            self.count_parameters(&mut symbol, itself.and(function));
        }
        Some(self.raw.push_symbol(symbol))
    }

    /// The value type of the field `declaration` declares in a class: the types a call on the field of `this` records,
    /// and none for the path of a call that initializes it.
    fn held_types(&self, declaration: Node<'_>) -> Vec<String> {
        (self.types.last().and_then(|scope| scope.fields.as_ref()))
            .zip(field_name(declaration))
            .and_then(|(fields, name)| {
                let name = std::str::from_utf8(&self.source[name.byte_range()]).ok()?;
                let field = (side_of(declaration), trim_quotes(name).as_bytes());
                fields.held.get(&field)
            })
            .map(|&held| self.held_receiver(held))
            .filter(|held| held.starts_with("| "))
            .into_iter()
            .collect()
    }

    fn property_signature(&mut self, node: Node<'_>) {
        let Some(name) = node.child_by_field_name("name") else {
            return;
        };
        let annotation = node.child_by_field_name("type");
        let kind = if annotation.is_some_and(is_function_type) {
            SymbolKind::Method
        } else {
            SymbolKind::Field
        };

        let mut symbol = self.member(text(name, self.source), kind, node);
        symbol.exported = is_member_exported(node, self.source);
        symbol.signature = signature(node, self.source);
        symbol.value_types = annotation
            .and_then(|annotation| self.spelled_union(annotation))
            .filter(|union| union != "|")
            .into_iter()
            .collect();
        let function_type = annotation
            .and_then(|annotation| annotation.named_child(0))
            .filter(|written| written.kind() == "function_type");
        self.count_parameters(&mut symbol, function_type);
        self.raw.push_symbol(symbol);
    }

    fn named_symbol(
        &mut self,
        node: Node<'_>,
        kind: SymbolKind,
        exported: bool,
    ) -> Option<SymbolId> {
        let name = text(node.child_by_field_name("name")?, self.source);

        let mut symbol = self.member(name, kind, node);
        symbol.exported = exported;
        symbol.signature = signature(node, self.source);
        symbol.value_types = self.returned_type(node);
        if !typed_by_its_literal(node) {
            self.count_parameters(&mut symbol, Some(node));
        }
        Some(self.raw.push_symbol(symbol))
    }

    fn count_parameters(&self, symbol: &mut Symbol, function: Option<Node<'_>>) {
        if let Some(taken) = function
            .filter(|_| self.flavor.counts_arguments())
            .and_then(arguments::taken)
        {
            arguments::count(symbol, taken);
        }
    }

    fn overload_member(&mut self, node: Node<'_>, symbol: Option<SymbolId>, role: CallableRole) {
        if self.overloads.covers(node) {
            return;
        }
        let name = |id: SymbolId| self.raw.symbols[id.0 as usize].name.as_str();
        let first = self.overloads.signatures.first().copied();
        let continues =
            (symbol.zip(first)).is_some_and(|(member, first)| name(member) == name(first));
        if !continues {
            self.overloads.signatures.clear();
        }
        let Some(symbol) = symbol else {
            return;
        };

        match role {
            CallableRole::Declaration => {
                self.overloads.signatures.push(symbol);
                self.overloads.end = node.end_byte();
            }
            // constraint: a call of an overloaded function checks against its overload signatures alone, not the
            // implementation that follows them (checker.ts:16374-16380), so the implementation takes what they take
            CallableRole::Definition if continues => {
                let symbols = &mut self.raw.symbols;
                let (fewest, most) = (self.overloads.signatures.iter())
                    .map(|id| &symbols[id.0 as usize])
                    .fold((u8::MAX, 0), |(fewest, most), signature| {
                        (
                            fewest.min(signature.fewest_arguments),
                            most.max(signature.most_arguments),
                        )
                    });
                let definition = &mut symbols[symbol.0 as usize];
                (definition.fewest_arguments, definition.most_arguments) = (fewest, most);
                let key = symbol.0.to_string();
                let declarations = (self.overloads.signatures.drain(..)).map(|declaration| {
                    Callable::new(declaration, key.clone(), CallableRole::Declaration)
                });
                self.raw.callables.extend(declarations);
                self.raw.callables.push(Callable::new(symbol, key, role));
            }
            CallableRole::Definition => {}
        }
    }

    fn lexical_this(&self, function: Node<'_>) -> Option<SymbolId> {
        (function.kind() == "arrow_function")
            .then(|| self.scopes.last()?.this_of)
            .flatten()
    }

    fn push_type_scope(&mut self, node: Node<'_>) {
        let owner = node.child_by_field_name("name").map_or_else(
            || self.anonymous_class_name(node),
            |name| {
                let name = type_name(name, self.source);
                Some(if node.kind() == "class" {
                    name
                } else {
                    self.qualified(&name)
                })
            },
        );
        self.types.push(TypeScope {
            end: node.end_byte(),
            owner,
            fields: None,
        });
    }

    // constraint: a constructor's parameter with an accessibility modifier, `readonly` or `override` declares a
    // property of the class (binder.ts:3703-3706, types.ts:896), and its default reads the parameters before it. A
    // field's initializer reads those properties and the fields above it, by the `this` of its side
    fn declare_fields(&mut self, class: Node<'_>) {
        let Some(body) =
            (class.child_by_field_name("body")).filter(|body| body.kind() == "class_body")
        else {
            return;
        };
        if let Some(scope) = self.types.last_mut() {
            scope.fields = Some(Fields::default());
        }
        for method in named_child_nodes(body) {
            if method.kind() != "method_definition" || !self.is_constructor(method) {
                continue;
            }
            let mut properties = (method.child_by_field_name("parameters").into_iter())
                .flat_map(parameters_of)
                .filter(|&parameter| declares_a_property(parameter))
                .peekable();
            if properties.peek().is_some() {
                self.declare_parameters(method);
                properties.for_each(|parameter| self.declare_field(parameter));
                self.close_scopes(method.end_byte());
            }
        }
        for member in named_child_nodes(body) {
            if matches!(
                member.kind(),
                "field_definition" | "public_field_definition"
            ) {
                self.declare_field(member);
            }
        }
    }

    // constraint: a field holds the type its annotation spells, and that of its initializer only without one
    // (checker.ts:11844, getTypeForVariableLikeDeclaration). A `new` stands as an annotation of its class, since a path
    // that reaches no type of the graph binds by the name of the method alone
    fn declare_field(&mut self, declaration: Node<'_>) {
        let held = if declaration.child_by_field_name("type").is_some() {
            self.annotated(declaration)
        } else if let Some(constructor) = constructor_of(declaration) {
            self.constructed_by(constructor)
        } else {
            self.enter_member(declaration, false);
            self.held_by(declaration)
        };
        let source = self.source;
        if let (Some(name), Some(held)) = (field_name(declaration), held)
            && let Ok(name) = std::str::from_utf8(&source[name.byte_range()])
            && let Some(fields) = self
                .types
                .last_mut()
                .and_then(|scope| scope.fields.as_mut())
        {
            (fields.held).insert((side_of(declaration), trim_quotes(name).as_bytes()), held);
        }
    }

    // constraint: a name the file neither declares nor imports is a global's, whatever class of the name another module
    // exports, and one it declares as a value names no class the walk can tell
    /// What a field holds that a `new` on `constructor` initializes: no type of the tree where the file shows none.
    fn constructed_by(&mut self, constructor: Node<'_>) -> Option<Held> {
        let first = &self.source[named_from(constructor)?.byte_range()];
        let names_a_class = matches!(
            self.binding(first),
            Some(Binding::Type | Binding::Definition | Binding::Namespace)
        );
        Some(if names_a_class {
            Held::Type((constructor.start_byte(), constructor.end_byte()))
        } else {
            self.held_through("|".to_owned())
        })
    }

    // constraint: `this` is the class in a static member and its instance in any other, past the member's name, as its
    // decorators and a computed name take the `this` around the class. A `this` parameter gives a method another, and a
    // function expression a field holds has that of its context (checker.ts:31488-31520,
    // tryGetThisTypeAt, :31884-31934, getContextualThisParameterType)
    fn enter_member(&mut self, member: Node<'_>, has_own_this: bool) {
        if let Some(fields) = self
            .types
            .last_mut()
            .and_then(|scope| scope.fields.as_mut())
        {
            let start =
                member_name(member).map_or_else(|| member.start_byte(), |name| name.end_byte());
            fields.this = (!has_own_this).then(|| (start..member.end_byte(), side_of(member)));
        }
    }

    fn is_a_parameter_property(&self, parameter: Node<'_>) -> bool {
        declares_a_property(parameter)
            && (parameter.parent())
                .and_then(|parameters| parameters.parent())
                .filter(|&method| {
                    method.kind() == "method_definition" && self.is_constructor(method)
                })
                .and_then(|constructor| constructor.parent())
                .is_some_and(|body| body.kind() == "class_body")
    }

    fn is_constructor(&self, method: Node<'_>) -> bool {
        member_name(method).is_some_and(|name| &self.source[name.byte_range()] == b"constructor")
    }

    fn anonymous_class_name(&self, class: Node<'_>) -> Option<String> {
        if self.is_export_target(class) {
            return Some("default".to_owned());
        }
        let declarator = class
            .parent()
            .filter(|parent| parent.kind() == "variable_declarator")?;
        let name = declarator.child_by_field_name("name")?;
        (name.kind() == "identifier" && declarator.child_by_field_name("value") == Some(class))
            .then(|| self.qualified(&text(name, self.source)))
    }

    fn push_type_barrier(&mut self, node: Node<'_>) {
        self.types.push(TypeScope {
            end: node.end_byte(),
            owner: None,
            fields: None,
        });
    }

    fn enclosing_type(&self) -> Option<&str> {
        self.types.last().and_then(|scope| scope.owner.as_deref())
    }

    fn qualified(&self, name: &str) -> String {
        self.enclosing_type()
            .map_or_else(|| name.to_owned(), |owner| format!("{owner}.{name}"))
    }

    // constraint: TypeScript declares what a `declare global` block holds in the global scope, which every file sees
    fn is_export_target(&self, node: Node<'_>) -> bool {
        let id = Some(node.id());
        self.exported_ids.0 == id
            || self.exported_ids.1 == id
            || node.start_byte() < self.global_until
    }

    fn member(&self, name: String, kind: SymbolKind, node: Node<'_>) -> Symbol {
        let mut symbol = self.unowned(name, kind, node);
        if let Some(owner) = self.enclosing_type() {
            symbol.qualified_name = format!("{owner}.{}", symbol.name);
            symbol.owner = Some(owner.to_owned());
        }
        symbol
    }

    fn unowned(&self, name: String, kind: SymbolKind, node: Node<'_>) -> Symbol {
        let mut symbol = Symbol::new(name, kind, declaration_start_line(node), end_line(node));
        symbol.bytes = bytes(node);
        symbol.flags = SymbolFlags::empty().with_generated(self.file_is_generated);
        symbol
    }
}

fn side_of(member: Node<'_>) -> Side {
    if child_nodes(member).any(|child| child.kind() == "static") {
        Side::Static
    } else {
        Side::Instance
    }
}

fn declares_its_this(function: Node<'_>) -> bool {
    (function.child_by_field_name("parameters"))
        .and_then(|parameters| parameters_of(parameters).next())
        .and_then(|first| first.child_by_field_name("pattern"))
        .is_some_and(|pattern| pattern.kind() == "this")
}

/// The name a member of a class body or a constructor's parameter declares a field by.
fn field_name(declaration: Node<'_>) -> Option<Node<'_>> {
    member_name(declaration).or_else(|| parameter_name(declaration))
}

fn declares_a_property(parameter: Node<'_>) -> bool {
    child_nodes(parameter).any(|child| {
        matches!(
            child.kind(),
            "accessibility_modifier" | "override_modifier" | "readonly"
        )
    })
}

fn typed_by_its_literal(member: Node<'_>) -> bool {
    (member.parent())
        .filter(|object| object.kind() == "object")
        .and_then(literal_annotation)
        .is_some()
}

fn key_name(pair: Node<'_>, source: &[u8]) -> Option<String> {
    let key = pair.child_by_field_name("key")?;
    let name = match key.kind() {
        "property_identifier" | "identifier" => text(key, source),
        "string" => trim_quotes(&text(key, source)).to_owned(),
        _ => return None,
    };
    (!name.is_empty()).then_some(name)
}

// constraint: ECMAScript's PropertyDefinitionEvaluation names an anonymous class by its key, and its assignment gives a
// member target no name, so there the written member is the one name the source holds for the class; an identifier
// target binds a declared name, which the declaration's own symbol holds
fn bound_class_name(class: Node<'_>, source: &[u8]) -> Option<String> {
    let binder = class.parent()?;
    match binder.kind() {
        "pair" => key_name(binder, source),
        "assignment_expression" => {
            let member = (binder.child_by_field_name("left"))
                .filter(|left| left.kind() == "member_expression")?;
            Some(text(member.child_by_field_name("property")?, source))
        }
        _ => None,
    }
}
