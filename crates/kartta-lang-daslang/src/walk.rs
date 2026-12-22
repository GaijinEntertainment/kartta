use std::num::NonZeroU16;

use kartta_lang::tree::{child_nodes, line, preorder, signature, text};
use kartta_lang::{
    Access, Banner, CallRef, FILE_SCOPE, ImplementsAssertion, RawDirective, RawExtraction,
    RawReExport, Receiver, Symbol, SymbolFlags, SymbolId, SymbolKind, UseRef,
};
use tree_sitter::{Node, Tree, TreeCursor};

pub(crate) const REQUIRE_FORM: u32 = 0;
pub(crate) const INCLUDE_FORM: u32 = 1;

const BANNER: Banner = Banner::new(&["@generated", "DO NOT EDIT", "Code generated"])
    .with_lines(&["//"])
    .with_block("/*", "*/");

// constraint: the function annotations daslang's runtime defines that only tune how a function compiles or what it
// may do; any other annotation, its own `[export]`, `[init]` or `[run]` or a project's `[es]` or `[console_cmd]`,
// registers the function with what calls it
const COMPILE_HINTS: [&str; 28] = [
    "alias_cmres",
    "arch",
    "cold_path",
    "deprecated",
    "generic",
    "hint",
    "hot_path",
    "hybrid",
    "inline",
    "jit",
    "local_only",
    "never_alias_cmres",
    "never_inline",
    "no_alloc",
    "no_aot",
    "no_env",
    "no_io",
    "no_jit",
    "no_lint",
    "nodiscard",
    "sideeffects",
    "temp_string_result",
    "unsafe_deref",
    "unsafe_heap_collect",
    "unsafe_operation",
    "unsafe_outside_of_for",
    "unsafe_when_not_clone_array",
    "unused_argument",
];

const SELF_MACROS: [&str; 2] = ["class_method", "explicit_const_class_method"];

// constraint: a `query` that passes a block reaches an entity system's native `query` or the `call_macro` of
// `daslib/decs_boost`, never a script function; the name decides because script functions take `[es]` blocks too, and a
// parameter that takes a block can be a typedef another file declares
const BLOCK_QUERY: &str = "query";

pub(crate) fn raw_walk(tree: &Tree, source: &[u8]) -> RawExtraction {
    if !opts_into_gen2(tree.root_node(), source) {
        return RawExtraction::default();
    }

    let mut emitter = Emitter::new(tree, source);
    preorder(tree.root_node(), |node| {
        if node.is_named() {
            emitter.handle(node);
        }
        true
    });

    emitter.raw
}

// constraint: the grammar reads only the second-generation syntax, which a file opts into with a top-level
// `options gen2`; reading the option from the tree rather than the text keeps a commented-out or quoted `options gen2`
// from passing a first-generation file, whose tree would be errors
fn opts_into_gen2(root: Node<'_>, source: &[u8]) -> bool {
    let mut opted_in = false;
    let options = child_nodes(root).filter(|node| node.kind() == "options_declaration");
    for declaration in options {
        match gen2_verdict(declaration, source) {
            Some(false) => return false,
            Some(true) => opted_in = true,
            None => {}
        }
    }

    opted_in
}

fn gen2_verdict(declaration: Node<'_>, source: &[u8]) -> Option<bool> {
    let mut verdict = None;
    let arguments =
        child_nodes(declaration).filter(|argument| argument.kind() == "annotation_argument");
    for argument in arguments {
        let names_gen2 = argument
            .child_by_field_name("name")
            .is_some_and(|name| name.utf8_text(source) == Ok("gen2"));
        if !names_gen2 {
            continue;
        }
        let opted_out = argument.child_by_field_name("value").is_some_and(|value| {
            value.kind() == "constant_boolean" && value.utf8_text(source) == Ok("false")
        });
        if opted_out {
            return Some(false);
        }
        verdict = Some(true);
    }

    verdict
}

#[derive(Clone, Copy)]
struct Scope {
    end: usize,
    id: SymbolId,
}

struct TypeScope {
    end: usize,
    name: String,
}

#[derive(Clone, Copy)]
struct DataMacro {
    first_data: usize,
    splices_run: bool,
}

struct DataSpan {
    start: usize,
    end: usize,
    splices_run: bool,
}

/// A name the compiler finds before a global, as the byte range that spells it, until `end`.
struct Local {
    name: (usize, usize),
    end: usize,
}

/// What the node a variable's parent marks does with it: assigns it, reads and assigns it, or calls it.
#[derive(Clone, Copy)]
enum Mark {
    Written,
    Updated,
    Called,
}

struct Marked {
    id: usize,
    end: usize,
    mark: Mark,
}

/// The ids of the fields the walk asks every `variable`, its parent and every binding for.
struct Fields {
    name: Option<NonZeroU16>,
    left: Option<NonZeroU16>,
    operator: Option<NonZeroU16>,
    subexpression: Option<NonZeroU16>,
    function_call: Option<NonZeroU16>,
    aka: Option<NonZeroU16>,
    variables: Option<NonZeroU16>,
    iterators: Option<NonZeroU16>,
    iterators_aka: Option<NonZeroU16>,
    alias: Option<NonZeroU16>,
}

// constraint: `quote` and the `qmatch*` and `qmacro*` call macros of daScript's `daslib/ast_match` and
// `daslib/templates_boost` read the arguments from `first_data` on as syntax, and none of it runs where it is written;
// in a `qmacro*` argument a splice such as `$e(x)` is the exception, because its expression runs there
fn data_macro(macro_name: &str) -> Option<DataMacro> {
    let (first_data, splices_run) = match macro_name {
        "quote" => (0, false),
        "qmatch" | "qmatch_block" | "qmatch_function" => (1, false),
        "qmacro" | "qmacro_block" | "qmacro_block_to_array" | "qmacro_expr" | "qmacro_type" => {
            (0, true)
        }
        "qmacro_function" | "qmacro_variable" => (1, true),
        "qmacro_method" => (2, true),
        _ => return None,
    };

    Some(DataMacro {
        first_data,
        splices_run,
    })
}

struct Emitter<'a> {
    source: &'a [u8],
    scopes: Vec<Scope>,
    types: Vec<TypeScope>,
    data_spans: Vec<DataSpan>,
    blocks: Vec<usize>,
    locals: Vec<Local>,
    marks: Vec<Marked>,
    method_end: usize,
    piped: Vec<usize>,
    fields: Fields,
    arguments: Option<NonZeroU16>,
    non_named_arguments: Option<NonZeroU16>,
    flags: SymbolFlags,
    raw: RawExtraction,
}

impl<'a> Emitter<'a> {
    fn new(tree: &Tree, source: &'a [u8]) -> Self {
        let language = tree.language();
        Self {
            source,
            scopes: Vec::new(),
            types: Vec::new(),
            data_spans: Vec::new(),
            blocks: Vec::new(),
            locals: Vec::new(),
            marks: Vec::new(),
            method_end: 0,
            piped: Vec::new(),
            fields: Fields {
                name: language.field_id_for_name("name"),
                left: language.field_id_for_name("left"),
                operator: language.field_id_for_name("operator"),
                subexpression: language.field_id_for_name("subexpression"),
                function_call: language.field_id_for_name("function_call"),
                aka: language.field_id_for_name("aka"),
                variables: language.field_id_for_name("variables"),
                iterators: language.field_id_for_name("iterators"),
                iterators_aka: language.field_id_for_name("iterators_aka"),
                alias: language.field_id_for_name("alias"),
            },
            arguments: language.field_id_for_name("arguments"),
            non_named_arguments: language.field_id_for_name("non_named_arguments"),
            flags: SymbolFlags::empty().with_generated(BANNER.opens(source)),
            raw: RawExtraction::default(),
        }
    }

    fn handle(&mut self, node: Node<'_>) {
        let start = node.start_byte();
        while self.scopes.last().is_some_and(|scope| scope.end <= start) {
            self.scopes.pop();
        }
        while self.types.last().is_some_and(|scope| scope.end <= start) {
            self.types.pop();
        }
        while self.data_spans.last().is_some_and(|data| data.end <= start) {
            self.data_spans.pop();
        }
        while self.blocks.last().is_some_and(|&end| end <= start) {
            self.blocks.pop();
        }
        while self.locals.last().is_some_and(|local| local.end <= start) {
            self.locals.pop();
        }
        while self.marks.last().is_some_and(|marked| marked.end <= start) {
            self.marks.pop();
        }
        if self
            .data_spans
            .last()
            .is_some_and(|data| data.start <= start)
        {
            self.data(node);
            return;
        }

        match node.kind() {
            "module_declaration" => self.module(node),
            "require_declaration" => self.require(node),
            "include_directive" => self.include(node),
            "function_declaration" => {
                self.function(node);
                self.arguments(node);
            }
            "struct_declaration" => self.structure(node, SymbolKind::Struct),
            "class_declaration" => self.structure(node, SymbolKind::Class),
            "field_declaration" => self.field(node),
            "typedef_declaration" if is_member(node) => self.member_alias(node),
            "typedef_declaration" => self.alias(node),
            "enumeration_declaration" | "bitfield_alias_declaration" => {
                self.type_scope(node, SymbolKind::Enum);
            }
            "enumeration_entry" | "bitfield_entry" => self.enumerator(node),
            "variant_alias_declaration" => {
                self.type_scope(node, SymbolKind::Enum);
                self.named_entries(node, SymbolKind::EnumVariant);
            }
            "tuple_alias_declaration" => {
                self.type_scope(node, SymbolKind::Struct);
                self.named_entries(node, SymbolKind::Field);
            }
            "global_let" => self.globals(node),
            "named_call" if node.child_by_field_name("value").is_some() => self.member_call(node),
            "call" | "named_call" => self.plain_call(node),
            "make_struct" => self.constructor(node),
            "new_expression" => self.new_call(node),
            "invoke" => self.member_call(node),
            "pipe" => {
                self.piped_head(node);
                self.block_call(node);
                self.data_block(node);
                self.mark(field(node, self.fields.function_call), Mark::Called);
            }
            "copy" | "move" | "clone" => self.mark(field(node, self.fields.left), Mark::Written),
            "binary_operation" => self.mark_update(node, self.fields.left),
            "unary_operation" => self.mark_update(node, self.fields.subexpression),
            "make_block" => {
                self.anonymous_scope(node);
                self.arguments(node);
            }
            "block_expression" => self.blocks.push(node.end_byte()),
            "let_expression" => self.local_lets(node),
            "for_expression" | "array_comprehension" => self.loop_variables(node),
            "assume_expression" => self.alias_of(node),
            "variable" => self.variable(node),
            "address" => self.address(node),
            _ => {}
        }
    }

    // constraint: `@@f` takes a function's address, the one form daslang passes a function as a value in, and
    // `@@mod::f` names it through its module; a macro splice `@@$c(...)` names nothing yet
    fn address(&mut self, node: Node<'_>) {
        let Some(target) = node
            .child_by_field_name("target")
            .filter(|target| target.kind() != "tag")
        else {
            return;
        };
        let (name, module) = callee_parts(target, self.source);
        self.push_use(name, module, node);
    }

    // constraint: the compiler reads a bare name as an `assume` alias, a local on the stack, a block's argument, the
    // function's argument or a field a `with` opens before a global (`src/ast/ast_infer_type.cpp:4574-4644`), and a
    // method's body runs inside `with self` (`src/ast/ast_generate.cpp:2237`), so only a name none of those holds, or
    // one written through a module, names a global (`src/ast/ast_infer_type.cpp:4661`); a name a pipe passes a value
    // to, `x |> f` or `f <| x`, is a call of `f` (`src/parser/parser_impl.cpp:1359`, :1423), not a read
    fn variable(&mut self, node: Node<'_>) {
        let Some(name) = field(node, self.fields.name) else {
            return;
        };
        let access = match self
            .marks
            .last()
            .filter(|marked| marked.id == node.id())
            .map(|marked| marked.mark)
        {
            Some(Mark::Called) => return,
            Some(Mark::Written) => Access::Write,
            Some(Mark::Updated) => Access::Update,
            None => Access::Read,
        };
        if name.kind() == "identifier" && self.is_local(name) {
            return;
        }

        let (written, module) = callee_parts(name, self.source);
        let pushed = self.raw.uses.len();
        self.push_use(written, module, node);
        if let Some(used) = self.raw.uses.get_mut(pushed) {
            used.access = access;
        }
    }

    fn mark(&mut self, child: Option<Node<'_>>, mark: Mark) {
        if let Some(child) = child.filter(|child| child.kind() == "variable") {
            self.marks.push(Marked {
                id: child.id(),
                end: child.end_byte(),
                mark,
            });
        }
    }

    // constraint: an operator that ends in `=` but compares, `+=` or `<<=`, and `++` or `--` before or after a name
    // read and assign it
    fn mark_update(&mut self, node: Node<'_>, target: Option<NonZeroU16>) {
        let updates = field(node, self.fields.operator)
            .and_then(|operator| operator.utf8_text(self.source).ok())
            .is_some_and(|operator| match node.kind() {
                "unary_operation" => matches!(operator, "++" | "--"),
                _ => operator.ends_with('=') && !matches!(operator, "==" | "!=" | "<=" | ">="),
            });
        if updates {
            self.mark(field(node, target), Mark::Updated);
        }
    }

    fn is_local(&self, name: Node<'_>) -> bool {
        let spelled = &self.source[name.byte_range()];
        let start = name.start_byte();
        if spelled == b"self" && start < self.method_end {
            return true;
        }
        self.locals
            .iter()
            .any(|local| &self.source[local.name.0..local.name.1] == spelled)
    }

    // constraint: a function's or a block's arguments hold their names in its whole body, and a method that is not
    // `static` takes `self` and the fields of its class (`src/ast/ast_generate.cpp:2224`), as a `static` one does under
    // the macros of `daslib/class_boost.das:17`, which wrap its body in `with (self)`
    fn arguments(&mut self, node: Node<'_>) {
        let end = node.end_byte();
        self.declare_each(node, self.arguments, end);
        let takes_self = !has_child_token(node, "static")
            || is_annotated(node, self.source, |name| SELF_MACROS.contains(&name));
        if node.kind() == "function_declaration" && is_member(node) && takes_self {
            self.method_end = end;
            self.class_fields(node, end);
        }
    }

    fn class_fields(&mut self, method: Node<'_>, end: usize) {
        let Some(class) = method.parent() else {
            return;
        };
        for declared in child_nodes(class).filter(|child| child.kind() == "field_declaration") {
            self.hide_each(declared, self.fields.name, end);
        }
    }

    // constraint: a local holds its name from its declaration to the end of the block that declares it
    fn local_lets(&mut self, node: Node<'_>) {
        let end = self.block_end(node);
        self.declare_each(node, self.fields.variables, end);
    }

    fn loop_variables(&mut self, node: Node<'_>) {
        let end = node.end_byte();
        self.hide_each(node, self.fields.iterators, end);
        self.hide_each(node, self.fields.iterators_aka, end);
    }

    fn alias_of(&mut self, node: Node<'_>) {
        if let Some(alias) = field(node, self.fields.alias) {
            let end = self.block_end(node);
            self.hide(alias, end);
        }
    }

    fn block_end(&self, node: Node<'_>) -> usize {
        self.blocks
            .last()
            .copied()
            .unwrap_or_else(|| node.end_byte())
    }

    fn declare_each(&mut self, node: Node<'_>, id: Option<NonZeroU16>, end: usize) {
        let Some(id) = id else {
            return;
        };
        let mut cursor = node.walk();
        for declaration in node.children_by_field_id(id, &mut cursor) {
            if declaration.kind() == "variable_declaration" {
                self.hide_each(declaration, self.fields.name, end);
                self.hide_each(declaration, self.fields.aka, end);
            }
        }
    }

    fn hide_each(&mut self, node: Node<'_>, id: Option<NonZeroU16>, end: usize) {
        let Some(id) = id else {
            return;
        };
        let mut cursor = node.walk();
        for name in node.children_by_field_id(id, &mut cursor) {
            self.hide(name, end);
        }
    }

    // constraint: a tuple's expansion `let (a, b) = t` declares each name it lists
    fn hide(&mut self, name: Node<'_>, end: usize) {
        match name.kind() {
            "identifier" => self.locals.push(Local {
                name: (name.start_byte(), name.end_byte()),
                end,
            }),
            "tuple_expansion" => {
                for part in child_nodes(name).filter(|part| part.kind() == "identifier") {
                    self.hide(part, end);
                }
            }
            _ => {}
        }
    }

    // constraint: `module $` names the compiler's builtin module, which no qualified name can spell, so it declares
    // no namespace
    fn module(&mut self, node: Node<'_>) {
        let Some(name) = self.field_text(node, "name").filter(|name| name != "$") else {
            return;
        };

        let mut symbol = Symbol::new(
            name.clone(),
            SymbolKind::Namespace,
            start_line(node),
            end_line(node),
        );
        symbol.exported = true;
        symbol.flags = self.flags;
        self.raw.package = Some(name);
        self.raw.push_symbol(symbol);
    }

    // constraint: `require ?guard target` keeps its guard in its own field, so only `name` is the import
    fn require(&mut self, node: Node<'_>) {
        if let Some(module) = self.field_text(node, "name") {
            if node.child_by_field_name("public").is_some() {
                self.raw.re_exports.push(RawReExport::new(
                    "*".to_owned(),
                    "*".to_owned(),
                    module.clone(),
                ));
            }
            let mut directive = RawDirective::new(REQUIRE_FORM, module, start_line(node));
            directive.names = self.field_text(node, "alias").into_iter().collect();
            self.directive(directive);
        }
    }

    // constraint: the compiler's lexer takes the run of non-blank characters after `include` as the file name, so a
    // quoted name keeps its quotes
    fn include(&mut self, node: Node<'_>) {
        let written = text(node, self.source);
        if let Some(file) = written
            .strip_prefix("include")
            .and_then(|rest| rest.split_whitespace().next())
        {
            self.directive(RawDirective::new(
                INCLUDE_FORM,
                file.to_owned(),
                start_line(node),
            ));
        }
    }

    fn directive(&mut self, directive: RawDirective) {
        if !directive.spec.is_empty() {
            self.raw.directives.push(directive);
        }
    }

    fn function(&mut self, node: Node<'_>) {
        let Some(name) = self
            .field_text(node, "name")
            .filter(|name| !name.is_empty())
        else {
            return;
        };
        let (kind, owner) = if is_member(node) {
            (SymbolKind::Method, self.enclosing_type())
        } else {
            (SymbolKind::Function, None)
        };

        let mut symbol = self.declared(kind, node, (owner, name));
        symbol.exported = !is_private(node);
        symbol.signature = arrow_trimmed_signature(node, self.source);
        symbol.flags = symbol.flags.with_entry(is_registered(node, self.source));
        (symbol.fewest_arguments, symbol.most_arguments) = parameters(node, self.source);
        let id = self.raw.push_symbol(symbol);
        self.scopes.push(Scope {
            end: node.end_byte(),
            id,
        });
    }

    fn structure(&mut self, node: Node<'_>, kind: SymbolKind) {
        let Some(name) = self.field_text(node, "name") else {
            return;
        };

        let mut symbol = self.declared(kind, node, (None, name.clone()));
        symbol.parents = self.field_text(node, "parent").into_iter().collect();
        symbol.exported = !is_private(node);
        self.raw.push_symbol(symbol);
        let assertions = implemented_interfaces(node, self.source)
            .map(|interface| ImplementsAssertion::new(name.clone(), interface));
        self.raw.assertions.extend(assertions);
        self.types.push(TypeScope {
            end: node.end_byte(),
            name,
        });
    }

    fn field(&mut self, node: Node<'_>) {
        let owner = self.enclosing_type();
        let exported = !is_private(node);

        let mut cursor = node.walk();
        let names = node
            .children_by_field_name("name", &mut cursor)
            .filter(|name| is_member_name(*name));
        for name in names {
            let name = text(name, self.source);
            let mut symbol = self.declared(SymbolKind::Field, node, (owner.clone(), name));
            symbol.exported = exported;
            self.raw.push_symbol(symbol);
        }
    }

    fn named_entries(&mut self, node: Node<'_>, kind: SymbolKind) {
        let Some(owner) = self.field_text(node, "name") else {
            return;
        };

        let mut cursor = node.walk();
        let entries = node
            .children_by_field_name("argument_names", &mut cursor)
            .filter(|name| is_member_name(*name));
        for entry in entries {
            let name = text(entry, self.source);
            self.push_exported(self.declared(kind, entry, (Some(owner.clone()), name)));
        }
    }

    fn member_alias(&mut self, node: Node<'_>) {
        if let Some(name) = self.field_text(node, "name") {
            let owner = self.enclosing_type();
            self.push_exported(self.declared(SymbolKind::TypeAlias, node, (owner, name)));
        }
    }

    fn type_scope(&mut self, node: Node<'_>, kind: SymbolKind) {
        let Some(name) = self.field_text(node, "name") else {
            return;
        };

        let mut symbol = self.declared(kind, node, (None, name.clone()));
        symbol.exported = !is_private(node);
        self.raw.push_symbol(symbol);
        self.types.push(TypeScope {
            end: node.end_byte(),
            name,
        });
    }

    fn enumerator(&mut self, node: Node<'_>) {
        if let Some(name) = self.field_text(node, "name") {
            let owner = self.enclosing_type();
            self.push_exported(self.declared(SymbolKind::EnumVariant, node, (owner, name)));
        }
    }

    fn globals(&mut self, node: Node<'_>) {
        let kind = if has_child_token(node, "var") {
            SymbolKind::Variable
        } else {
            SymbolKind::Constant
        };
        let exported = !is_private(node);

        let mut bindings = node.walk();
        for binding in node.children_by_field_name("variables", &mut bindings) {
            let mut cursor = binding.walk();
            let names = binding
                .children_by_field_name("name", &mut cursor)
                .filter(|name| name.kind() == "identifier");
            for name in names {
                let name = text(name, self.source);
                let mut symbol = self.declared(kind, binding, (None, name));
                symbol.exported = exported;
                self.raw.push_symbol(symbol);
            }
        }
    }

    fn alias(&mut self, node: Node<'_>) {
        if let Some(name) = self.field_text(node, "name") {
            let mut symbol = self.declared(SymbolKind::TypeAlias, node, (None, name));
            symbol.exported = !is_private(node);
            self.raw.push_symbol(symbol);
        }
    }

    fn plain_call(&mut self, node: Node<'_>) {
        if let Some(callee) = node.child_by_field_name("name") {
            self.data_arguments(node, callee);
            let (callee, receiver) = callee_parts(callee, self.source);
            let passed = self.passed(node);
            let block_query = callee == BLOCK_QUERY && passes_a_block(node);
            self.push_call((callee, receiver), node, passed);
            if let Some(call) = self.raw.calls.last_mut().filter(|_| block_query) {
                call.binds_apart = true;
            }
        }
    }

    fn data_arguments(&mut self, call: Node<'_>, name: Node<'_>) {
        if call.kind() != "call" {
            return;
        }
        let Some(data_macro) = data_macro_named(name, self.source) else {
            return;
        };

        let mut cursor = call.walk();
        let mut data = named_arguments(&call, &mut cursor).skip(data_macro.first_data);
        if let Some(first) = data.next() {
            let end = data.last().unwrap_or(first).end_byte();
            self.data_spans.push(DataSpan {
                start: first.start_byte(),
                end,
                splices_run: data_macro.splices_run,
            });
        }
    }

    // constraint: `macro(args) <| data` and `macro(args) { data }` pass the piped block after the call's own arguments,
    // so it is data when the arguments before it reach `first_data`; `data |> macro(args)` passes it first and is not
    // read as data
    fn data_block(&mut self, pipe: Node<'_>) {
        let Some(head) = pipe
            .child_by_field_name("function_call")
            .filter(|head| head.kind() == "call")
        else {
            return;
        };
        let Some(data_macro) = head
            .child_by_field_name("name")
            .and_then(|name| data_macro_named(name, self.source))
        else {
            return;
        };
        let Some(block) = pipe
            .child_by_field_name("argument")
            .filter(|block| block.start_byte() >= head.end_byte())
        else {
            return;
        };

        if named_arguments(&head, &mut head.walk()).count() >= data_macro.first_data {
            self.data_spans.push(DataSpan {
                start: block.start_byte(),
                end: block.end_byte(),
                splices_run: data_macro.splices_run,
            });
        }
    }

    // constraint: what a data span calls, constructs or takes the address of is named by the code compiled from it, so
    // each name is a use
    fn data(&mut self, node: Node<'_>) {
        match node.kind() {
            "call" => self.data_name(node.child_by_field_name("name"), node),
            "named_call" if node.child_by_field_name("value").is_none() => {
                self.data_name(node.child_by_field_name("name"), node);
            }
            "make_struct" if has_child_token(node, "(") => {
                self.data_name(
                    node.child_by_field_name("make_type").and_then(nominal_type),
                    node,
                );
            }
            "new_expression" => self.data_name(
                node.child_by_field_name("type_expression")
                    .and_then(nominal_type),
                node,
            ),
            "address" => self.address(node),
            "tag" => self.splice(node),
            _ => {}
        }
    }

    fn data_name(&mut self, name: Option<Node<'_>>, node: Node<'_>) {
        if let Some(name) = name {
            let (name, module) = callee_parts(name, self.source);
            self.push_use(name, module, node);
        }
    }

    // constraint: a splice's expression is the one part of a data span that runs where the macro is written, so the
    // span is data again only from the end of that expression
    fn splice(&mut self, tag: Node<'_>) {
        let Some(run) = tag.child_by_field_name("subexpression") else {
            return;
        };
        if let Some(data) = self.data_spans.last_mut().filter(|data| data.splices_run) {
            data.start = run.end_byte();
        }
    }

    // constraint: `default<T>` is a make-expression too and constructs nothing a call names; only the form with its
    // own parentheses calls the type
    fn constructor(&mut self, node: Node<'_>) {
        if !has_child_token(node, "(") {
            return;
        }
        if let Some(type_name) = node.child_by_field_name("make_type").and_then(nominal_type) {
            self.push_call(callee_parts(type_name, self.source), node, 0);
        }
    }

    // constraint: a `new` over a make-expression, `new array<int>()` or `new { 1 => 2 }`, is an `ascend` the grammar
    // names no type for, and the new-expression holds its own arguments, so no `call` node records the site twice
    fn new_call(&mut self, node: Node<'_>) {
        let type_name = node
            .child_by_field_name("type_expression")
            .and_then(nominal_type);
        if let Some(type_name) = type_name {
            self.push_call(callee_parts(type_name, self.source), node, 0);
        }
    }

    fn member_call(&mut self, node: Node<'_>) {
        if let Some(method) = self.field_text(node, "name") {
            let receiver = node
                .child_by_field_name("value")
                .map(|object| member_receiver(object, self.source));
            let passed = self.passed(node).saturating_add(1);
            self.push_member_call((method, receiver), node, passed);
        }
    }

    // constraint: `a |> f(b)`, `f(a) <| b` and `f(a) { b }` pass the piped value to the call at the pipe's head, whose
    // node the walk reaches after the pipe's
    fn piped_head(&mut self, pipe: Node<'_>) {
        let mut head = pipe.child_by_field_name("function_call");
        while let Some(inner) = head.filter(|head| head.kind() == "pipe") {
            head = called_by_pipe(inner);
        }
        let head = head.filter(|head| matches!(head.kind(), "call" | "named_call" | "invoke"));
        if let Some(head) = head {
            self.piped.push(head.id());
        }
    }

    // constraint: a parameter takes one argument wherever it is written, so a call's own list and the pipes at its head
    // count alike; a count past `u8::MAX` is cut, and a cut count never turns a definition away
    fn passed(&mut self, call: Node<'_>) -> u8 {
        let heads = self.piped.len();
        self.piped.retain(|&head| head != call.id());
        let piped = heads - self.piped.len();
        let mut written = 0_usize;
        let mut cursor = call.walk();
        let mut more = cursor.goto_first_child();
        while more {
            let field = cursor.field_id();
            written += usize::from(
                (field == self.arguments || field == self.non_named_arguments)
                    && cursor.node().is_named(),
            );
            more = cursor.goto_next_sibling();
        }

        u8::try_from(written + piped).unwrap_or(u8::MAX)
    }

    // constraint: `obj.handler { ... }` and `obj.handler <| ${ ... }` are a `pipe` whose head is a `field` no call
    // node covers; a data pipe `obj.field |> f()` holds the field as its argument and calls nothing through it
    fn block_call(&mut self, node: Node<'_>) {
        let applies_a_block = node
            .child_by_field_name("argument")
            .is_some_and(|argument| argument.kind() == "make_block");
        let Some(head) = node
            .child_by_field_name("function_call")
            .filter(|head| applies_a_block && head.kind() == "field")
        else {
            return;
        };
        let Some(callee) = head
            .child_by_field_name("name")
            .filter(|name| is_member_name(*name))
            .map(|name| text(name, self.source))
        else {
            return;
        };

        let receiver = head
            .child_by_field_name("value")
            .map(|object| member_receiver(object, self.source));
        self.push_member_call((callee, receiver), node, 2);
    }

    // constraint: a block bound to a name runs when the value is called later, so its body's calls are no call of
    // the def that defines it; a block a pipe or a call applies in place keeps its calls in the enclosing def
    fn anonymous_scope(&mut self, node: Node<'_>) {
        let applied = matches!(
            node.parent().map(|parent| parent.kind()),
            Some("pipe" | "call" | "invoke" | "named_call" | "new_expression")
        );
        if !applied {
            self.scopes.push(Scope {
                end: node.end_byte(),
                id: FILE_SCOPE,
            });
        }
    }

    // constraint: `Symbol::new` copies its name into the qualified name, so the symbol starts unnamed, which allocates
    // nothing, and then takes both names
    fn declared(
        &self,
        kind: SymbolKind,
        node: Node<'_>,
        (owner, name): (Option<String>, String),
    ) -> Symbol {
        let mut symbol = Symbol::new(String::new(), kind, start_line(node), end_line(node));
        symbol.qualified_name = self.qualify(owner.as_deref(), &name);
        symbol.name = name;
        symbol.owner = owner;
        symbol.flags = self.flags;
        symbol
    }

    fn enclosing_type(&self) -> Option<String> {
        self.types.last().map(|scope| scope.name.clone())
    }

    fn push_exported(&mut self, mut symbol: Symbol) {
        symbol.exported = true;
        self.raw.push_symbol(symbol);
    }

    fn push_call(
        &mut self,
        (callee, receiver): (String, Option<String>),
        node: Node<'_>,
        arguments: u8,
    ) {
        if callee.is_empty() {
            return;
        }

        let site_of = self.scopes.last().map_or(FILE_SCOPE, |scope| scope.id);
        let mut call = CallRef::new(site_of, callee, receiver, start_line(node));
        call.arguments = arguments;
        self.raw.calls.push(call);
    }

    // constraint: a member call keeps its object as the receiver, as `mod::f` keeps its module, and only the mark tells
    // a value, which the graph cannot look up, from a module
    fn push_member_call(&mut self, parts: (String, Option<String>), node: Node<'_>, arguments: u8) {
        let pushed = self.raw.calls.len();
        self.push_call(parts, node, arguments);
        if let Some(call) = self.raw.calls.get_mut(pushed) {
            call.calls_a_method = true;
        }
    }

    // constraint: `_::f` is the compiler's spelling of the scope that compiles the code, which a bare `f` names too
    fn push_use(&mut self, name: String, module: Option<String>, node: Node<'_>) {
        if name.is_empty() {
            return;
        }

        let site_of = self.scopes.last().map_or(FILE_SCOPE, |scope| scope.id);
        let receiver = module
            .filter(|module| module != "_")
            .map_or(Receiver::Bare, Receiver::Qualifier);
        self.raw
            .uses
            .push(UseRef::new(site_of, name, receiver, start_line(node)));
    }

    fn qualify(&self, owner: Option<&str>, name: &str) -> String {
        match (&self.raw.package, owner) {
            (Some(module), Some(owner)) => format!("{module}.{owner}.{name}"),
            (Some(module), None) => format!("{module}.{name}"),
            (None, Some(owner)) => format!("{owner}.{name}"),
            (None, None) => name.to_owned(),
        }
    }

    fn field_text(&self, node: Node<'_>, field: &str) -> Option<String> {
        node.child_by_field_name(field)
            .map(|child| text(child, self.source))
    }
}

// constraint: `def f() => expr` keeps the expression as its body, so the signature would end in a dangling `=>`
fn arrow_trimmed_signature(node: Node<'_>, source: &[u8]) -> Option<String> {
    signature(node, source).map(|header| header.trim_end_matches("=>").trim_end().to_owned())
}

// constraint: one parameter list entry declares every name it lists, `def f(a, b : int)`, and the `class_method` macros
// of `daslib/class_boost` give a `def static` the `self` it does not write; any other `def static` can write its `self`
// first, which a member call's object fills, so it requires one fewer than it writes
fn parameters(function: Node<'_>, source: &[u8]) -> (u8, u8) {
    let mut entries = function.walk();
    let (required, defaulted) = function
        .children_by_field_name("arguments", &mut entries)
        .filter(Node::is_named)
        .fold((0_usize, 0_usize), |(required, defaulted), entry| {
            let mut cursor = entry.walk();
            let names = entry.children_by_field_name("name", &mut cursor).count();
            if entry.child_by_field_name("init").is_some() {
                (required, defaulted + names)
            } else {
                (required + names, defaulted)
            }
        });
    let own_self = is_annotated(function, source, |name| SELF_MACROS.contains(&name));
    let can_write_self = has_child_token(function, "static") && !own_self;
    let fewest = required.saturating_sub(usize::from(can_write_self));

    (
        u8::try_from(fewest).unwrap_or(u8::MAX),
        u8::try_from(required + defaulted + usize::from(own_self)).unwrap_or(u8::MAX),
    )
}

// constraint: the grammar nests `a |> f() <| b` and `a |> f() { b }` with the block outside and inside the value pipe,
// both of which pass `f` two values, and reads `f() <| g() <| b` from the left, where the compiler passes `b` to `g`
fn called_by_pipe(pipe: Node<'_>) -> Option<Node<'_>> {
    let called = pipe.child_by_field_name("function_call");
    let after_it = pipe.child_by_field_name("argument").filter(|argument| {
        argument.kind() != "make_block"
            && called.is_some_and(|called| argument.start_byte() >= called.end_byte())
    });
    after_it.or(called)
}

fn field(node: Node<'_>, id: Option<NonZeroU16>) -> Option<Node<'_>> {
    node.child_by_field_id(id?.get())
}

fn passes_a_block(call: Node<'_>) -> bool {
    let piped = call
        .parent()
        .filter(|parent| parent.kind() == "pipe")
        .and_then(|pipe| pipe.child_by_field_name("argument"));
    let mut cursor = call.walk();

    named_arguments(&call, &mut cursor)
        .chain(piped)
        .any(|argument| argument.kind() == "make_block")
}

fn data_macro_named(name: Node<'_>, source: &[u8]) -> Option<DataMacro> {
    if name.kind() != "identifier" {
        return None;
    }

    name.utf8_text(source).ok().and_then(data_macro)
}

// constraint: the grammar labels the commas between arguments as `arguments` too
fn named_arguments<'tree, 'cursor>(
    call: &'cursor Node<'tree>,
    cursor: &'cursor mut TreeCursor<'tree>,
) -> impl Iterator<Item = Node<'tree>> + 'cursor {
    call.children_by_field_name("arguments", cursor)
        .filter(Node::is_named)
}

fn member_receiver(object: Node<'_>, source: &[u8]) -> String {
    object
        .child_by_field_name("name")
        .filter(|name| object.kind() == "variable" && name.kind() == "identifier")
        .map_or_else(String::new, |name| text(name, source))
}

// constraint: `mod::f` keeps `mod` as the receiver, so same-named functions of two modules stay apart; a root-scoped
// `::f` has no module and no receiver, and `_::f` and `__::f` are the compiler's spellings of the scope that compiles
// the code, which a bare `f` names too
fn callee_parts(node: Node<'_>, source: &[u8]) -> (String, Option<String>) {
    if node.kind() != "qualified_name" {
        return (text(node, source), None);
    }

    let callee = node
        .child_by_field_name("name")
        .map_or_else(String::new, |name| text(name, source));
    let receiver = node
        .child_by_field_name("module")
        .map(|module| text(module, source))
        .filter(|module| module != "_" && module != "__");
    (callee, receiver)
}

fn nominal_type(type_node: Node<'_>) -> Option<Node<'_>> {
    if type_node.kind() != "structure_type" {
        return None;
    }

    type_node
        .named_child(0)
        .filter(|name| matches!(name.kind(), "identifier" | "qualified_name"))
}

// constraint: a macro splice such as `$i(x)` names a member as a `tag`, kept as written
fn is_member_name(node: Node<'_>) -> bool {
    matches!(node.kind(), "identifier" | "tag")
}

fn is_member(node: Node<'_>) -> bool {
    node.parent()
        .is_some_and(|parent| matches!(parent.kind(), "struct_declaration" | "class_declaration"))
}

fn has_child_token(node: Node<'_>, token: &str) -> bool {
    child_nodes(node).any(|child| child.kind() == token)
}

fn is_private(node: Node<'_>) -> bool {
    has_child_token(node, "private")
}

fn is_registered(function: Node<'_>, source: &[u8]) -> bool {
    is_annotated(function, source, |name| !COMPILE_HINTS.contains(&name))
}

fn is_annotated(function: Node<'_>, source: &[u8], is_it: impl Fn(&str) -> bool) -> bool {
    annotations(function)
        .filter_map(|annotation| annotation.child_by_field_name("name"))
        .any(|name| name.utf8_text(source).is_ok_and(&is_it))
}

fn annotations(declaration: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    declaration
        .child_by_field_name("annotations")
        .into_iter()
        .flat_map(child_nodes)
        .filter(|annotation| annotation.kind() == "annotation_declaration")
}

// constraint: `[implements(IShape)]` is the macro of `daslib/interfaces.das:168`, which gives a `struct` or a `class` a
// proxy that extends `IShape`, so `is` and `as` hold for it; the type itself inherits no member of `IShape`, which a
// parent would lend it
fn implemented_interfaces(structure: Node<'_>, source: &[u8]) -> impl Iterator<Item = String> {
    annotations(structure)
        .filter(|annotation| {
            annotation
                .child_by_field_name("name")
                .is_some_and(|name| callee_parts(name, source).0 == "implements")
        })
        .filter_map(|annotation| named_interface(annotation, source))
}

// constraint: the macro takes one argument, and names two forms of it: a bare name, and a string or a name given to
// `name` (`daslib/interfaces.das:50, 172, 178`)
fn named_interface(annotation: Node<'_>, source: &[u8]) -> Option<String> {
    let mut cursor = annotation.walk();
    let mut arguments = annotation.children_by_field_name("arguments", &mut cursor);
    let argument = arguments.next().filter(|_| arguments.next().is_none())?;
    let name = text(argument.child_by_field_name("name")?, source);
    let Some(value) = argument.child_by_field_name("value") else {
        return Some(name);
    };
    let names_it = name == "name" && matches!(value.kind(), "constant_string" | "identifier");
    names_it.then(|| text(value, source).trim_matches('"').to_owned())
}

fn start_line(node: Node<'_>) -> u32 {
    line(node.start_position().row)
}

fn end_line(node: Node<'_>) -> u32 {
    line(node.end_position().row)
}
