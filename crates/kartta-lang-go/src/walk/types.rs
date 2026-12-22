use kartta_lang::tree::named_child_nodes;
use kartta_lang::{Receivers, SymbolId};
use tree_sitter::Node;

use super::locals::{Local, LocalKind};
use super::syntax::{first_operand, is_pointer_indirection, unparenthesized};
use super::{Emitter, IMPORT_FORM};

// constraint: a path grows with the expression it names, and a long chain is rare, so a path past this length is
// left unnamed rather than carried into every call site and value type that repeats it
const MAX_PATH: usize = 160;

pub(super) const MAX_STEPS: usize = 2 * MAX_PATH;

const CONTAINER: &str = "[]";

const FIRST: &str = "[]#0";

const UNDERLYING: &str = "~";

const RESULTS: &str = "()";

const DOT_IMPORT: &str = ".";

impl Emitter<'_> {
    pub(super) fn underlying_path(&self, node: Node<'_>) -> Option<String> {
        let mut node = node;
        while node.kind() == "parenthesized_type" {
            node = first_operand(node)?;
        }
        match node.kind() {
            "type_identifier" | "qualified_identifier" | "generic_type" => {
                let path = self.type_path(node)?;
                Some(if path.starts_with('[') {
                    path
                } else {
                    format!("{UNDERLYING}{path}")
                })
            }
            _ => None,
        }
    }

    pub(super) fn type_path(&self, node: Node<'_>) -> Option<String> {
        let mut node = node;
        let mut containers = 0;
        loop {
            match node.kind() {
                "pointer_type" | "parenthesized_type" => node = first_operand(node)?,
                "generic_type" if !self.is_sequence(node) => {
                    node = node.child_by_field_name("type")?;
                }
                _ if is_container_type(node) => {
                    containers += 1;
                    node = node.child_by_field_name("element")?;
                }
                _ => break,
            }
        }
        let named = self.named_type_path(node)?;
        if containers == 0 {
            return Some(named);
        }
        (containers * CONTAINER.len() + named.len() <= MAX_PATH)
            .then(|| format!("{}{named}", CONTAINER.repeat(containers)))
    }

    fn named_type_path(&self, node: Node<'_>) -> Option<String> {
        match node.kind() {
            "type_identifier" => {
                let name = self.borrowed(node);
                if let Some(Local {
                    kind: LocalKind::TypeSymbol(symbol),
                    ..
                }) = self.innermost_local(name, node.start_byte())
                {
                    return Some(symbol_path(*symbol));
                }
                let is_parameter = self.type_params.iter().any(|(_, param)| param == name);
                (!is_parameter).then(|| name.to_owned())
            }
            "qualified_identifier" => {
                let package = node.child_by_field_name("package")?;
                let name = node.child_by_field_name("name")?;
                Some(format!(
                    "{}.{}",
                    self.borrowed(package),
                    self.borrowed(name)
                ))
            }
            "struct_type" => self.anonymous_name(node),
            "generic_type" => {
                let arguments = named_child_nodes(node.child_by_field_name("type_arguments")?);
                let paths = arguments.filter(|argument| argument.kind() != "comment");
                yielded_path(paths.map(|argument| self.type_path(argument)))
            }
            "function_type" => self.iterator_path(node),
            _ => None,
        }
    }

    // constraint: `iter.Seq[V]` is `func(yield func(V) bool)` and `iter.Seq2[K, V]` `func(yield func(K, V) bool)`
    // (`src/iter/iter.go`), and only the walk sees the type arguments, which no path spells
    fn is_sequence(&self, generic: Node<'_>) -> bool {
        let Some(named) = generic.child_by_field_name("type") else {
            return false;
        };
        let package = (named.child_by_field_name("package"))
            .map_or(DOT_IMPORT, |package| self.borrowed(package));
        let name = named.child_by_field_name("name").unwrap_or(named);
        matches!(self.borrowed(name), "Seq" | "Seq2")
            && (self.raw.directives.iter())
                .filter(|import| import.form == IMPORT_FORM && import.spec == "iter")
                .any(|import| import.names.first().map_or("iter", |alias| alias) == package)
    }

    // constraint: a range over a function gives its names what the function hands its one parameter, a function of up
    // to two parameters that returns `bool`, and the function returns nothing (`doc/go_spec.html`, For statements with
    // range clause)
    /// The path of the values that a range over `function` yields, or `None` for a function no range takes.
    fn iterator_path(&self, function: Node<'_>) -> Option<String> {
        let mut parameters = named_child_nodes(function.child_by_field_name("parameters")?)
            .filter(|parameter| parameter.kind() == "parameter_declaration");
        let (parameter, None) = (parameters.next()?, parameters.next()) else {
            return None;
        };
        let mut cursor = parameter.walk();
        let several = (parameter.children_by_field_name("name", &mut cursor)).nth(1);
        let handed = unparenthesized(parameter.child_by_field_name("type")?);
        let returned = handed.child_by_field_name("result")?;
        if several.is_some()
            || function.child_by_field_name("result").is_some()
            || handed.kind() != "function_type"
            || self.borrowed(returned) != "bool"
        {
            return None;
        }
        let yielded = self.parameter_paths(handed.child_by_field_name("parameters")?);
        yielded_path(yielded.into_iter())
    }

    // constraint: a step lengthens a path but for an element, which can take off at most `MAX_PATH / 2` containers, so
    // more steps than `MAX_STEPS` always leave the path past `MAX_PATH`, whatever the operand under them reads as; an
    // operation counts as a step, which bounds how deep one operation's operand can hold the next
    pub(super) fn value_path(&self, node: Node<'_>) -> Option<String> {
        self.value_path_within(node, MAX_STEPS)
    }

    fn value_path_within(&self, node: Node<'_>, steps: usize) -> Option<String> {
        let mut outer_steps = Vec::new();
        let mut node = node;
        let start = loop {
            match self.path_step(node, steps - outer_steps.len())? {
                PathStep::Start(path) => break path,
                PathStep::Inside(inner) => node = inner,
                PathStep::Through(_, _) if outer_steps.len() == steps => return None,
                PathStep::Through(step, inner) => {
                    outer_steps.push(step);
                    node = inner;
                }
            }
        };
        outer_steps
            .iter()
            .rev()
            .try_fold(start, |path, step| self.stepped(path, *step))
    }

    fn path_step<'t>(&self, node: Node<'t>, steps: usize) -> Option<PathStep<'t>> {
        let operand = || node.child_by_field_name("operand");
        Some(match node.kind() {
            "identifier" => PathStep::Start(self.identifier_path(node)?),
            "selector_expression" => {
                let field = node.child_by_field_name("field")?;
                PathStep::Through(Step::Field(field), operand()?)
            }
            "call_expression" => return self.call_step(node),
            "index_expression" => PathStep::Through(Step::Element, operand()?),
            "parenthesized_expression" => PathStep::Inside(first_operand(node)?),
            "type_assertion_expression" | "composite_literal" => {
                PathStep::Start(self.type_path(node.child_by_field_name("type")?)?)
            }
            "function_literal" => PathStep::Start(self.iterator_path(node)?),
            "unary_expression" => match node.child_by_field_name("operator")?.kind() {
                "&" | "*" => PathStep::Inside(operand()?),
                _ if is_arithmetic(node) => PathStep::Inside(operand()?),
                "<-" => PathStep::Through(Step::Element, operand()?),
                _ => return None,
            },
            "binary_expression" => {
                PathStep::Start(self.operation_path(node, steps.checked_sub(1)?)?)
            }
            _ => return None,
        })
    }

    // constraint: an operator yields the one type of its operands, where an untyped constant takes the other operand's,
    // a shift the type of its left one, and a comparison an untyped boolean (`doc/go_spec.html`, Operators); a name of
    // the package or of another can be such a constant, which its path does not show, so it stands only alone
    fn operation_path(&self, operation: Node<'_>, steps: usize) -> Option<String> {
        let mut named = None;
        let mut operands = vec![operation];
        while let Some(operand) = operands.pop() {
            match operand.kind() {
                "parenthesized_expression" => operands.extend(first_operand(operand)),
                "unary_expression" if is_arithmetic(operand) => {
                    operands.extend(operand.child_by_field_name("operand"));
                }
                "binary_expression" => match operand.child_by_field_name("operator")?.kind() {
                    "==" | "!=" | "<" | "<=" | ">" | ">=" => {}
                    "<<" | ">>" => operands.extend(operand.child_by_field_name("left")),
                    _ => {
                        operands.extend(operand.child_by_field_name("right"));
                        operands.extend(operand.child_by_field_name("left"));
                    }
                },
                _ => match self.value_path_within(operand, steps) {
                    Some(path) if self.may_be_constant(operand, &path) => {
                        named.get_or_insert(path);
                    }
                    Some(path) => return Some(path),
                    None => {}
                },
            }
        }
        named
    }

    // constraint: a name that no local binds is its own path, and so is a selector on one
    fn may_be_constant(&self, operand: Node<'_>, path: &str) -> bool {
        let is_name = match operand.kind() {
            "identifier" => true,
            "selector_expression" => (operand.child_by_field_name("operand"))
                .is_some_and(|qualifier| qualifier.kind() == "identifier"),
            _ => false,
        };
        is_name && path == self.borrowed(operand)
    }

    // constraint: `new(T)` and `make(T, n)` yield a value of the type they name, which only their first argument spells
    fn call_step<'t>(&self, call: Node<'t>) -> Option<PathStep<'t>> {
        let function = self.called(call.child_by_field_name("function")?)?;
        if self.is_allocator(function) {
            let argument = first_operand(call.child_by_field_name("arguments")?)?;
            if let Some(path) = self.type_path(argument) {
                return Some(PathStep::Start(path));
            }
            return matches!(argument.kind(), "identifier" | "selector_expression")
                .then_some(PathStep::Inside(argument));
        }
        Some(match function.kind() {
            "identifier" | "selector_expression" => {
                PathStep::Through(Step::Result(function), function)
            }
            _ => PathStep::Start(self.type_path(function)?),
        })
    }

    // constraint: a conversion to a pointer type, `(*T)(x)`, and a call of the function a pointer holds, `(*f)(x)`,
    // have one tree, and the path of either is that of `T(x)` or `f(x)`, which what the name declares tells apart
    fn called<'t>(&self, function: Node<'t>) -> Option<Node<'t>> {
        let mut function = function;
        loop {
            function = match function.kind() {
                "parenthesized_expression" => first_operand(function)?,
                "index_expression" => self.instantiated(function)?,
                _ if is_pointer_indirection(function) => function.child_by_field_name("operand")?,
                _ => return Some(function),
            };
        }
    }

    fn stepped(&self, path: String, step: Step<'_>) -> Option<String> {
        match step {
            Step::Field(field) => bounded(format!("{path}.{}", self.borrowed(field))),
            Step::Element => element_of(&path),
            Step::Result(function) => {
                let local = self.innermost_local(self.borrowed(function), function.start_byte());
                match local.map(|local| local.kind) {
                    Some(LocalKind::TypeSymbol(_)) => Some(path),
                    Some(_) => bounded(format!("{path}{UNDERLYING}()")),
                    None => bounded(format!("{path}()")),
                }
            }
        }
    }

    pub(super) fn value_path_at(
        &self,
        values: &[Node<'_>],
        names: usize,
        position: usize,
    ) -> Option<String> {
        if values.len() == names {
            return self.value_path(*values.get(position)?);
        }
        let [single] = values else {
            return None;
        };
        let path = self.value_path(*single)?;
        match position {
            0 => Some(path),
            _ if single.kind() == "call_expression" && path.ends_with("()") => {
                bounded(format!("{path}#{position}"))
            }
            _ => None,
        }
    }

    pub(super) fn result_paths(&self, function: Node<'_>) -> Vec<String> {
        let Some(result) = function.child_by_field_name("result") else {
            return self.iterator_path(function).into_iter().collect();
        };
        if result.kind() != "parameters" {
            return self.type_path(result).into_iter().collect();
        }
        let paths = self.parameter_paths(result);
        if paths.iter().all(Option::is_none) {
            return Vec::new();
        }
        paths.into_iter().map(Option::unwrap_or_default).collect()
    }

    fn parameter_paths(&self, list: Node<'_>) -> Vec<Option<String>> {
        let mut paths = Vec::new();
        for declaration in named_child_nodes(list) {
            let path = declaration
                .child_by_field_name("type")
                .and_then(|written| self.type_path(written));
            let mut cursor = declaration.walk();
            let names = declaration
                .children_by_field_name("name", &mut cursor)
                .count();
            paths.extend(std::iter::repeat_n(path, names.max(1)));
        }
        paths
    }

    pub(super) fn function_type_paths(&self, function: Node<'_>) -> Vec<String> {
        let mut paths = self.result_paths(function);
        if !paths.is_empty() && function.child_by_field_name("result").is_some() {
            paths.insert(0, RESULTS.to_owned());
        }
        paths
    }

    fn identifier_path(&self, node: Node<'_>) -> Option<String> {
        let name = self.borrowed(node);
        let Some(local) = self.innermost_local(name, node.start_byte()) else {
            return Some(name.to_owned());
        };
        match local.kind {
            LocalKind::ReceiverOf(method) => self.raw.symbols[method.0 as usize].owner.clone(),
            LocalKind::Value | LocalKind::ValueSymbol(_) => local.type_path.clone(),
            LocalKind::TypeSymbol(symbol) => Some(symbol_path(symbol)),
        }
    }

    // constraint: a channel's path reads as a slice's, because the element a receive yields is what the graph reads, so
    // only the value's declaration or its expression tells the two apart
    pub(super) fn value_holds_channel(&self, value: Node<'_>) -> bool {
        let mut value = value;
        loop {
            let operand = match value.kind() {
                "parenthesized_expression" => first_operand(value),
                "index_expression" => value.child_by_field_name("operand"),
                "unary_expression"
                    if value
                        .child_by_field_name("operator")
                        .is_some_and(|operator| matches!(operator.kind(), "&" | "*")) =>
                {
                    value.child_by_field_name("operand")
                }
                _ => return self.names_channel(value),
            };
            let Some(operand) = operand else {
                return false;
            };
            value = operand;
        }
    }

    fn names_channel(&self, value: Node<'_>) -> bool {
        match value.kind() {
            "identifier" => self
                .innermost_local(self.borrowed(value), value.start_byte())
                .is_some_and(|local| local.holds_channel),
            "type_assertion_expression" | "composite_literal" => {
                value.child_by_field_name("type").is_some_and(holds_channel)
            }
            "call_expression" => {
                value
                    .child_by_field_name("function")
                    .is_some_and(|function| self.is_allocator(function))
                    && value
                        .child_by_field_name("arguments")
                        .and_then(first_operand)
                        .is_some_and(holds_channel)
            }
            _ => false,
        }
    }

    fn is_allocator(&self, function: Node<'_>) -> bool {
        function.kind() == "identifier"
            && matches!(self.borrowed(function), "new" | "make")
            && !self.is_local(self.borrowed(function), function.start_byte())
    }
}

/// What [`Emitter::value_path`] finds at one node of a value: the path it starts from, the operand that stands for it,
/// or a step to take from the path of an operand.
enum PathStep<'t> {
    Start(String),
    Inside(Node<'t>),
    Through(Step<'t>, Node<'t>),
}

#[derive(Clone, Copy)]
enum Step<'t> {
    Field(Node<'t>),
    Element,
    Result(Node<'t>),
}

// constraint: the graph reads a path's `{N}` as the symbol at index N of the path's file, whatever the scopes around it
// declare (ADR 3.170), and no Go identifier or path step holds a brace
pub(super) fn symbol_path(symbol: SymbolId) -> String {
    format!("{{{}}}", symbol.0)
}

fn is_arithmetic(unary: Node<'_>) -> bool {
    (unary.child_by_field_name("operator"))
        .is_some_and(|operator| matches!(operator.kind(), "+" | "-" | "!" | "^"))
}

pub(super) fn is_container_type(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "slice_type" | "array_type" | "implicit_length_array_type" | "map_type" | "channel_type"
    )
}

pub(super) fn holds_channel(written: Node<'_>) -> bool {
    let mut written = written;
    loop {
        let inner = match written.kind() {
            "channel_type" => return true,
            "pointer_type" | "parenthesized_type" => first_operand(written),
            _ if is_container_type(written) => written.child_by_field_name("element"),
            _ => return false,
        };
        let Some(inner) = inner else {
            return false;
        };
        written = inner;
    }
}

pub(super) fn is_container_path(path: &str) -> bool {
    path.starts_with(CONTAINER)
}

pub(super) fn is_one_container(path: &str) -> bool {
    path.strip_prefix(CONTAINER)
        .is_some_and(|element| !is_container_path(element))
}

fn inside_containers(path: &str) -> &str {
    path.trim_start_matches(CONTAINER)
}

pub(super) fn named_type(path: &str) -> &str {
    let name = inside_containers(path);
    name.strip_prefix(UNDERLYING).unwrap_or(name)
}

pub(super) fn element_of(path: &str) -> Option<String> {
    Receivers::yielded(path).map_or_else(
        || bounded(format!("{path}{CONTAINER}")),
        |(_, element)| (!element.is_empty()).then(|| element.to_owned()),
    )
}

/// The path of the first value a range over a value of `path` yields.
pub(super) fn first_of(path: &str) -> Option<String> {
    Receivers::yielded(path).map_or_else(
        || bounded(format!("{path}{FIRST}")),
        |(first, _)| (!first.is_empty()).then(|| first.to_owned()),
    )
}

fn yielded_path(mut paths: impl Iterator<Item = Option<String>>) -> Option<String> {
    let first = paths.next()?;
    let element = paths.next().flatten();
    if paths.next().is_some() || (first.is_none() && element.is_none()) {
        return None;
    }
    let (first, element) = (first.unwrap_or_default(), element.unwrap_or_default());
    bounded(format!("[{first}]{element}"))
}

pub(super) fn bounded(path: String) -> Option<String> {
    (path.len() <= MAX_PATH).then_some(path)
}
