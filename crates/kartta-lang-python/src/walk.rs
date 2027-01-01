mod uses;

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::iter;
use std::ops::Range;

use self::uses::NameUse;
use kartta_lang::tree::{child_nodes, line, named_child_nodes, preorder, signature, text};
use kartta_lang::{
    CallRef, Callable, CallableRole, FILE_SCOPE, LocalCall, RawDirective, RawExtraction,
    Registration, Symbol, SymbolFlags, SymbolId, SymbolKind,
};
use tree_sitter::{Node, Tree};

use crate::OWN_TYPE_RECEIVERS;
use crate::accessors::{makes_an_accessor, writer};
use crate::banner::is_generated_source;
use crate::runtime::BUILTINS;

/// A from-import: its names are the imported names, then for each in turn the alias it is bound under, or an empty
/// string where it is bound under its own name, then for each in turn the place of the definition whose body alone it
/// is bound in, or an empty string where the module holds it.
pub(crate) const IMPORT_FORM: u32 = 0;
pub(crate) const FUTURE_FORM: u32 = 1;
/// A plain import of one module: its names are the alias the module is bound under, or an empty string where the import
/// binds the module's first segment, and the place of the definition whose body alone binds it, or an empty string
/// where the module of the file does.
pub(crate) const MODULE_FORM: u32 = 2;
/// The names that an import of the file binds and that the file binds to something else too, the last directive.
pub(crate) const REBOUND_FORM: u32 = 3;
/// Code that can give the module of the file a name nothing in the file spells: its `spec` is the module's name where
/// the code looks that module up in `sys.modules`, and empty where the module is the file's own.
pub(crate) const OPEN_FORM: u32 = 4;
/// A from-import in an arm of an `if` or a `try`, with the names of [`IMPORT_FORM`].
pub(crate) const CONDITIONAL_IMPORT_FORM: u32 = 5;

const IDENTIFIER: &str = "identifier";
const MODULE: &str = "module";
const EXPRESSION_STATEMENT: &str = "expression_statement";
const CLASS_DEFINITION: &str = "class_definition";
const FUNCTION_DEFINITION: &str = "function_definition";

pub(crate) fn raw_walk(tree: &Tree, source: &[u8]) -> RawExtraction {
    let mut emitter = Emitter {
        source,
        frames: Vec::new(),
        receivers: Vec::new(),
        attributes: Vec::new(),
        members: HashSet::new(),
        module_names: HashMap::new(),
        module_targets: HashSet::new(),
        module_uses: Vec::new(),
        imported: HashMap::new(),
        hidden_bases: Vec::new(),
        hidden_receivers: Vec::new(),
        rebound: HashSet::new(),
        overloads: BTreeMap::new(),
        builtin_calls: Vec::new(),
        type_names_end: 0,
        calls_end: 0,
        flags: SymbolFlags::empty().with_generated(is_generated_source(source)),
        raw: RawExtraction::default(),
    };

    preorder(tree.root_node(), |node| {
        if node.is_named() {
            emitter.handle(node);
        }
        true
    });
    emitter.close_frames(usize::MAX);
    emitter.record_module_uses();
    emitter.mark_hidden_receivers();
    emitter.drop_builtin_calls();
    emitter.drop_hidden_bases();
    emitter.record_rebound_imports();
    emitter.record_overloads();

    emitter.raw
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameKind {
    Function,
    Comprehension,
    Class,
}

#[derive(Clone, Copy)]
enum Binding<'a> {
    Module,
    Imported(ImportedName),
    Enclosing,
    Definition(SymbolId),
    Value,
    /// What a call of this name, or of this chain of names, returns.
    Returned(&'a [u8]),
}

impl Binding<'_> {
    // constraint: a `global` or `nonlocal` declaration holds for the whole of its scope, so it outranks every other
    // binding of the name there
    const fn strength(self) -> u8 {
        match self {
            Self::Module | Self::Imported(_) => 3,
            Self::Enclosing => 2,
            Self::Definition(_) => 1,
            Self::Value | Self::Returned(_) => 0,
        }
    }
}

struct BareCall<'a> {
    site_of: SymbolId,
    callee: &'a [u8],
    line: u32,
    at: usize,
    in_closure: bool,
}

/// A base `class` writes as a bare name, waiting for the scope that binds the name.
struct BaseName<'a> {
    class: SymbolId,
    name: &'a [u8],
    at: usize,
}

/// A member call on a name, `call` its place among the file's calls, waiting for the scope that binds the name.
struct NamedCall<'a> {
    call: usize,
    at: usize,
    receiver: &'a [u8],
    /// The class or function whose call gave the receiver its value, once a scope says so: its own name is then what
    /// waits for its scope.
    returned_by: Option<&'a [u8]>,
}

// constraint: Python binds a name for the whole of the scope that binds it, so a call made before the binding, one in a
// nested function included, is decided only when the frame closes
struct Frame<'a> {
    end: usize,
    caller: SymbolId,
    kind: FrameKind,
    outside: Range<usize>,
    bindings: Vec<(&'a [u8], Binding<'a>)>,
    calls: Vec<BareCall<'a>>,
    named_calls: Vec<NamedCall<'a>>,
    uses: Vec<NameUse<'a>>,
    bases: Vec<BaseName<'a>>,
}

impl Frame<'_> {
    fn holds(&self, at: usize) -> bool {
        !self.outside.contains(&at)
    }

    fn defines(&self, name: &[u8]) -> bool {
        (self.bindings.iter())
            .any(|&(bound, binding)| bound == name && matches!(binding, Binding::Definition(_)))
    }
}

// constraint: a method reaches its instance through its first parameter, whatever its name, and a function nested in it
// through the same name
struct OwnReceiver<'a> {
    end: usize,
    name: &'a [u8],
    owner: String,
    class: Range<usize>,
    frames: usize,
}

impl OwnReceiver<'_> {
    fn is_parameter(&self, bound: &[u8]) -> bool {
        std::ptr::eq(bound, self.name)
    }
}

/// The module a from-import names, or none for a plain import, and the name the import writes.
type Origin<'a> = (Option<&'a [u8]>, &'a [u8]);

/// What a name an import binds tells of an `@overload`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ImportedName {
    /// The decorator itself.
    Overload,
    /// A module that declares it.
    Typing,
    Other,
}

impl ImportedName {
    const fn of(origin: Origin<'_>) -> Self {
        match origin {
            (Some(b"typing" | b"typing_extensions"), b"overload") => Self::Overload,
            (None, b"typing" | b"typing_extensions") => Self::Typing,
            _ => Self::Other,
        }
    }
}

/// The `@overload` declarations of one name in one scope, and the definition that runs in their place.
#[derive(Default)]
struct Overloads {
    declarations: Vec<SymbolId>,
    definition: Option<SymbolId>,
}

struct Attribute {
    class: Range<usize>,
    owner: String,
    name: String,
    lines: [u32; 2],
}

struct Emitter<'a> {
    source: &'a [u8],
    frames: Vec<Frame<'a>>,
    receivers: Vec<OwnReceiver<'a>>,
    attributes: Vec<Attribute>,
    /// Each member a class declares, by where the class starts and the member's name, since two classes local to two
    /// functions can share a qualified name.
    members: HashSet<(usize, String)>,
    /// The names the module binds, each with what binds it.
    module_names: HashMap<&'a [u8], Binding<'a>>,
    /// Where each name the module binds is written as bound, a site that is no use of it.
    module_targets: HashSet<usize>,
    module_uses: Vec<NameUse<'a>>,
    /// Each name an import binds, with the module and the name it writes first.
    imported: HashMap<&'a [u8], Origin<'a>>,
    /// The bases that a function or a class body around the class binds to a value.
    hidden_bases: Vec<BaseName<'a>>,
    /// The member calls on a name that a function or a class body around the call binds, and to no import.
    hidden_receivers: Vec<NamedCall<'a>>,
    /// The names bound apart from one import: by imports of several things, by the module to an import and to something
    /// else, or, where a member call is made on the name, by a scope to something else.
    rebound: HashSet<&'a [u8]>,
    /// Each name an `@overload` declares, by the class or function whose scope holds it.
    overloads: BTreeMap<(SymbolId, &'a [u8]), Overloads>,
    /// Where among the calls each bare call of a builtin's name that no scope around it binds sits, in ascending
    /// order: it is a call only where the module binds the name.
    builtin_calls: Vec<usize>,
    /// Where the last annotation or list of bases the walk entered ends: a name the walk meets before it names a type
    /// as one.
    type_names_end: usize,
    /// Where the farthest call the walk entered ends: a name the walk meets before it is an expression's, even inside
    /// an annotation or a list of bases.
    calls_end: usize,
    flags: SymbolFlags,
    raw: RawExtraction,
}

impl<'a> Emitter<'a> {
    fn handle(&mut self, node: Node<'_>) {
        self.close_frames(node.start_byte());
        let caller = self.frames.last().map_or(FILE_SCOPE, |frame| frame.caller);

        match node.kind() {
            FUNCTION_DEFINITION => {
                if let Some(id) = self.function(node) {
                    self.join_overloads(node, caller, id);
                    self.define(node, id);
                    self.open(node, id, FrameKind::Function);
                    self.open_receiver(node, id);
                }
            }
            CLASS_DEFINITION => {
                let id = self.class(node);
                if let Some(id) = id {
                    self.define(node, id);
                    self.await_bases(node, id);
                    // constraint: a decorator is evaluated in the scope around the class, as its bases are
                    // (`Doc/reference/compound_stmts.rst:1261, 1468` of cpython), so the registration is that scope's
                    self.decorator_registrations(node, caller);
                }
                if let Some(bases) = node.child_by_field_name("superclasses") {
                    self.type_names_end = self.type_names_end.max(bases.end_byte());
                }
                self.open(node, id.unwrap_or(caller), FrameKind::Class);
            }
            "lambda" => {
                self.open(node, caller, FrameKind::Function);
                self.shadow_receiver(node);
            }
            "list_comprehension"
            | "set_comprehension"
            | "dictionary_comprehension"
            | "generator_expression" => {
                self.open(node, caller, FrameKind::Comprehension);
            }
            "parameters" | "lambda_parameters" | "splat_pattern" => self.bind(node, Binding::Value),
            "for_statement" | "for_in_clause" | "augmented_assignment" => {
                self.bind_field(node, "left");
            }
            "as_pattern" => self.bind_alias(node),
            "case_pattern" | "keyword_pattern" => self.bind_capture(node),
            "named_expression" => self.bind_outside_comprehensions(node),
            "global_statement" => self.bind(node, Binding::Module),
            "nonlocal_statement" => self.bind(node, Binding::Enclosing),
            "type" => self.type_names_end = self.type_names_end.max(node.end_byte()),
            "call" => {
                self.call(node, caller);
                self.open_through_globals(node);
            }
            "subscript" => self.open_through_registry(node),
            "attribute" => self.attribute_use(node, caller),
            IDENTIFIER => self.name_use(node, caller),
            "assignment" => {
                self.bind_assigned(node);
                self.assignment(node);
            }
            "import_statement" => {
                self.bind_imported(node, is_conditional(node));
                self.import(node);
            }
            "import_from_statement" => {
                let is_conditional = is_conditional(node);
                self.bind_imported(node, is_conditional);
                self.import_from(node, is_conditional);
            }
            "future_import_statement" => self.future_import(node),
            _ => {}
        }
    }

    // constraint: a comprehension evaluates its first iterable in the scope around it, and a class its bases
    fn open(&mut self, node: Node<'_>, caller: SymbolId, kind: FrameKind) {
        let outside = match kind {
            FrameKind::Comprehension => named_child_nodes(node)
                .find(|child| child.kind() == "for_in_clause")
                .and_then(|clause| clause.child_by_field_name("right")),
            FrameKind::Class => node.child_by_field_name("superclasses"),
            FrameKind::Function => None,
        }
        .map_or(0..0, |evaluated| evaluated.byte_range());
        self.frames.push(Frame {
            end: node.end_byte(),
            caller,
            kind,
            outside,
            bindings: Vec::new(),
            calls: Vec::new(),
            named_calls: Vec::new(),
            uses: Vec::new(),
            bases: Vec::new(),
        });
    }

    /// Leaves each bare base that `node`, the statement of `class`, writes to the scope that binds its name.
    fn await_bases(&mut self, node: Node<'_>, class: SymbolId) {
        let Some(bases) = node.child_by_field_name("superclasses") else {
            return;
        };
        let at = bases.start_byte();
        let Some(frame) = self.frames.iter().rposition(|frame| frame.holds(at)) else {
            return;
        };
        let names = (written_bases(bases)).filter(|base| base.kind() == IDENTIFIER);
        let source = self.source;
        self.frames[frame].bases.extend(names.map(|base| BaseName {
            class,
            name: &source[base.byte_range()],
            at,
        }));
    }

    fn close_frames(&mut self, before: usize) {
        while self
            .receivers
            .pop_if(|receiver| receiver.end <= before)
            .is_some()
        {}
        while let Some(frame) = self.frames.pop_if(|frame| frame.end <= before) {
            self.close(frame);
        }
    }

    // constraint: a definition in a class body at module level is no local, so a call of it there stays a call, unless
    // an import has the name and would take the call
    // constraint: the graph binds a recorded call by its name, so a call of a value is not recorded, or it would bind
    // a definition the value only shares a name with
    fn close(
        &mut self,
        Frame {
            end,
            caller,
            kind,
            bindings,
            calls,
            named_calls,
            uses,
            bases,
            ..
        }: Frame<'a>,
    ) {
        if kind == FrameKind::Class {
            self.declare_attributes(end);
        }
        self.settle_uses(
            &bindings,
            (kind == FrameKind::Class).then_some(caller),
            uses,
        );
        let binds_locals = kind == FrameKind::Function || self.in_function();
        let binding_of = |bound: &[u8]| {
            (bindings.iter())
                .filter(|&&(name, _)| name == bound)
                .map(|&(_, binding)| binding)
                .max_by_key(|binding| binding.strength())
        };
        for base in bases {
            let binding = binding_of(base.name);
            self.settle_base(base, binding);
        }
        for call in calls {
            match binding_of(call.callee) {
                Some(Binding::Definition(local))
                    if binds_locals || self.imported.contains_key(call.callee) =>
                {
                    let mut local_call = LocalCall::new(call.site_of, local, call.line);
                    local_call.in_closure = call.in_closure;
                    self.raw.local_calls.push(local_call);
                }
                Some(Binding::Definition(_) | Binding::Imported(_)) => self.push_call(&call),
                Some(Binding::Module) => self.push_free_call(&call),
                Some(Binding::Value | Binding::Returned(_)) => {}
                Some(Binding::Enclosing) | None => match self.scope_frame(call.at) {
                    Some(outer) => outer.calls.push(call),
                    None => self.push_free_call(&call),
                },
            }
        }
        for call in named_calls {
            self.settle_named_call(call, &bindings, binds_locals);
        }
        // constraint: a scope that declares a name `global` and binds it binds the module's name
        for &(name, _) in
            (bindings.iter()).filter(|(_, binding)| matches!(binding, Binding::Module))
        {
            let binds = |&(bound, binding): &(&[u8], Binding<'_>)| {
                bound == name && !matches!(binding, Binding::Module | Binding::Imported(_))
            };
            if bindings.iter().any(binds) {
                self.rebound.insert(name);
            }
        }
    }

    fn settle_base(&mut self, base: BaseName<'a>, binding: Option<Binding<'_>>) {
        match binding {
            Some(Binding::Value | Binding::Returned(_)) => self.hidden_bases.push(base),
            Some(Binding::Enclosing) | None => {
                if let Some(outer) = self.scope_frame(base.at) {
                    outer.bases.push(base);
                }
            }
            Some(Binding::Definition(_) | Binding::Imported(_) | Binding::Module) => {}
        }
    }

    // constraint: a scope binds a name to one class's instance only where every binding of the name there is a call of
    // that class, since nothing tells which of several ran last
    fn settle_named_call(
        &mut self,
        mut call: NamedCall<'a>,
        bindings: &[(&'a [u8], Binding<'a>)],
        binds_locals: bool,
    ) {
        if call.returned_by.is_none() {
            let bound = only_binding(bindings, call.receiver);
            if !matches!(
                bound,
                Bound::Nowhere | Bound::Once(Binding::Imported(_) | Binding::Module)
            ) {
                self.rebound.insert(call.receiver);
            }
            call.returned_by = match bound {
                Bound::Once(Binding::Returned(callee)) => Some(callee),
                Bound::Nowhere => None,
                Bound::Once(_) | Bound::Apart if binds_an_import(bindings, call.receiver) => return,
                Bound::Once(_) | Bound::Apart => {
                    self.hidden_receivers.push(call);
                    return;
                }
            };
        }
        if let Some(callee) = call.returned_by {
            let head = callee.split(|&byte| byte == b'.').next().unwrap_or(callee);
            let class = |local: SymbolId| {
                head.len() == callee.len()
                    && self.raw.symbols[local.0 as usize].kind == SymbolKind::Class
            };
            let spelled = match only_binding(bindings, head) {
                Bound::Once(Binding::Definition(local)) if binds_locals && class(local) => {
                    Some(Cow::Owned(format!("{{{}}}", local.0)))
                }
                Bound::Once(Binding::Imported(_) | Binding::Module) => Some(called(callee)),
                Bound::Once(_) | Bound::Apart => return,
                Bound::Nowhere => None,
            };
            if let Some(spelled) = spelled {
                self.record_returned(&call, &spelled);
                return;
            }
        }
        if let Some(outer) = self.scope_frame(call.at) {
            outer.named_calls.push(call);
        } else if let Some(callee) = call.returned_by {
            self.record_returned(&call, &called(callee));
        }
    }

    fn record_returned(&mut self, call: &NamedCall<'_>, callee: &str) {
        let receiver = String::from_utf8_lossy(call.receiver);
        self.raw.calls[call.call].receiver = Some(format!("{callee}()|{receiver}"));
    }

    // constraint: the names a class body binds reach neither its methods nor the function around the class
    fn scope_frame(&mut self, at: usize) -> Option<&mut Frame<'a>> {
        self.frames
            .iter_mut()
            .rev()
            .find(|frame| frame.kind != FrameKind::Class && frame.holds(at))
    }

    // constraint: a definition takes the name from an import that its body runs before it
    fn define(&mut self, node: Node<'_>, id: SymbolId) {
        let Some(name) = node.child_by_field_name("name") else {
            return;
        };
        let defined = &self.source[name.byte_range()];
        if self.imported.contains_key(defined)
            && let Some(frame) = self.frames.last_mut()
        {
            (frame.bindings).retain(|&(bound, binding)| {
                bound != defined || !matches!(binding, Binding::Imported(_))
            });
        }
        self.bind(name, Binding::Definition(id));
    }

    // constraint: `overload` returns a function that only raises (`Lib/typing.py`:2707-2744 of cpython), so a `def`
    // that binds the name later runs in place of the declarations, and the last one where several do; the setter and
    // the deleter of a property keep the getter the name holds
    fn join_overloads(&mut self, function: Node<'_>, scope: SymbolId, id: SymbolId) {
        let Some(name) = function.child_by_field_name("name") else {
            return;
        };
        let signature = self.raw.symbols[id.0 as usize].signature.as_deref();
        if signature.is_some_and(|signature| writer(signature).is_some()) {
            return;
        }
        let key = (scope, &self.source[name.byte_range()]);
        if self.declares_overload(function) {
            self.overloads.entry(key).or_default().declarations.push(id);
        } else if let Some(overloads) = self.overloads.get_mut(&key)
            && (overloads.definition.is_none() || !may_not_run(function, self.source))
        {
            overloads.definition = Some(id);
        }
    }

    fn declares_overload(&self, function: Node<'_>) -> bool {
        decorators(function).any(|decorator| {
            let attribute = decorator.child_by_field_name("attribute");
            if attribute.is_some_and(|name| &self.source[name.byte_range()] != b"overload") {
                return false;
            }
            let (name, meant) = decorator
                .child_by_field_name("object")
                .map_or((decorator, ImportedName::Overload), |module| {
                    (module, ImportedName::Typing)
                });
            let bound = self.binding_in_force(&self.source[name.byte_range()]);
            matches!(bound, Some(Binding::Imported(imported)) if imported == meant)
        })
    }

    // constraint: a decorator runs where the walk meets it, so of the bindings of its name the last one before it holds
    fn binding_in_force(&self, name: &[u8]) -> Option<Binding<'a>> {
        (self.binding_in_a_body(name))
            .filter(|binding| !matches!(binding, Binding::Module))
            .or_else(|| self.module_names.get(name).copied())
    }

    /// What the innermost body that binds `name` bound it to last, of the bodies around the walk.
    fn binding_in_a_body(&self, name: &[u8]) -> Option<Binding<'a>> {
        let innermost = self.frames.len().saturating_sub(1);
        (self.frames.iter().enumerate().rev())
            .filter(|&(at, frame)| at == innermost || frame.kind != FrameKind::Class)
            .filter_map(|(_, frame)| {
                frame
                    .bindings
                    .iter()
                    .rev()
                    .find(|(bound, _)| *bound == name)
            })
            .map(|&(_, binding)| binding)
            .find(|binding| !matches!(binding, Binding::Enclosing))
    }

    fn record_overloads(&mut self) {
        for Overloads {
            declarations,
            definition,
        } in std::mem::take(&mut self.overloads).into_values()
        {
            let Some(definition) = definition else {
                continue;
            };
            let key = definition.0.to_string();
            self.raw.callables.extend(
                (declarations.into_iter())
                    .take_while(|&id| id < definition)
                    .map(|declaration| {
                        Callable::new(declaration, key.clone(), CallableRole::Declaration)
                    }),
            );
            self.raw
                .callables
                .push(Callable::new(definition, key, CallableRole::Definition));
        }
    }

    fn bind_field(&mut self, node: Node<'_>, field: &str) {
        if let Some(target) = node.child_by_field_name(field) {
            self.bind(target, Binding::Value);
        }
    }

    fn bind_assigned(&mut self, assignment: Node<'_>) {
        let Some(target) = assignment.child_by_field_name("left") else {
            return;
        };
        let callee = (assignment.child_by_field_name("right"))
            .filter(|_| target.kind() == IDENTIFIER && !self.frames.is_empty())
            .and_then(|value| dotted_callee(value, self.source));
        self.bind(target, callee.map_or(Binding::Value, Binding::Returned));
    }

    // constraint: an assignment expression in a comprehension binds its name in the scope around the comprehension
    fn bind_outside_comprehensions(&mut self, node: Node<'_>) {
        let Some(name) = node.child_by_field_name("name") else {
            return;
        };
        let frame = self
            .frames
            .iter_mut()
            .rev()
            .find(|frame| frame.kind != FrameKind::Comprehension);
        match frame {
            Some(frame) => frame
                .bindings
                .push((&self.source[name.byte_range()], Binding::Value)),
            None => self.bind_in_module(name, Binding::Value),
        }
    }

    // constraint: only a value's target is read as a name; a definition's name and an import's are not
    fn bind_in_module(&mut self, name: Node<'_>, binding: Binding<'a>) {
        let name_bound = &self.source[name.byte_range()];
        let is_import = |binding| matches!(binding, Binding::Imported(_));
        if (self.module_names.insert(name_bound, binding))
            .is_some_and(|earlier| is_import(earlier) != is_import(binding))
        {
            self.rebound.insert(name_bound);
        }
        if matches!(binding, Binding::Value) {
            self.module_targets.insert(name.start_byte());
        }
    }

    // constraint: the grammar spells the alias of a `with` or `except` target as a field, and that of a `case` pattern
    // as its last child
    fn bind_alias(&mut self, node: Node<'_>) {
        let alias = node.child_by_field_name("alias").or_else(|| {
            named_child_nodes(node)
                .next_back()
                .filter(|last| last.kind() == IDENTIFIER)
        });
        if let Some(alias) = alias {
            self.bind(alias, Binding::Value);
        }
    }

    // constraint: a `case` pattern captures a bare name and compares against a dotted one, and a keyword pattern's own
    // keyword is no capture
    fn bind_capture(&mut self, node: Node<'_>) {
        let captured = named_child_nodes(node)
            .filter(|child| child.kind() == "dotted_name" && child.named_child_count() == 1)
            .filter_map(|name| name.named_child(0));
        for name in captured {
            self.bind(name, Binding::Value);
        }
    }

    // constraint: an import that may not run leaves the name to a definition of the same body
    fn bind_imported(&mut self, node: Node<'_>, is_conditional: bool) {
        let source = self.source;
        let module =
            (node.child_by_field_name("module_name")).map(|from| &source[from.byte_range()]);
        let mut cursor = node.walk();
        for imported in node.children_by_field_name("name", &mut cursor) {
            let (bound, written) = match imported.kind() {
                "aliased_import" => (
                    imported.child_by_field_name("alias"),
                    imported.child_by_field_name("name"),
                ),
                "dotted_name" => (imported.named_child(0), imported.named_child(0)),
                _ => (None, None),
            };
            let (Some(bound), Some(written)) = (bound, written) else {
                continue;
            };
            let name = &source[bound.byte_range()];
            let origin = (module, &source[written.byte_range()]);
            let frame = self.frames.last().filter(|_| is_conditional);
            if !frame.is_some_and(|frame| frame.defines(name)) {
                self.bind(bound, Binding::Imported(ImportedName::of(origin)));
            }
            if *self.imported.entry(name).or_insert(origin) != origin {
                self.rebound.insert(name);
            }
        }
    }

    // constraint: an attribute or a subscript target binds no name, and a default value or an annotation is no target
    fn bind(&mut self, target: Node<'_>, binding: Binding<'a>) {
        let mut waiting = Vec::new();
        let mut next = Some(target);
        while let Some(target) = next.take().or_else(|| waiting.pop()) {
            match target.kind() {
                IDENTIFIER => self.bind_identifier(target, binding),
                "default_parameter" | "typed_default_parameter" => {
                    waiting.extend(target.child_by_field_name("name"));
                }
                "parameters"
                | "lambda_parameters"
                | "typed_parameter"
                | "list_splat_pattern"
                | "dictionary_splat_pattern"
                | "splat_pattern"
                | "pattern_list"
                | "tuple_pattern"
                | "list_pattern"
                | "as_pattern_target"
                | "tuple"
                | "list"
                | "global_statement"
                | "nonlocal_statement" => waiting.extend(named_child_nodes(target).rev()),
                _ => {}
            }
        }
    }

    fn bind_identifier(&mut self, target: Node<'_>, binding: Binding<'a>) {
        if let Some(frame) = self.frames.last_mut() {
            frame
                .bindings
                .push((&self.source[target.byte_range()], binding));
        } else {
            self.bind_in_module(target, binding);
        }
    }

    // constraint: a definition inside a function body, a class and its members included, is local to that body
    fn push_symbol(&mut self, mut symbol: Symbol) -> SymbolId {
        symbol.flags = symbol.flags.union(self.flags);
        let id = self.raw.push_symbol(symbol);
        if self.in_function() {
            self.raw.local_symbols.push(id);
        }
        id
    }

    fn in_function(&self) -> bool {
        self.frames
            .iter()
            .any(|frame| frame.kind == FrameKind::Function)
    }

    // constraint: a free `def main` directly at module level is the one a script runs under
    // `if __name__ == "__main__":`, where a method or a nested `main` is not; the interpreter calls a special method,
    // such as `__init__` or `__enter__`, for an operator, a statement or an object it makes, and a property for an
    // attribute read
    fn function(&mut self, node: Node<'_>) -> Option<SymbolId> {
        let name = text(node.child_by_field_name("name")?, self.source);
        let owner = enclosing_classes(node, self.source);
        let accessor = (owner.as_ref()).and_then(|_| accessor_decorator(node, &name, self.source));
        let entry = match owner {
            None => name == "main" && is_module_level(node),
            Some(_) => is_special(&name) || accessor.is_some(),
        };

        let kind = if owner.is_some() {
            SymbolKind::Method
        } else {
            SymbolKind::Function
        };
        let qualified_name = owner.as_ref().map(|owner| format!("{owner}.{name}"));
        if let Some(class) = classes_around(node).next() {
            self.members.insert((class.start_byte(), name.clone()));
        }
        let mut symbol = symbol(name, qualified_name, kind, decorated_lines(node));
        symbol.owner = owner;
        symbol.signature = signature(node, self.source).map(|head| match accessor {
            Some(decorator) => format!("@{decorator} {head}"),
            None => head,
        });
        symbol.flags = symbol.flags.with_entry(entry);
        Some(self.push_symbol(symbol))
    }

    fn class(&mut self, node: Node<'_>) -> Option<SymbolId> {
        let name = text(node.child_by_field_name("name")?, self.source);
        let qualified_name =
            enclosing_classes(node, self.source).map(|chain| format!("{chain}.{name}"));
        if let Some(class) = classes_around(node).next() {
            self.members.insert((class.start_byte(), name.clone()));
        }

        let mut symbol = symbol(
            name,
            qualified_name,
            SymbolKind::Class,
            decorated_lines(node),
        );
        symbol.parents = superclasses(node, self.source);
        Some(self.push_symbol(symbol))
    }

    // constraint: only a bare identifier on the left is a symbol, so `a = b = 1` defines both and `a, b = 1, 2`
    // nothing; at module level it is a variable, and directly in a class body a field; the grammar nests `b = 1` as the
    // right side of `a`, and a node finds its parent from the root, so a chain is read from its first assignment down
    fn assignment(&mut self, node: Node<'_>) {
        let left = node.child_by_field_name("left");
        if let Some(attribute) = left.filter(|left| left.kind() == "attribute") {
            self.attribute_assignment(attribute, node);
        }
        let Some(parent) = statement_parent(node) else {
            return;
        };
        let chain = iter::successors(Some(node), |around| around.child_by_field_name("right"))
            .take_while(|nested| nested.kind() == "assignment");
        for assignment in chain {
            self.assigned_name(assignment, parent);
        }
    }

    /// Records the name that `node`, an assignment of the statement that sits in `parent`, binds.
    fn assigned_name(&mut self, node: Node<'_>, parent: Node<'_>) {
        let Some(left) =
            (node.child_by_field_name("left")).filter(|left| left.kind() == IDENTIFIER)
        else {
            return;
        };
        if parent.kind() == MODULE {
            let symbol = symbol(
                text(left, self.source),
                None,
                SymbolKind::Variable,
                lines(node),
            );
            self.push_symbol(symbol);
            return;
        }

        let in_class_body = parent.kind() == "block"
            && parent
                .parent()
                .is_some_and(|class| class.kind() == CLASS_DEFINITION);
        if !in_class_body {
            return;
        }
        let Some(owner) = enclosing_classes(parent, self.source) else {
            return;
        };
        let name = text(left, self.source);
        let class_start = parent.parent().map_or(0, |class| class.start_byte());
        if !self.members.insert((class_start, name.clone())) {
            return;
        }
        let qualified_name = format!("{owner}.{name}");
        let mut symbol = symbol(name, Some(qualified_name), SymbolKind::Field, lines(node));
        symbol.owner = Some(owner);
        // constraint: `codegen_annassign` stores no value for an annotation without one, so the class's `__dict__`
        // holds no such name and a parent's member stays what a lookup finds
        if node.child_by_field_name("right").is_none() {
            symbol.value_types = vec![String::new()];
        }
        self.push_symbol(symbol);
    }

    fn open_receiver(&mut self, function: Node<'_>, id: SymbolId) {
        if let Some(receiver) = self.method_receiver(function, id) {
            self.receivers.push(receiver);
        } else {
            self.shadow_receiver(function);
        }
    }

    fn method_receiver(&self, function: Node<'_>, id: SymbolId) -> Option<OwnReceiver<'a>> {
        let owner = self.raw.symbols[id.0 as usize].owner.clone()?;
        let class = decorated(function)
            .parent()
            .and_then(|block| block.parent())
            .filter(|class| class.kind() == CLASS_DEFINITION)?;
        if is_static(function, self.source) {
            return None;
        }
        let name = function
            .child_by_field_name("parameters")?
            .named_child(0)
            .and_then(parameter_name)?;
        Some(OwnReceiver {
            end: function.end_byte(),
            name: &self.source[name.byte_range()],
            owner,
            class: class.byte_range(),
            frames: self.frames.len().saturating_sub(1),
        })
    }

    // constraint: a function or a lambda nested in a method reaches the method's receiver, unless a parameter of its
    // own takes the receiver's name
    fn shadow_receiver(&mut self, function: Node<'_>) {
        let Some(outer) = self.receivers.last() else {
            return;
        };
        let Some(parameters) = function.child_by_field_name("parameters") else {
            return;
        };
        let shadows = named_child_nodes(parameters)
            .filter_map(parameter_name)
            .any(|name| &self.source[name.byte_range()] == outer.name);
        if shadows {
            self.receivers.push(OwnReceiver {
                end: function.end_byte(),
                name: &[],
                owner: String::new(),
                class: 0..0,
                frames: 0,
            });
        }
    }

    // constraint: the method, or a scope opened inside it, that binds the receiver's name again before the use hides
    // the receiver
    fn own_receiver(&self, object: Node<'_>) -> Option<&OwnReceiver<'a>> {
        let receiver = self.receivers.last()?;
        let name = &self.source[object.byte_range()];
        if object.kind() != IDENTIFIER || name != receiver.name {
            return None;
        }
        let rebound = self.frames[receiver.frames.min(self.frames.len())..]
            .iter()
            .flat_map(|frame| &frame.bindings)
            .any(|&(bound, binding)| {
                bound == name
                    && !receiver.is_parameter(bound)
                    && !matches!(binding, Binding::Enclosing)
            });
        (!rebound).then_some(receiver)
    }

    // constraint: an attribute an instance is given in any of its class's methods is a field of the class, declared
    // where it is first assigned, once the class body has declared its own members
    fn attribute_assignment(&mut self, attribute: Node<'_>, assignment: Node<'_>) {
        let (Some(object), Some(name)) = (
            attribute.child_by_field_name("object"),
            attribute.child_by_field_name("attribute"),
        ) else {
            return;
        };
        let Some(receiver) = self.own_receiver(object) else {
            return;
        };
        let attribute = Attribute {
            class: receiver.class.clone(),
            owner: receiver.owner.clone(),
            name: text(name, self.source),
            lines: lines(assignment),
        };
        self.attributes.push(attribute);
    }

    fn declare_attributes(&mut self, class_end: usize) {
        let declared: Vec<Attribute> = self
            .attributes
            .extract_if(.., |attribute| attribute.class.end == class_end)
            .collect();
        for Attribute {
            class,
            owner,
            name,
            lines,
        } in declared
        {
            if !self.members.insert((class.start, name.clone())) {
                continue;
            }
            let qualified_name = format!("{owner}.{name}");
            let mut symbol = symbol(name, Some(qualified_name), SymbolKind::Field, lines);
            symbol.owner = Some(owner);
            self.push_symbol(symbol);
        }
    }

    fn call(&mut self, node: Node<'_>, site_of: SymbolId) {
        self.calls_end = self.calls_end.max(node.end_byte());
        let function = node.child_by_field_name("function").unwrap_or(node);
        let name = function
            .child_by_field_name("attribute")
            .unwrap_or(function);
        let line = line(name.start_position().row);
        let at = node.start_byte();
        let source = self.source;
        if function.kind() == IDENTIFIER
            && let Some(frame) = self.frames.iter().rposition(|frame| frame.holds(at))
        {
            let in_closure = self.in_closure();
            self.frames[frame].calls.push(BareCall {
                site_of,
                callee: &source[function.byte_range()],
                line,
                at,
                in_closure,
            });
            return;
        }
        let Some((callee, receiver)) = callee(node, self.source) else {
            return;
        };
        if receiver.is_none() {
            self.mark_builtin(callee.as_bytes());
        }

        if let Some(object) =
            (function.child_by_field_name("object")).filter(|object| object.kind() == IDENTIFIER)
            && let Some(frame) = self.frames.iter().rposition(|frame| frame.holds(at))
        {
            self.frames[frame].named_calls.push(NamedCall {
                call: self.raw.calls.len(),
                at,
                receiver: &source[object.byte_range()],
                returned_by: None,
            });
        }

        let registers = receiver.is_some() && callee == "register";
        let mut call = CallRef::new(site_of, callee, receiver, line);
        call.in_closure = self.in_closure();
        self.raw.calls.push(call);
        if registers {
            self.call_registration(node, site_of, line);
        }
    }

    // constraint: `register` of a class whose metaclass is `ABCMeta` makes its one argument a virtual subclass of the
    // class and returns it (`Lib/_py_abc.py:54-70` of cpython), so it also decorates a class
    fn call_registration(&mut self, node: Node<'_>, site_of: SymbolId, line: u32) {
        let Some(arguments) = node
            .child_by_field_name("arguments")
            .filter(|arguments| arguments.kind() == "argument_list")
        else {
            return;
        };
        let mut written =
            named_child_nodes(arguments).filter(|argument| argument.kind() != "comment");
        if let (Some(registered), None) = (written.next(), written.next())
            && is_dotted(registered)
            && let Some(interface) = node
                .child_by_field_name("function")
                .and_then(|function| registered_with(function, self.source))
        {
            let [class, interface] = [registered, interface].map(|name| self.type_name(name));
            (self.raw.registrations).push(Registration::new(site_of, class, interface, line));
        }
    }

    fn decorator_registrations(&mut self, class: Node<'_>, site_of: SymbolId) {
        for decorator in decorators(class) {
            if let Some(interface) = registered_with(decorator, self.source)
                && let Some(name) = class.child_by_field_name("name")
            {
                let line = line(decorator.start_position().row);
                let class = text(name, self.source);
                let interface = self.type_name(interface);
                (self.raw.registrations).push(Registration::new(site_of, class, interface, line));
            }
        }
    }

    /// The type `name` writes, or an empty string where a body around it holds a value under the name.
    fn type_name(&self, name: Node<'_>) -> String {
        match self.binding_in_a_body(&self.source[name.byte_range()]) {
            Some(Binding::Value | Binding::Returned(_)) => String::new(),
            _ => text(name, self.source),
        }
    }

    // constraint: a definition opens a function frame of its own and a lambda one of the caller around it, so a call
    // is inside a lambda where its caller's frames hold a function frame past a function's own, as a class's or the
    // module's hold none
    fn in_closure(&self) -> bool {
        let caller = self.frames.last().map_or(FILE_SCOPE, |frame| frame.caller);
        let run = (self.frames.iter().rev()).take_while(|frame| frame.caller == caller);
        let (functions, own) = run.fold((0, false), |(functions, _), frame| {
            let function = frame.kind == FrameKind::Function;
            (functions + usize::from(function), function)
        });
        functions > usize::from(own && caller != FILE_SCOPE)
    }

    fn mark_builtin(&mut self, callee: &[u8]) {
        if BUILTINS
            .binary_search_by(|builtin| builtin.as_bytes().cmp(callee))
            .is_ok()
        {
            self.builtin_calls.push(self.raw.calls.len());
        }
    }

    // constraint: a bare call of a name that neither its scopes nor its module bind reaches the builtin of that name,
    // and the graph would bind it to a function of the name in another file
    fn drop_builtin_calls(&mut self) {
        let mut builtin_calls = self.builtin_calls.iter().copied().peekable();
        let mut at = 0;
        self.raw.calls.retain(|call| {
            let builtin = builtin_calls.next_if_eq(&at).is_some();
            at += 1;
            !builtin || self.module_names.contains_key(call.callee.as_bytes())
        });
    }

    fn push_free_call(&mut self, call: &BareCall<'_>) {
        self.mark_builtin(call.callee);
        self.push_call(call);
    }

    fn push_call(&mut self, call: &BareCall<'_>) {
        let callee = String::from_utf8_lossy(call.callee).into_owned();
        let mut pushed = CallRef::new(call.site_of, callee, None, call.line);
        pushed.in_closure = call.in_closure;
        self.raw.calls.push(pushed);
    }

    fn import(&mut self, node: Node<'_>) {
        for child in named_child_nodes(node) {
            let Some(module) = imported_name(child, self.source) else {
                continue;
            };
            let alias = alias(child, self.source).unwrap_or_default();
            let bound = if alias.is_empty() {
                module.split('.').next().unwrap_or(&module)
            } else {
                &alias
            };
            let scope = self.body_around(bound);
            let mut directive =
                RawDirective::new(MODULE_FORM, module, line(node.start_position().row));
            directive.names = vec![alias, scope];
            self.raw.directives.push(directive);
        }
    }

    // constraint: a wildcard import leaves the names empty, which the resolver reads as the module alone, as it reads
    // a from-import that names nothing
    fn import_from(&mut self, node: Node<'_>, is_conditional: bool) {
        let Some(module) = node.child_by_field_name("module_name") else {
            return;
        };
        let mut cursor = node.walk();
        let mut names: Vec<String> = node
            .children_by_field_name("name", &mut cursor)
            .filter_map(|name| imported_name(name, self.source))
            .collect();
        let aliases: Vec<String> = node
            .children_by_field_name("name", &mut cursor)
            .filter(|name| matches!(name.kind(), "dotted_name" | "aliased_import"))
            .map(|name| alias(name, self.source).unwrap_or_default())
            .collect();
        let scopes: Vec<String> = (names.iter().zip(&aliases))
            .map(|(name, alias)| if alias.is_empty() { name } else { alias })
            .map(|bound| self.body_around(bound))
            .collect();
        names.extend(aliases);
        names.extend(scopes);

        let form = if is_conditional {
            CONDITIONAL_IMPORT_FORM
        } else {
            IMPORT_FORM
        };
        let mut directive = RawDirective::new(
            form,
            text(module, self.source),
            line(node.start_position().row),
        );
        directive.names = names;
        self.raw.directives.push(directive);
    }

    /// The place of the definition whose body binds `name` where the walk stands, or an empty string where the module
    /// does.
    fn body_around(&self, name: &str) -> String {
        let is_the_module_s = |&(bound, binding): &(&[u8], Binding<'_>)| {
            bound == name.as_bytes() && matches!(binding, Binding::Module)
        };
        (self.frames.last())
            .filter(|frame| !frame.bindings.iter().any(is_the_module_s))
            .map_or_else(String::new, |frame| frame.caller.0.to_string())
    }

    fn open_module(&mut self, node: Node<'_>, module: String) {
        let line = line(node.start_position().row);
        self.raw
            .directives
            .push(RawDirective::new(OPEN_FORM, module, line));
    }

    // constraint: `globals()` is the module's own namespace (`Doc/builtins/functions.rst` of cpython, globals), so
    // `globals()[name] = value` and `globals().update(names)` bind names the file does not spell
    fn open_through_globals(&mut self, call: Node<'_>) {
        let source = self.source;
        let is = |node: Option<Node<'_>>, text: &[u8]| {
            node.is_some_and(|node| &source[node.byte_range()] == text)
        };
        if !is(call.child_by_field_name("function"), b"globals") {
            return;
        }
        let Some(parent) = call.parent() else {
            return;
        };
        let writes = match parent.kind() {
            "subscript" => (parent.parent())
                .is_some_and(|around| around.child_by_field_name("left") == Some(parent)),
            "attribute" => {
                let method = parent.child_by_field_name("attribute");
                is(method, b"update") || is(method, b"setdefault")
            }
            _ => false,
        };
        if writes {
            self.open_module(call, String::new());
        }
    }

    // constraint: `sys.modules` maps each module's name to the module (`Doc/library/sys.rst` of cpython, modules), so
    // code that takes its own entry can replace the module or set a name on it
    fn open_through_registry(&mut self, subscript: Node<'_>) {
        let (Some(registry), Some(key)) = (
            subscript.child_by_field_name("value"),
            subscript.child_by_field_name("subscript"),
        ) else {
            return;
        };
        let is_registry = registry
            .child_by_field_name("attribute")
            .is_some_and(|name| &self.source[name.byte_range()] == b"modules");
        if !is_registry {
            return;
        }
        let key_text = &self.source[key.byte_range()];
        if key_text == b"__name__" {
            self.open_module(subscript, String::new());
        } else if key.kind() == "string"
            && let Some(name) = named_child_nodes(key).find(|part| part.kind() == "string_content")
        {
            self.open_module(subscript, text(name, self.source));
        }
    }

    // constraint: a class evaluates its bases in the scope around it, so one that a function or a class body binds to a
    // value is not what an import of the file binds
    fn drop_hidden_bases(&mut self) {
        for base in &self.hidden_bases {
            if self.imported.contains_key(base.name) {
                let parents = &mut self.raw.symbols[base.class.0 as usize].parents;
                parents.retain(|parent| parent.as_bytes() != base.name);
            }
        }
    }

    fn mark_hidden_receivers(&mut self) {
        for call in std::mem::take(&mut self.hidden_receivers) {
            if self.imported.contains_key(call.receiver) {
                self.record_returned(&call, "");
            }
        }
    }

    fn record_rebound_imports(&mut self) {
        let mut names: Vec<String> = (self.rebound.iter())
            .filter(|&name| self.imported.contains_key(name))
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .collect();
        if names.is_empty() {
            return;
        }
        names.sort_unstable();
        let mut directive = RawDirective::new(REBOUND_FORM, String::new(), 1);
        directive.names = names;
        self.raw.directives.push(directive);
    }

    // constraint: a future feature cannot be aliased, so its names are read as written
    fn future_import(&mut self, node: Node<'_>) {
        let mut cursor = node.walk();
        let names = node
            .children_by_field_name("name", &mut cursor)
            .map(|name| text(name, self.source))
            .collect();

        let mut directive = RawDirective::new(
            FUTURE_FORM,
            "__future__".to_owned(),
            line(node.start_position().row),
        );
        directive.names = names;
        self.raw.directives.push(directive);
    }
}

// constraint: `Symbol::new` copies its name into the qualified name, so a symbol qualified by its classes starts
// unnamed, which allocates nothing, and then takes both names
fn symbol(
    name: String,
    qualified_name: Option<String>,
    kind: SymbolKind,
    [start, end]: [u32; 2],
) -> Symbol {
    let mut symbol = match qualified_name {
        Some(qualified_name) => {
            let mut symbol = Symbol::new(String::new(), kind, start, end);
            symbol.name = name;
            symbol.qualified_name = qualified_name;
            symbol
        }
        None => Symbol::new(name, kind, start, end),
    };
    symbol.exported = is_exported(&symbol.name);
    symbol
}

fn lines(node: Node<'_>) -> [u32; 2] {
    [
        line(node.start_position().row),
        line(node.end_position().row),
    ]
}

// constraint: a decorated definition starts at its first decorator, which a reader sees as part of it
fn decorated_lines(node: Node<'_>) -> [u32; 2] {
    [
        line(decorated(node).start_position().row),
        line(node.end_position().row),
    ]
}

fn imported_name(node: Node<'_>, source: &[u8]) -> Option<String> {
    match node.kind() {
        "dotted_name" => Some(text(node, source)),
        "aliased_import" => node
            .child_by_field_name("name")
            .map(|name| text(name, source)),
        _ => None,
    }
}

fn alias(node: Node<'_>, source: &[u8]) -> Option<String> {
    node.child_by_field_name("alias")
        .map(|alias| text(alias, source))
}

// constraint: the grammar wraps an assignment in an `expression_statement`, so the statement's parent is what the
// assignment sits in
fn statement_parent(node: Node<'_>) -> Option<Node<'_>> {
    node.parent()
        .filter(|parent| parent.kind() == EXPRESSION_STATEMENT)
        .and_then(|statement| statement.parent())
}

fn decorated(node: Node<'_>) -> Node<'_> {
    node.parent()
        .filter(|parent| parent.kind() == "decorated_definition")
        .unwrap_or(node)
}

/// Whether `function` sits in an `except` clause or under `if TYPE_CHECKING:`, which is false where the code runs.
fn may_not_run(function: Node<'_>, source: &[u8]) -> bool {
    let checks_types = |branch: Node<'_>, block| {
        branch.child_by_field_name("consequence") == Some(block)
            && branch
                .child_by_field_name("condition")
                .is_some_and(|condition| {
                    let name = condition
                        .child_by_field_name("attribute")
                        .unwrap_or(condition);
                    &source[name.byte_range()] == b"TYPE_CHECKING"
                })
    };
    iter::successors(function.parent(), Node::parent)
        .take_while(|around| !matches!(around.kind(), FUNCTION_DEFINITION | CLASS_DEFINITION))
        .any(|around| {
            around.kind() == "except_clause"
                || (around.parent()).is_some_and(|branch| checks_types(branch, around))
        })
}

/// Whether `import` sits in an arm of an `if` or a `try` of the body that holds it, a `finally` aside.
fn is_conditional(import: Node<'_>) -> bool {
    let is_branch = |node: Node<'_>| matches!(node.kind(), "if_statement" | "try_statement");
    iter::successors(import.parent(), Node::parent)
        .take_while(|around| !matches!(around.kind(), FUNCTION_DEFINITION | CLASS_DEFINITION))
        .any(|around| around.kind() != "finally_clause" && around.parent().is_some_and(is_branch))
}

fn is_special(name: &str) -> bool {
    name.len() > 4 && name.starts_with("__") && name.ends_with("__")
}

/// The decorator that makes `function`, a method of `name`, a property's accessor, as written after its `@`.
fn accessor_decorator(function: Node<'_>, name: &str, source: &[u8]) -> Option<String> {
    decorators(function)
        .map(|decorator| text(decorator, source))
        .find(|written| makes_an_accessor(written, name))
}

fn is_static(function: Node<'_>, source: &[u8]) -> bool {
    decorators(function)
        .any(|written| text(written, source).rsplit('.').next() == Some("staticmethod"))
}

/// The class `expression` calls `register` of, as written, where that class is a name or a chain of names.
fn registered_with<'n>(expression: Node<'n>, source: &[u8]) -> Option<Node<'n>> {
    if expression.kind() != "attribute" {
        return None;
    }
    let attribute = expression.child_by_field_name("attribute")?;
    if source.get(attribute.byte_range()) != Some(b"register".as_slice()) {
        return None;
    }
    (expression.child_by_field_name("object")).filter(|object| is_dotted(*object))
}

/// The chain of attributes `node` reads from a name of [`OWN_TYPE_RECEIVERS`], `self.io.raw`, without the space or the
/// comments between its names.
fn own_field(node: Node<'_>, source: &[u8]) -> Option<String> {
    let object = node.child_by_field_name("object")?;
    let attribute = node.child_by_field_name("attribute")?;
    let mut chain = if object.kind() == IDENTIFIER {
        let root = &source[object.byte_range()];
        (OWN_TYPE_RECEIVERS.iter())
            .find(|name| name.as_bytes() == root)
            .map(|name| (*name).to_owned())
    } else {
        own_field(object, source)
    }?;
    chain.push('.');
    chain.push_str(&String::from_utf8_lossy(&source[attribute.byte_range()]));
    Some(chain)
}

/// How the bindings of one scope bind a name.
enum Bound<'a> {
    /// Not at all, or as a name a function around the scope binds.
    Nowhere,
    /// Once, or every time to what a call of the same name returns.
    Once(Binding<'a>),
    /// To more than one thing.
    Apart,
}

fn only_binding<'a>(bindings: &[(&'a [u8], Binding<'a>)], name: &[u8]) -> Bound<'a> {
    let mut bound = (bindings.iter())
        .filter(|&&(bound, _)| bound == name)
        .map(|&(_, binding)| binding);
    let Some(first) = bound.next() else {
        return Bound::Nowhere;
    };
    let alike = bound.all(|binding| match (first, binding) {
        (Binding::Returned(first), Binding::Returned(other)) => first == other,
        (Binding::Imported(_), Binding::Imported(_)) => true,
        _ => false,
    });
    match first {
        _ if !alike => Bound::Apart,
        Binding::Enclosing => Bound::Nowhere,
        _ => Bound::Once(first),
    }
}

/// Whether the bindings of one scope take `name` from an import or from the module.
fn binds_an_import(bindings: &[(&[u8], Binding<'_>)], name: &[u8]) -> bool {
    (bindings.iter()).any(|&(bound, binding)| {
        bound == name && matches!(binding, Binding::Imported(_) | Binding::Module)
    })
}

/// The name or the chain of names `value` calls, where it is a call of one written without a break.
fn dotted_callee<'a>(value: Node<'_>, source: &'a [u8]) -> Option<&'a [u8]> {
    let callee = (value.kind() == "call")
        .then(|| value.child_by_field_name("function"))
        .flatten()
        .filter(|callee| is_dotted(*callee))?;
    let written = &source[callee.byte_range()];
    (!written.iter().any(u8::is_ascii_whitespace)).then_some(written)
}

/// `callee`, a name or a chain of names, spelled as a call of it records its receiver and its name: a chain past one
/// name keeps its last name alone, `.C` for `a.b.C`.
fn called(callee: &[u8]) -> Cow<'_, str> {
    let callee = String::from_utf8_lossy(callee);
    match callee.rsplit_once('.') {
        Some((object, name)) if object.contains('.') => Cow::Owned(format!(".{name}")),
        _ => callee,
    }
}

fn is_dotted(node: Node<'_>) -> bool {
    match node.kind() {
        IDENTIFIER => true,
        "attribute" => node.child_by_field_name("object").is_some_and(is_dotted),
        _ => false,
    }
}

fn decorators(function: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    (function.parent().into_iter())
        .filter(|parent| parent.kind() == "decorated_definition")
        .flat_map(named_child_nodes)
        .filter(|decorator| decorator.kind() == "decorator")
        .filter_map(|decorator| decorator.named_child(0))
}

fn parameter_name(parameter: Node<'_>) -> Option<Node<'_>> {
    let name = match parameter.kind() {
        IDENTIFIER => Some(parameter),
        "default_parameter" | "typed_default_parameter" => parameter.child_by_field_name("name"),
        "typed_parameter" | "list_splat_pattern" | "dictionary_splat_pattern" => {
            parameter.named_child(0)
        }
        _ => None,
    };
    name.filter(|name| name.kind() == IDENTIFIER)
}

fn is_exported(name: &str) -> bool {
    !name.starts_with('_')
}

fn is_module_level(node: Node<'_>) -> bool {
    decorated(node)
        .parent()
        .is_some_and(|parent| parent.kind() == MODULE)
}

// constraint: the chain stops at the nearest function, so a definition nested in a function is never a member of a
// class around that function
fn classes_around(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    iter::successors(node.parent(), Node::parent)
        .take_while(|ancestor| ancestor.kind() != FUNCTION_DEFINITION)
        .filter(|ancestor| ancestor.kind() == CLASS_DEFINITION)
}

fn enclosing_classes(node: Node<'_>, source: &[u8]) -> Option<String> {
    let mut names = classes_around(node)
        .map(|class| Some(text(class.child_by_field_name("name")?, source)))
        .collect::<Option<Vec<_>>>()?;
    if names.is_empty() {
        return None;
    }

    names.reverse();
    Some(names.join("."))
}

fn superclasses(node: Node<'_>, source: &[u8]) -> Vec<String> {
    let Some(arguments) = node.child_by_field_name("superclasses") else {
        return Vec::new();
    };

    written_bases(arguments)
        .map(|base| text(base, source))
        .collect()
}

/// The names and the chains of names that `bases` writes, that of the value it subscripts for a subscripted one.
fn written_bases(bases: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    child_nodes(bases)
        .filter_map(|child| match child.kind() {
            "subscript" => child.child_by_field_name("value"),
            _ => Some(child),
        })
        .filter(|base| matches!(base.kind(), IDENTIFIER | "attribute"))
}

// constraint: a member call on anything but a name or a field of the caller's own value records the empty receiver, a
// call on a value of no known type
fn callee(node: Node<'_>, source: &[u8]) -> Option<(String, Option<String>)> {
    let function = node.child_by_field_name("function")?;

    match function.kind() {
        IDENTIFIER => Some((text(function, source), None)),
        "attribute" => {
            let receiver = function.child_by_field_name("object").map(|object| {
                if object.kind() == IDENTIFIER {
                    text(object, source)
                } else {
                    own_field(object, source).unwrap_or_default()
                }
            });
            let attribute = function.child_by_field_name("attribute")?;
            Some((text(attribute, source), receiver))
        }
        _ => None,
    }
}
