use std::collections::HashMap;

use kartta_lang::scalar::Scalar;
use kartta_lang::tree::text;
use kartta_lang::{Access, CallRef, Receiver, UseRef};
use tree_sitter::Node;

use super::data::data_declarator;
use super::declarator::qualified_terminal;
use super::name::template_arguments;
use super::{Replayer, is_misread_type, line};

/// The names the bodies around the walk declare, each visible from its declaration to the end of the block that
/// declares it, the latest of a name shadowing the ones before it. A name is declared by every declarator the crate's
/// data symbols follow, a reference declarator's unnamed child, a range-for, a structured binding and an init-capture.
#[derive(Default)]
pub(super) struct Locals<'s> {
    declared: Vec<Local<'s>>,
    latest: HashMap<&'s str, usize>,
}

struct Local<'s> {
    name: &'s str,
    end: usize,
    holds: Holds<'s>,
    elements: Elements<'s>,
    scalar: Option<Scalar>,
    shadows: Option<usize>,
}

/// The class an element of a declared name holds, by how many pointers down from the name it lies: one for `.` on the
/// element, two for `->`.
type Elements<'s> = [Option<&'s str>; 2];

/// What a declared name holds, the classes its elements hold, and the builtin arithmetic type it has, if any.
type Held<'s> = (Holds<'s>, Elements<'s>, Option<Scalar>);

/// The class a declaration's type spells, the class its first template argument names with how many pointers down,
/// and the builtin arithmetic type it names, if any.
type Spelled<'s> = (Option<&'s str>, Option<(&'s str, usize)>, Option<Scalar>);

const UNKNOWN: Held<'static> = (Holds::Unknown, [None; 2], None);

/// What a declared name holds, as far as its declaration spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds<'s> {
    /// A value of the owner its type names, or a reference to one.
    Value(&'s str),
    /// A pointer to a value of the owner its type names.
    Pointer(&'s str),
    /// What no owner names: `auto`, a builtin, a template parameter.
    Unknown,
}

impl<'s> Locals<'s> {
    fn declare(&mut self, name: &'s str, end: usize, (holds, elements, scalar): Held<'s>) {
        let shadows = self.latest.insert(name, self.declared.len());
        self.declared.push(Local {
            name,
            end,
            holds,
            elements,
            scalar,
            shadows,
        });
    }

    /// The builtin arithmetic type the latest declaration of `name` gives it, where it declares a value or a reference
    /// of one.
    pub(super) fn scalar(&self, name: &str) -> Option<Scalar> {
        self.latest
            .get(name)
            .and_then(|&index| self.declared[index].scalar)
    }

    pub(super) fn close(&mut self, start: usize) {
        while let Some(local) = self.declared.pop_if(|local| local.end <= start) {
            match local.shadows {
                Some(index) => self.latest.insert(local.name, index),
                None => self.latest.remove(local.name),
            };
        }
    }

    pub(super) fn declares(&self, name: &str) -> bool {
        self.latest.contains_key(name)
    }

    fn local(&self, name: &str) -> Option<&Local<'s>> {
        self.latest.get(name).map(|&index| &self.declared[index])
    }

    fn holds(&self, name: &str) -> Option<Holds<'s>> {
        self.latest
            .get(name)
            .map(|&index| self.declared[index].holds)
    }

    fn element(&self, name: &str, arrow: bool) -> Option<&'s str> {
        let index = *self.latest.get(name)?;
        self.declared[index].elements[usize::from(arrow)]
    }
}

const BLOCKS: [&str; 11] = [
    "compound_statement",
    "for_statement",
    "for_range_loop",
    "if_statement",
    "while_statement",
    "do_statement",
    "switch_statement",
    "case_statement",
    "catch_clause",
    "lambda_expression",
    "function_definition",
];

impl<'s, 't> Replayer<'s, 't> {
    pub(super) fn handle_in_body(&mut self, node: Node<'t>) {
        match node.kind() {
            "declaration" => {
                if let Some(block) = self
                    .ancestors
                    .iter()
                    .rev()
                    .find(|ancestor| BLOCKS.contains(&ancestor.kind()))
                {
                    self.declare(node, block.end_byte());
                }
            }
            "parameter_declaration"
            | "optional_parameter_declaration"
            | "variadic_parameter_declaration" => {
                if let Some(end) = self.parameter_scope_end() {
                    self.declare(node, end);
                }
            }
            "for_range_loop" => self.declare(node, node.end_byte()),
            "lambda_capture_initializer" => self.declare_capture(node),
            _ if !self.in_body(node) => {}
            "identifier" => self.record_name(node),
            "qualified_identifier" => self.record_qualified(node),
            "field_expression" => self.record_member(node),
            "field_initializer" => self.record_initialized_field(node),
            "initializer_pair" => self.record_designated_field(node),
            _ => {}
        }
    }

    // constraint: an initializer outside every body names a value or a function the file's scope reaches, as a table
    // of handlers does; the use has no symbol to resolve from, so the graph keeps only the name, and a lambda there
    // declares locals the walk does not follow
    pub(super) fn handle_at_file_scope(&mut self, node: Node<'t>) {
        if !matches!(node.kind(), "identifier" | "qualified_identifier") {
            return;
        }
        let Some(&parent) = self.ancestors.last() else {
            return;
        };
        let used = if parent.kind() == "field_declaration" {
            fills(parent, "default_value", node)
        } else {
            is_used(node, parent)
        };
        if !used || !self.in_file_scope_initializer(node) {
            return;
        }
        let name = if node.kind() == "identifier" {
            node
        } else {
            match qualified_terminal(node).0 {
                Some(terminal) if terminal.kind() == "identifier" => terminal,
                _ => return,
            }
        };
        let access = self.access_of(node);
        self.push_site(name, (text(name, self.source), Receiver::Bare, access));
    }

    fn in_file_scope_initializer(&self, node: Node<'_>) -> bool {
        let mut child = node;
        for &ancestor in self.ancestors.iter().rev() {
            match ancestor.kind() {
                "lambda_expression" => return false,
                "init_declarator" => return fills(ancestor, "value", child),
                "field_declaration" => return fills(ancestor, "default_value", child),
                _ => child = ancestor,
            }
        }
        false
    }

    // constraint: a definition's head before its initializer list and body reads no value; what the grammar finds
    // there is most often an annotation macro read as a name, `PX_FORCE_INLINE void f()`
    fn in_body(&self, node: Node<'_>) -> bool {
        self.functions
            .last()
            .is_some_and(|function| node.start_byte() >= function.body)
    }

    // constraint: a parameter list reaches past its declarator only for a function's body, a lambda's or a handler's;
    // the parameters of a prototype, of a function pointer or of a template declare nothing a body reads
    fn parameter_scope_end(&self) -> Option<usize> {
        self.ancestors
            .iter()
            .rev()
            .find(|ancestor| {
                ancestor.kind() != "parameter_list" && !ancestor.kind().ends_with("declarator")
            })
            .filter(|scope| {
                matches!(
                    scope.kind(),
                    "function_definition" | "lambda_expression" | "catch_clause"
                )
            })
            .map(Node::end_byte)
    }

    fn declare(&mut self, declaration: Node<'_>, end: usize) {
        let written = declaration
            .child_by_field_name("type")
            .filter(|written| !is_misread_type(*written, self.source));
        let owner = written.and_then(|written| self.owner_spelled(written));
        let reached = owner
            .and(written)
            .and_then(|written| self.pointee_named(written));
        let scalar = written.and_then(|written| self.declared_scalar(written));
        let mut cursor = declaration.walk();
        for declarator in declaration.children_by_field_name("declarator", &mut cursor) {
            let scalar = scalar.filter(|_| holds_its_type(declarator));
            self.declare_names(declarator, (owner, reached, scalar), end);
        }
    }

    /// Declares the names `declarator` declares, of the class `owner` a declaration's type spells and the class
    /// `reached` its first template argument names, as many pointers down as `pointee_named` tells.
    fn declare_names(
        &mut self,
        declarator: Node<'_>,
        (owner, reached, scalar): Spelled<'s>,
        end: usize,
    ) {
        let (mut declarator, mut owner) = (declarator, owner);
        loop {
            if let Some((name, pointer)) = data_declarator(declarator, self.source) {
                let holds = match (owner, pointer) {
                    (Some(owner), None) => Holds::Value(owner),
                    (Some(owner), Some(_)) => Holds::Pointer(owner),
                    (None, _) => Holds::Unknown,
                };
                let elements = elements_of(owner, declarator, reached);
                return self.declare_name(name, end, (holds, elements, scalar));
            }
            let inner = match declarator.kind() {
                "structured_binding_declarator" => {
                    return self.declare_bound_names(declarator, end);
                }
                "init_declarator" => declarator.child_by_field_name("declarator"),
                "reference_declarator"
                | "variadic_declarator"
                | "attributed_declarator"
                | "parenthesized_declarator" => {
                    owner = None;
                    declarator.named_child(0)
                }
                _ => None,
            };
            let Some(inner) = inner else {
                return;
            };
            declarator = inner;
        }
    }

    fn declare_name(&mut self, name: Node<'_>, end: usize, held: Held<'s>) {
        if let Some(name) = self.borrowed(name) {
            self.locals.declare(name, end, held);
        }
    }

    fn declare_bound_names(&mut self, declarator: Node<'_>, end: usize) {
        let source = self.source;
        let mut cursor = declarator.walk();
        let names = declarator
            .named_children(&mut cursor)
            .filter_map(|name| borrowed(source, name));
        for name in names {
            self.locals.declare(name, end, UNKNOWN);
        }
    }

    fn declare_capture(&mut self, capture: Node<'_>) {
        let lambda = self
            .ancestors
            .iter()
            .rev()
            .find(|ancestor| ancestor.kind() == "lambda_expression");
        if let (Some(lambda), Some(name)) = (lambda, capture.child_by_field_name("left"))
            && let Some(name) = self.borrowed(name)
        {
            self.locals.declare(name, lambda.end_byte(), UNKNOWN);
        }
    }

    // constraint: `->` on a value of a class template calls its `operator->`, which a smart pointer, an optional or a
    // handle aims at the class its first argument names, `Lock` of `eastl::unique_ptr<Lock>`, and `[]` calls its
    // `operator[]`, which a sequence aims at the same class, `Lock` of `Tab<Lock>`; a template without the operator
    // does not compile under it, so no call reads the class through one
    /// The class a class template's first argument names, and how many pointers from a value of the template it
    /// lies: one, and one more for an argument written as a pointer, `Tab<Lock *>`.
    pub(super) fn pointee_named(&self, written: Node<'_>) -> Option<(&'s str, usize)> {
        let mut template = written;
        while template.kind() == "qualified_identifier" {
            template = template.child_by_field_name("name")?;
        }
        let first = template
            .child_by_field_name("arguments")
            .filter(|_| template.kind() == "template_type")?
            .named_child(0)
            .filter(|first| first.kind() == "type_descriptor")?;
        let pointers = match first.child_by_field_name("declarator") {
            None => 1,
            Some(declarator)
                if declarator.kind() == "abstract_pointer_declarator"
                    && declarator.child_by_field_name("declarator").is_none() =>
            {
                2
            }
            Some(_) => return None,
        };
        self.owner_named(first.child_by_field_name("type")?)
            .map(|class| (class, pointers))
    }

    /// The class a type names as a field's value type spells it: with the scopes it writes and without its template's
    /// arguments, which a list of value types joined at a comma cannot hold.
    pub(super) fn owner_named(&self, written: Node<'_>) -> Option<&'s str> {
        let (spelled, _, name) = owner_type(written)?;
        self.borrowed(name)
            .filter(|owner| !self.is_template_parameter(owner))
            .map(|owner| self.scoped(spelled, name).unwrap_or(owner))
    }

    /// The class a type names as a receiver spells it: with the scopes and the template's arguments it writes,
    /// `ns::Box<bool>`, which tell a specialization apart from its primary template.
    pub(super) fn owner_spelled(&self, written: Node<'_>) -> Option<&'s str> {
        let (spelled, end, name) = owner_type(written)?;
        self.borrowed(name)
            .filter(|owner| !self.is_template_parameter(owner))
            .map(|owner| self.argued(spelled, end).unwrap_or(owner))
    }

    // constraint: a class keeps the scopes its spelling writes, `b::Widget` or `::b::Widget`, which tell namesakes of
    // two namespaces apart; a spelling that holds anything but names and `::`, a template's arguments or a space, is
    // left to the bare name
    fn scoped(&self, from: Node<'_>, name: Node<'_>) -> Option<&'s str> {
        std::str::from_utf8(&self.source[from.start_byte()..name.end_byte()])
            .ok()
            .filter(|spelled| spelled.bytes().all(is_name_byte))
    }

    // constraint: a receiver keeps the arguments its scopes' templates take, whatever they hold, as well as the scopes;
    // a spelling that holds anything else outside them but names and `::`, a space most often, is left to the bare
    // name
    fn argued(&self, from: Node<'_>, to: Node<'_>) -> Option<&'s str> {
        std::str::from_utf8(&self.source[from.start_byte()..to.end_byte()])
            .ok()
            .filter(|spelled| is_argued_name(spelled))
    }

    // constraint: a name the file's walk cannot see declared is kept, since an included file may declare it, and the
    // graph binds only the ones some file declares
    fn record_name(&mut self, node: Node<'t>) {
        let Some(name) = self.borrowed(node) else {
            return;
        };
        if self.locals.holds(name).is_some() || self.is_template_parameter(name) {
            return;
        }
        if self
            .ancestors
            .last()
            .is_some_and(|&parent| is_used(node, parent))
        {
            let access = self.access_of(node);
            self.push_site(node, (name.to_owned(), Receiver::Bare, access));
        }
    }

    // constraint: a qualified name names a member of the class or the namespace its scope spells, so the use is on the
    // scope as a declaration's class is spelled, up to the scope's last segment; a name written from the root alone is
    // bare
    fn record_qualified(&mut self, node: Node<'t>) {
        let Some(&parent) = self.ancestors.last() else {
            return;
        };
        if !is_used(node, parent) {
            return;
        }
        let (Some(name), scope) = qualified_terminal(node) else {
            return;
        };
        if name.kind() != "identifier" {
            return;
        }
        let receiver = match scope {
            None => Receiver::Bare,
            Some(scope) => {
                let segment = match scope.kind() {
                    "namespace_identifier" | "type_identifier" => Some(scope),
                    "template_type" => scope.child_by_field_name("name"),
                    _ => None,
                };
                let Some(segment) = segment else {
                    return;
                };
                Receiver::Path(
                    self.argued(node, scope)
                        .map_or_else(|| text(segment, self.source), str::to_owned),
                )
            }
        };
        let access = self.access_of(node);
        self.push_site(name, (text(name, self.source), receiver, access));
    }

    // constraint: the operand of `.` or `->` names a type only where the walk saw it declared as a value of one, or
    // a pointer to one for `->`, or reads fields of such an operand, or indexes a local or a parameter whose element
    // holds one, or is or indexes a name a member's body does not declare, which C++ reads as `(*this).name`
    // ([expr.prim.id.general], cpp-draft source/expressions.tex:1461); any other operand records the empty path
    fn record_member(&mut self, node: Node<'t>) {
        let (Some(operand), Some(field)) = (
            node.child_by_field_name("argument"),
            node.child_by_field_name("field")
                .filter(|field| field.kind() == "field_identifier"),
        ) else {
            return;
        };
        let arrow = match node
            .child_by_field_name("operator")
            .map(|operator| operator.kind())
        {
            Some("->") => true,
            Some(".") => false,
            _ => return,
        };
        let called = self.ancestors.last().is_some_and(|&parent| {
            parent.kind() == "call_expression" && fills(parent, "function", node)
        });
        if called {
            return;
        }
        let chained = match operand.kind() {
            "field_expression" => true,
            "subscript_expression" => {
                operand
                    .child_by_field_name("argument")
                    .is_some_and(|indexed| match indexed.kind() {
                        "field_expression" => true,
                        "identifier" => self.is_undeclared_in_a_member(indexed),
                        _ => false,
                    })
            }
            _ => false,
        };
        let receiver = match operand.kind() {
            "this" => Receiver::Own,
            "identifier" => {
                Receiver::Path(self.spelled_operand(operand, arrow).unwrap_or_default())
            }
            "subscript_expression" if !chained => Receiver::Path(self.element_path(operand, arrow)),
            _ if chained => {
                Receiver::Path(self.spelled_operand(operand, arrow).unwrap_or_default())
            }
            _ => Receiver::Path(String::new()),
        };
        let access = self.access_of(node);
        if self.objc_copy && !arrow {
            self.push_accessor_calls(operand, field, access);
        }
        self.push_site(field, (text(field, self.source), receiver, access));
    }

    // constraint: C++ takes no member of a pointer with `.`, so `.` on `this`, which the Objective-C copy writes for
    // `self`, or on a name declared as a pointer to a class is Objective-C's property syntax
    /// The class whose property `.` on `operand` reads: the caller's for `this`, the pointee's for a name declared as
    /// a pointer, none for any other operand.
    fn property_owner(&self, operand: Node<'_>) -> Option<&str> {
        match operand.kind() {
            "this" => self.callers_owner(),
            "identifier" => match self
                .borrowed(operand)
                .and_then(|name| self.locals.holds(name))
            {
                Some(Holds::Pointer(owner)) => Some(owner),
                _ => None,
            },
            _ => None,
        }
    }

    // constraint: a property's read sends its getter and a write its setter, an update both
    // (`ObjCPropertyOpBuilder::buildGet` and `buildSet`, clang/lib/Sema/SemaPseudoObject.cpp:727 and :760), named by
    // the property where its declaration names none (`SelectorTable::constructSetterName`,
    // clang/lib/Basic/IdentifierTable.cpp:758)
    /// Records the accessor calls `.` on `operand` sends for the property `field`, where it reads one, each marked as
    /// a send.
    fn push_accessor_calls(&mut self, operand: Node<'_>, field: Node<'_>, access: Access) {
        let Some(class) = self.property_owner(operand) else {
            return;
        };
        let name = text(field, self.source);
        let setter =
            matches!(access, Access::Write | Access::Update).then(|| crate::objc::setter_of(&name));
        let getter = matches!(access, Access::Read | Access::Update).then_some(name);
        let calls = [getter, setter].map(|callee| {
            callee.map(|callee| {
                let mut call = CallRef::new(
                    self.caller(),
                    callee,
                    Some(class.to_owned()),
                    line(field.start_position().row),
                );
                call.calls_a_method = true;
                call.sends_a_message = true;
                call
            })
        });
        self.raw.calls.extend(calls.into_iter().flatten());
    }

    /// The receiver of a member call on its operand, as `spelled_operand` spells it; else empty.
    pub(super) fn called_owner(&self, call: Node<'_>) -> String {
        let Some(function) = call
            .child_by_field_name("function")
            .filter(|function| function.kind() == "field_expression")
        else {
            return String::new();
        };
        let (Some(operand), Some(operator)) = (
            function.child_by_field_name("argument"),
            function.child_by_field_name("operator"),
        ) else {
            return String::new();
        };
        self.spelled_operand(operand, operator.kind() == "->")
            .unwrap_or_default()
    }

    /// The receiver an operand taken by `->` or `.` spells: the class a local or a parameter is declared as, as
    /// `declared_owner` reads it, or the class an element of it holds, as `element_owner` reads it, followed by a link
    /// for each field the operand reads through, the operator that takes what comes after the field, then the field,
    /// `Out.value` for `o.value.f()` and `Out->next.value` for `o.next->value.f()` with `Out o`, before a `[]` for
    /// an element of it; in a member, a name the body does not declare, `lock` or `this->lock`, is a link of its own
    /// with no class before it, `.lock` or `.lock.inner`, which may be a field of the caller's class or of a base, or a
    /// namespace's value, for the graph to tell apart. `None` where the operand's first name has no class.
    fn spelled_operand(&self, operand: Node<'_>, arrow: bool) -> Option<String> {
        let mut spelled = String::new();
        self.spell_operand(operand, arrow, &mut spelled)?;
        Some(spelled)
    }

    fn spell_operand(&self, operand: Node<'_>, arrow: bool, spelled: &mut String) -> Option<()> {
        let (operand, element) = match operand.kind() {
            "subscript_expression" => (operand.child_by_field_name("argument")?, "[]"),
            _ => (operand, ""),
        };
        let field = match operand.kind() {
            "identifier" if self.is_undeclared_in_a_member(operand) => self.borrowed(operand)?,
            "identifier" if element.is_empty() => {
                spelled.push_str(self.declared_owner(operand, arrow));
                return Some(());
            }
            "identifier" => {
                spelled.push_str(self.element_owner(operand, arrow));
                return Some(());
            }
            "field_expression" => {
                let (Some(inner), Some(operator), Some(field)) = (
                    operand.child_by_field_name("argument"),
                    operand.child_by_field_name("operator"),
                    operand
                        .child_by_field_name("field")
                        .filter(|field| field.kind() == "field_identifier"),
                ) else {
                    return None;
                };
                let inner_arrow = operator.kind() == "->";
                if inner.kind() == "this" {
                    ((inner_arrow || self.objc_copy) && self.callers_owner().is_some())
                        .then_some(())?;
                } else {
                    self.spell_operand(inner, inner_arrow, spelled)?;
                    (!spelled.is_empty()).then_some(())?;
                }
                self.borrowed(field)?
            }
            _ => return None,
        };
        spelled.push_str(if arrow { "->" } else { "." });
        spelled.push_str(field);
        spelled.push_str(element);
        Some(())
    }

    /// Whether a name is one a member's body does not declare: a field of the caller's class or of a base, or a
    /// namespace's value.
    fn is_undeclared_in_a_member(&self, name: Node<'_>) -> bool {
        self.callers_owner().is_some()
            && self.borrowed(name).is_some_and(|name| {
                !self.locals.declares(name) && !self.is_template_parameter(name)
            })
    }

    /// The class a local or a parameter holds for `.`, and for `->` the class it points to or, on a value, the class
    /// one pointer down from it: an array's element, or the class a class template's first argument names, as
    /// `pointee_named` reads it; else empty.
    fn declared_owner(&self, operand: Node<'_>, arrow: bool) -> &'s str {
        let Some(local) = self
            .borrowed(operand)
            .and_then(|name| self.locals.local(name))
        else {
            return "";
        };
        match (local.holds, arrow) {
            (Holds::Value(owner), false) | (Holds::Pointer(owner), true) => owner,
            (Holds::Value(_), true) => local.elements[0].unwrap_or_default(),
            _ => "",
        }
    }

    /// The path of a use on an element of a local or a parameter, the class the element holds for `.` or `->`
    /// before a `[]`, `Lock[]` for `locks[i].held` with `Lock *locks`; empty where the element holds no class the
    /// walk saw.
    fn element_path(&self, element: Node<'_>, arrow: bool) -> String {
        let class = element
            .child_by_field_name("argument")
            .filter(|indexed| indexed.kind() == "identifier")
            .map_or("", |indexed| self.element_owner(indexed, arrow));
        if class.is_empty() {
            return String::new();
        }
        format!("{class}[]")
    }

    /// The class an element of a local or a parameter holds for `.` or `->`, else empty.
    fn element_owner(&self, indexed: Node<'_>, arrow: bool) -> &'s str {
        self.borrowed(indexed)
            .and_then(|name| self.locals.element(name, arrow))
            .unwrap_or_default()
    }

    fn record_initialized_field(&mut self, node: Node<'_>) {
        let Some(written) = node.named_child(0) else {
            return;
        };
        if written.kind() == "field_identifier" {
            let name = text(written, self.source);
            if self.class_derives_from(&name) && !self.initializes_no_other_class(&name) {
                self.push_base_call(name.clone(), written);
            }
            self.push_site(written, (name, Receiver::Own, Access::Write));
        } else if let Some(base) = scoped_initializer(written) {
            let name = text(base, self.source);
            let names_a_namesake = written.kind() == "qualified_identifier"
                && self.callers_owner() == Some(name.as_str());
            let arguments = (base.parent())
                .filter(|&class| !self.passes_only_template_parameters(class))
                .and_then(template_arguments);
            let callee = if names_a_namesake {
                let end = arguments.unwrap_or(base).end_byte();
                let class = &self.source[written.start_byte()..end];
                format!("{}::{name}", String::from_utf8_lossy(class))
            } else if self.initializes_no_other_class(&name) {
                return;
            } else if let Some(arguments) = arguments {
                name + &text(arguments, self.source)
            } else {
                name
            };
            self.push_base_call(callee, written);
        }
    }

    // constraint: a constructor defined outside its class body sees no class, which usually lives in a header, so its
    // bare names stay writes
    fn class_derives_from(&self, name: &str) -> bool {
        self.classes.last().is_some_and(|scope| {
            self.raw.symbols[scope.id.0 as usize]
                .parents
                .iter()
                .any(|parent| parent.rsplit("::").next() == Some(name))
        })
    }

    // constraint: an initializer of the caller's own name delegates, or names another specialization of the caller's
    // template as its base, and a bare call of that name binds the caller
    fn initializes_no_other_class(&self, name: &str) -> bool {
        self.is_template_parameter(name) || self.callers_owner() == Some(name)
    }

    fn push_base_call(&mut self, callee: String, at: Node<'_>) {
        self.raw.calls.push(CallRef::new(
            self.caller(),
            callee,
            None,
            line(at.start_position().row),
        ));
    }

    fn record_designated_field(&mut self, node: Node<'_>) {
        let field = node
            .child_by_field_name("designator")
            .and_then(|designator| match designator.kind() {
                "field_identifier" => Some(designator),
                "field_designator" => designator.named_child(0),
                _ => None,
            });
        if let Some(field) = field {
            let owner = self.aggregate_owner().unwrap_or_default().to_owned();
            let name = text(field, self.source);
            self.push_site(field, (name, Receiver::Path(owner), Access::Write));
        }
    }

    // constraint: only a list that initializes a declared name of a type, or a compound literal, spells the type its
    // designators name fields of; a nested list or a returned one does not
    fn aggregate_owner(&self) -> Option<&'s str> {
        let mut up = self.ancestors.iter().rev();
        let list = up.next().filter(|list| list.kind() == "initializer_list")?;
        let holder = up.next()?;
        let written = match holder.kind() {
            "compound_literal_expression" => holder.child_by_field_name("type"),
            "init_declarator"
                if fills(*holder, "value", *list)
                    && holder
                        .child_by_field_name("declarator")
                        .is_some_and(|name| name.kind() == "identifier") =>
            {
                up.next()
                    .filter(|declaration| declaration.kind() == "declaration")
                    .and_then(|declaration| declaration.child_by_field_name("type"))
            }
            _ => None,
        };
        self.owner_spelled(written?)
    }

    // constraint: only the outermost expression on the left of an assignment is assigned; `a.b` in `a.b.c = v` is read
    fn access_of(&self, node: Node<'_>) -> Access {
        let mut at = node;
        for &holder in self.ancestors.iter().rev() {
            match holder.kind() {
                "parenthesized_expression" => at = holder,
                "update_expression" => return Access::Update,
                "assignment_expression" if fills(holder, "left", at) => {
                    return assignment_access(holder);
                }
                _ => return Access::Read,
            }
        }
        Access::Read
    }

    fn push_site(&mut self, at: Node<'_>, (name, receiver, access): (String, Receiver, Access)) {
        let mut site = UseRef::new(self.caller(), name, receiver, line(at.start_position().row));
        site.access = access;
        self.raw.uses.push(site);
    }

    fn borrowed(&self, node: Node<'_>) -> Option<&'s str> {
        borrowed(self.source, node)
    }
}

/// Where the part of a function definition that reads values starts: its initializer list, else its body, else its
/// end.
pub(super) fn body_start(definition: Node<'_>) -> usize {
    let mut cursor = definition.walk();
    let initializers = definition
        .named_children(&mut cursor)
        .find(|child| child.kind() == "field_initializer_list");
    initializers
        .or_else(|| definition.child_by_field_name("body"))
        .map_or_else(|| definition.end_byte(), |body| body.start_byte())
}

/// The bare name of a base an initializer spells with a scope or a template's arguments, `B` for `ns::B<int>`, which a
/// field's name takes neither of.
fn scoped_initializer(written: Node<'_>) -> Option<Node<'_>> {
    let mut written = written;
    while matches!(written.kind(), "qualified_identifier" | "template_method") {
        written = written.child_by_field_name("name")?;
    }
    (written.kind() == "field_identifier").then_some(written)
}

/// How many pointers a declarator puts between its name and a value of its type: each `*` and each array dimension
/// count one, a reference none, and a function makes it `None`, as a field's declarator counts them.
fn pointers_declared(mut declarator: Node<'_>) -> Option<usize> {
    let mut pointers = 0;
    loop {
        declarator = match declarator.kind() {
            "identifier" => return Some(pointers),
            "pointer_declarator" | "array_declarator" => {
                pointers += 1;
                declarator.child_by_field_name("declarator")?
            }
            "init_declarator" => declarator.child_by_field_name("declarator")?,
            "reference_declarator" | "parenthesized_declarator" => declarator.named_child(0)?,
            _ => return None,
        };
    }
}

/// The class an element holds one pointer down, `.` on it, and two, `->` on it, of a name `declarator` declares
/// to hold `owner` behind its pointers and, where its type is a class template, `reached` behind as many more as
/// `pointee_named` tells.
fn elements_of<'s>(
    owner: Option<&'s str>,
    declarator: Node<'_>,
    reached: Option<(&'s str, usize)>,
) -> Elements<'s> {
    let mut elements = [None; 2];
    let Some((owner, pointers)) = owner.zip(pointers_declared(declarator)) else {
        return elements;
    };
    let reached = reached.map(|(class, taken)| (class, pointers + taken));
    for (class, pointers) in std::iter::once((owner, pointers)).chain(reached) {
        if let Some(element) = pointers
            .checked_sub(1)
            .and_then(|index| elements.get_mut(index))
        {
            *element = Some(class);
        }
    }
    elements
}

/// Whether a declarator names a value of the declaration's type or a reference to one, as `x`, `x = 1` and `&x` do,
/// and not a pointer, an array or a function.
fn holds_its_type(mut declarator: Node<'_>) -> bool {
    loop {
        declarator = match declarator.kind() {
            "identifier" => return true,
            "init_declarator" => match declarator.child_by_field_name("declarator") {
                Some(inner) => inner,
                None => return false,
            },
            "reference_declarator" => match declarator.named_child(0) {
                Some(inner) => inner,
                None => return false,
            },
            _ => return false,
        };
    }
}

pub(super) fn borrowed<'s>(source: &'s [u8], node: Node<'_>) -> Option<&'s str> {
    std::str::from_utf8(&source[node.byte_range()]).ok()
}

fn assignment_access(assignment: Node<'_>) -> Access {
    let plain = assignment
        .child_by_field_name("operator")
        .is_none_or(|operator| operator.kind() == "=");
    if plain { Access::Write } else { Access::Update }
}

const fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b':'
}

/// Whether a spelling holds only names and `::` outside its closed template argument lists, where a `>` inside
/// parentheses, `Less<(1 > 2)>`, closes none.
fn is_argued_name(spelled: &str) -> bool {
    let (mut angles, mut parentheses) = (0_usize, 0_usize);
    let outside = spelled.bytes().all(|byte| match byte {
        b'(' if angles > 0 => {
            parentheses += 1;
            true
        }
        b')' if parentheses > 0 => {
            parentheses -= 1;
            true
        }
        b'<' if parentheses == 0 => {
            angles += 1;
            true
        }
        b'>' if angles > 0 && parentheses == 0 => {
            angles -= 1;
            true
        }
        _ => angles > 0 || is_name_byte(byte),
    });
    outside && angles == 0
}

/// The nodes a class's spelling starts and ends at, its scopes and its template's arguments included, and the class's
/// bare name.
fn owner_type(written: Node<'_>) -> Option<(Node<'_>, Node<'_>, Node<'_>)> {
    let mut written = written;
    let (mut start, mut end) = (None, None);
    loop {
        match written.kind() {
            "type_identifier" => {
                return Some((start.unwrap_or(written), end.unwrap_or(written), written));
            }
            "qualified_identifier" => start = start.or(Some(written)),
            "template_type" => {
                start = start.or(Some(written));
                end = end.or(Some(written));
            }
            "struct_specifier" | "class_specifier" | "union_specifier" => {}
            _ => return None,
        }
        written = written.child_by_field_name("name")?;
    }
}

fn fills(parent: Node<'_>, field: &str, child: Node<'_>) -> bool {
    parent.child_by_field_name(field) == Some(child)
}

// constraint: a name that declares, labels, qualifies, calls or sits in a directive is not a use of a value; a call's
// callee is a call site already
fn is_used(name: Node<'_>, parent: Node<'_>) -> bool {
    match parent.kind() {
        "declaration"
        | "init_declarator"
        | "parameter_declaration"
        | "optional_parameter_declaration"
        | "variadic_parameter_declaration"
        | "pointer_declarator"
        | "array_declarator"
        | "function_declarator"
        | "for_range_loop" => !fills(parent, "declarator", name),
        "lambda_capture_initializer" => !fills(parent, "left", name),
        "enumerator" => !fills(parent, "name", name),
        "call_expression" => !fills(parent, "function", name),
        "reference_declarator"
        | "structured_binding_declarator"
        | "parenthesized_declarator"
        | "attributed_declarator"
        | "variadic_declarator"
        | "destructor_name"
        | "qualified_identifier"
        | "template_function"
        | "template_method"
        | "dependent_name"
        | "goto_statement"
        | "labeled_statement"
        | "lambda_capture_specifier"
        | "attribute"
        | "using_declaration"
        | "namespace_alias_definition"
        | "field_declaration" => false,
        kind => !kind.starts_with("preproc_"),
    }
}
