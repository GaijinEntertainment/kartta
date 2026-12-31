use std::iter::successors;

use kartta_lang::arguments::{NAMED, NULL, UNKNOWN};
use kartta_lang::tree::{child_nodes, named_child_nodes, preorder, text};
use kartta_lang::{RawExtraction, SymbolId};
use tree_sitter::Node;

use super::names::Names;
use super::{Walk, has_modifier, name_text};
use crate::arguments::{type_parameters_around, whole};
use crate::conversions::{array, is_simple, of_a_constant};

/// What the file states of the type of a value.
#[derive(Clone, Default)]
pub(super) enum Stated<'t> {
    #[default]
    Nothing,
    /// The type a declaration or an expression writes.
    Type(Node<'t>),
    /// The text of the type, as [`kartta_lang::arguments`] writes one.
    Text(String),
}

/// What an argument is of.
pub(super) enum Passed {
    Text(String),
    /// The type a type around the call declares its field or property of this name as, else, for a name that qualifies
    /// others and starts in upper case, that type, and after a `.` each, the members read of it.
    Field(String, String),
}

/// A call whose arguments' types wait for the whole file, as one of them is a field: its index among the calls, the
/// symbols of the types around it, innermost first, the type of `this` there, the type arguments it writes, and what
/// each argument is of.
pub(super) type PendingArguments = (usize, Vec<SymbolId>, String, String, Vec<Passed>);

impl<'t> Walk<'_, 't> {
    /// Counts the `arguments` of the last call the walk recorded, and records their types and the type arguments the
    /// name `named` writes, where the file states one of them.
    pub(super) fn pass(&mut self, named: Option<Node<'_>>, arguments: Option<Node<'_>>) {
        let at = self.raw.calls.len() - 1;
        let arguments: Vec<Node<'_>> = (arguments.into_iter())
            .flat_map(named_child_nodes)
            .filter(|argument| argument.kind() == "argument")
            .collect();
        let call = &mut self.raw.calls[at];
        let count = u8::try_from(arguments.len()).unwrap_or(u8::MAX);
        call.arguments = call.arguments.saturating_add(count);
        if (arguments.iter()).any(|argument| argument.child_by_field_name("name").is_some()) {
            call.argument_types = Some(NAMED.to_owned());
            return;
        }
        let mut head = String::new();
        let type_arguments =
            (named.filter(|named| named.kind() == "generic_name")).and_then(|named| {
                named_child_nodes(named).find(|part| part.kind() == "type_argument_list")
            });
        for ty in type_arguments.into_iter().flat_map(named_child_nodes) {
            head.push_str(if head.is_empty() { "" } else { ";" });
            head.push_str(&self.whole(ty));
        }
        if !head.is_empty() {
            head.push('|');
        }
        let passed: Vec<Passed> = (arguments.into_iter())
            .map(|argument| self.passed(argument))
            .collect();
        if passed
            .iter()
            .any(|passed| matches!(passed, Passed::Field(..)))
        {
            let this = self.types.last().map(|open| open.this.clone());
            self.pending_arguments.push((
                at,
                self.owners(),
                this.unwrap_or_default(),
                head,
                passed,
            ));
        } else {
            self.raw.calls[at].argument_types = written(head, passed, |_, _| None);
        }
    }

    fn passed(&self, argument: Node<'_>) -> Passed {
        let Some(value) = child_nodes(argument).last() else {
            return Passed::Text(UNKNOWN.to_owned());
        };
        let mode = (child_nodes(argument).map(|part| part.kind()))
            .find(|word| matches!(*word, "ref" | "out" | "in"));
        match (mode, self.value(value)) {
            (Some(mode), Passed::Text(ty)) => Passed::Text(format!("{mode} {ty}")),
            (Some(mode), Passed::Field(..)) => Passed::Text(format!("{mode} {UNKNOWN}")),
            (None, passed) => passed,
        }
    }

    // constraint: the type of a literal, C# standard `lexical-structure.md` 6.4.5, of an interpolated string,
    // `expressions.md` 12.8.3, of `nameof`, 12.8.23, of `typeof`, 12.8.18, of a comparison and a type test, 12.14 and
    // 12.15, and of a string concatenation, 12.13.5
    /// What the expression `value` is of.
    fn value(&self, value: Node<'_>) -> Passed {
        let known = |ty: &str| Passed::Text(ty.to_owned());
        let constant = |ty: &str| Passed::Text(of_a_constant(ty.to_owned()));
        let first = || named_child_nodes(value).next();
        let typed = || {
            (value.child_by_field_name("type"))
                .map_or_else(|| UNKNOWN.to_owned(), |ty| self.whole(ty))
        };
        match value.kind() {
            "null_literal" => known(NULL),
            "boolean_literal" | "is_expression" | "is_pattern_expression" => known("Boolean"),
            "character_literal" => known("Char"),
            "string_literal" | "verbatim_string_literal" | "raw_string_literal" => known("String"),
            "interpolated_string_expression" => known("String=$"),
            "integer_literal" => known(integer(&text(value, self.source))),
            "real_literal" => constant(match text(value, self.source).as_bytes().last() {
                Some(b'f' | b'F') => "Single",
                Some(b'm' | b'M') => "Decimal",
                _ => "Double",
            }),
            "typeof_expression" => known("Type"),
            "anonymous_object_creation_expression" => known("new"),
            "this" => (self.types.last()).map_or_else(|| known(UNKNOWN), |open| known(&open.this)),
            "lambda_expression" | "anonymous_method_expression" => {
                let is_async = self.passed_as(value).any(|word| word == b"async");
                Passed::Text(function(value, is_async))
            }
            "declaration_expression" | "array_creation_expression" => Passed::Text(typed()),
            "default_expression" | "cast_expression" => Passed::Text(of_a_constant(typed())),
            "parenthesized_expression" | "checked_expression" | "postfix_unary_expression" => {
                first().map_or_else(|| known(UNKNOWN), |inner| self.value(inner))
            }
            "prefix_unary_expression" if text(value, self.source) == "-2147483648" => {
                known("Int32=-2147483648")
            }
            "prefix_unary_expression" => match value.child(0).map(|operator| operator.kind()) {
                Some("!") => match first().map(|inner| self.value(inner)) {
                    Some(Passed::Text(ty)) if ty == "Boolean" => Passed::Text(ty),
                    _ => known(UNKNOWN),
                },
                Some("-") => match first().map(|inner| self.value(inner)) {
                    Some(Passed::Text(ty)) => Passed::Text(negated(&ty)),
                    _ => known(UNKNOWN),
                },
                _ => known(UNKNOWN),
            },
            "binary_expression" => self.operation(value),
            "conditional_expression" => self.either(value),
            "identifier" => self.named_value(value),
            "member_access_expression" => self.member_value(value),
            "invocation_expression"
                if (value.child_by_field_name("function"))
                    .is_some_and(|function| text(function, self.source) == "nameof") =>
            {
                known("String")
            }
            _ => Passed::Text(
                self.expression_type_node(value)
                    .map_or_else(|| UNKNOWN.to_owned(), |ty| self.whole(ty)),
            ),
        }
    }

    // constraint: a conditional expression whose two results are of one type is of that type, and a constant where its
    // condition and both results are, C# standard `expressions.md` 12.21 and 12.26
    fn either(&self, value: Node<'_>) -> Passed {
        let result = |field| {
            (value.child_by_field_name(field)).and_then(|result| match self.value(result) {
                Passed::Text(ty) => Some(ty),
                Passed::Field(..) => None,
            })
        };
        let (Some(one), Some(other)) = (result("consequence"), result("alternative")) else {
            return Passed::Text(UNKNOWN.to_owned());
        };
        Passed::Text(if type_of(&one) != type_of(&other) {
            UNKNOWN.to_owned()
        } else if one.contains('=') {
            of_a_constant(type_of(&one).to_owned())
        } else {
            one
        })
    }

    // constraint: an operation on values of the types that keywords name is a predefined one, and another type may
    // declare the operator with a result of its own, C# standard `expressions.md` 12.4.5 and `classes.md` 15.10.3
    fn operation(&self, value: Node<'_>) -> Passed {
        // constraint: these operators are left-associative, C# standard `expressions.md` 12.4.2, so an operation nests
        // as deep as it is long
        let operations = successors(Some(value), |operation| {
            (operation.child_by_field_name("left")).filter(is_an_operation)
        });
        let types = || {
            (operations.clone())
                .flat_map(|operation| {
                    let left = operation.child_by_field_name("left");
                    [
                        left.filter(|left| !is_an_operation(left)),
                        operation.child_by_field_name("right"),
                    ]
                })
                .flatten()
                .map(|operand| match self.value(operand) {
                    Passed::Text(ty) if is_simple(type_of(&ty)) => Some(ty),
                    _ => None,
                })
                .collect::<Option<Vec<String>>>()
        };
        let operator = value.child_by_field_name("operator");
        let ty = match operator.map(|word| word.kind()) {
            Some("==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||") if types().is_some() => {
                "Boolean"
            }
            Some("+")
                if types().is_some_and(|types| types.iter().any(|ty| type_of(ty) == "String")) =>
            {
                "String"
            }
            _ => UNKNOWN,
        };
        Passed::Text(ty.to_owned())
    }

    /// What the simple name `node` is of: what its local states, else what a field of its name does.
    fn named_value(&self, node: Node<'_>) -> Passed {
        let name = name_text(node, self.source);
        let local = (self.locals.get(&name))
            .or_else(|| self.initializer_parameter(node.start_byte(), &name));
        match local.map(|local| &local.stated) {
            Some(Stated::Nothing) => Passed::Text(UNKNOWN.to_owned()),
            Some(Stated::Type(ty)) => Passed::Text(type_of_the_declared(*ty, self.whole(*ty))),
            Some(Stated::Text(ty)) => Passed::Text(ty.clone()),
            None => Passed::Field(name, String::new()),
        }
    }

    fn member_value(&self, access: Node<'_>) -> Passed {
        let unknown = || Passed::Text(UNKNOWN.to_owned());
        let (Some(object), Some(name)) = (
            access.child_by_field_name("expression"),
            (access.child_by_field_name("name")).filter(|name| name.kind() == "identifier"),
        ) else {
            return unknown();
        };
        let name = name_text(name, self.source);
        if object.kind() == "this" {
            return Passed::Field(name, String::new());
        }
        // constraint: of the types a keyword names, these constants and static fields are of the type itself, but for
        // the two strings of `bool`, `System.Runtime.cs` of the .NET reference assemblies at v10.0.1; another name is
        // one of a method most often
        if object.kind() == "predefined_type" {
            return match name.as_str() {
                "TrueString" | "FalseString" => Passed::Text("String".to_owned()),
                "MaxValue" | "MinValue" | "Zero" | "One" | "MinusOne" | "Empty" | "NaN" | "E"
                | "Pi" | "Tau" | "Epsilon" | "PositiveInfinity" | "NegativeInfinity"
                | "NegativeZero" => Passed::Text(of_a_constant(self.whole(object))),
                _ => unknown(),
            };
        }
        match self.value(object) {
            Passed::Text(ty) if ty.starts_with(char::is_alphabetic) && !ty.contains('=') => {
                Passed::Text(format!("{ty}.{name}"))
            }
            Passed::Field(field, members) => Passed::Field(field, format!("{members}.{name}")),
            Passed::Text(_) => unknown(),
        }
    }

    // constraint: an implicitly typed local is of its initializer's type, C# standard `statements.md` 13.6.2.2, a
    // constant's value aside
    /// What the initializer `value` states of the type of the `var` it initializes.
    pub(super) fn initialized(&self, value: Node<'t>) -> Stated<'t> {
        if let Some(ty) = self.expression_type_node(value) {
            return Stated::Type(ty);
        }
        match self.value(value) {
            Passed::Text(ty) if !ty.starts_with(['#', '?']) && ty != "new" => {
                Stated::Text(type_of(&ty).to_owned())
            }
            _ => Stated::Nothing,
        }
    }

    fn whole(&self, ty: Node<'_>) -> String {
        whole(ty, self.source, &self.names, &|name| {
            self.variables.iter().any(|(_, variable)| variable == name)
        })
    }

    /// Opens the scope of the type parameters `node`, a declaration, declares.
    pub(super) fn open_variables(&mut self, node: Node<'_>) {
        for name in declared_type_parameters(node) {
            let name = name_text(name, self.source);
            self.variables.push((node.end_byte(), name));
        }
    }

    // constraint: the types of a method's parameters, their passing modes, its type parameters and their constraints
    // say which arguments it takes, C# standard `expressions.md` 12.6.4.2
    /// The parameters of `node`, a method, a constructor or a type with a primary constructor, as
    /// [`kartta_lang::arguments::Overload`] reads them.
    pub(super) fn parameter_types(&self, node: Node<'_>, parameters: Node<'_>) -> String {
        let mut written = String::new();
        // constraint: the members a lookup finds leave out each one declared `override`, C# standard `expressions.md`
        // 12.5.1, whose place the method it overrides takes among the candidates, and a method a class declares hides
        // every one of a base class, 12.8.10.2
        if has_modifier(node, "override") {
            written.push('^');
        }
        if node.kind() == "method_declaration" {
            self.write_type_parameters(node, &mut written);
        }
        let mut is_variadic = false;
        let before = written.len();
        for part in child_nodes(parameters) {
            is_variadic |= part.kind() == "params";
            let is_a_type = parameters_type(part, is_variadic);
            let Some(ty) = is_a_type else {
                continue;
            };
            if written.len() > before {
                written.push(';');
            }
            if is_variadic {
                let taken = self.whole(ty);
                written.push('*');
                written.push_str(array(&taken).map_or(UNKNOWN, |(element, _)| element));
                break;
            }
            if child_nodes(part).any(|child| child.kind() == "=") {
                written.push('=');
            }
            written.push_str(self.mode(part));
            written.push_str(&self.whole(ty));
        }
        written
    }

    // constraint: a call on a value passes it with no word, whatever mode the `this` parameter has, C# standard
    // `classes.md` 15.6.10, and a `ref readonly` parameter takes the arguments of an `in` one, dotnet/csharplang
    // `proposals/csharp-12.0/ref-readonly-parameters.md` at a8849cab
    /// How `parameter` takes its argument, as the text of its type starts.
    fn mode(&self, parameter: Node<'_>) -> &'static str {
        let mut mode = "";
        for word in self.passed_as(parameter) {
            mode = match word {
                b"this" => return ".",
                b"in" | b"readonly" => "in ",
                b"ref" => "ref ",
                b"out" => "out ",
                _ => mode,
            };
        }
        mode
    }

    /// The modifiers `node`, a parameter or an anonymous function, writes.
    fn passed_as<'n>(&self, node: Node<'n>) -> impl Iterator<Item = &[u8]> + use<'_, 'n, 't> {
        child_nodes(node)
            .filter(|child| child.kind() == "modifier")
            .map(|modifier| &self.source[modifier.byte_range()])
    }

    fn write_type_parameters(&self, method: Node<'_>, written: &mut String) {
        let mut is_generic = false;
        for name in declared_type_parameters(method) {
            let name = name_text(name, self.source);
            if is_generic {
                written.push(';');
            }
            is_generic = true;
            written.push_str(&name);
            let clause = named_child_nodes(method)
                .filter(|part| part.kind() == "type_parameter_constraints_clause")
                .find(|clause| {
                    named_child_nodes(*clause)
                        .next()
                        .is_some_and(|of| name_text(of, self.source) == name)
                });
            let mut mark = ':';
            for constraint in clause.into_iter().flat_map(named_child_nodes).skip(1) {
                let ty = match constraint.child(0).map(|word| word.kind()) {
                    Some("class") => "class".to_owned(),
                    Some(word @ ("struct" | "unmanaged")) => word.to_owned(),
                    _ => match constraint.child_by_field_name("type") {
                        Some(ty) => self.whole(ty),
                        None => continue,
                    },
                };
                written.push(mark);
                written.push_str(&ty);
                mark = '&';
            }
        }
        if is_generic {
            written.push('|');
        }
    }
}

/// `text`, the type that the declaration of a local or a field writes as `ty`, as a constant's where it declares one.
fn type_of_the_declared(ty: Node<'_>, text: String) -> String {
    let is_constant = (ty.parent().and_then(|variables| variables.parent()))
        .is_some_and(|declaration| has_modifier(declaration, "const"));
    if is_constant {
        of_a_constant(text)
    } else {
        text
    }
}

// constraint: a negation of one of these is of its type, C# standard `expressions.md` 12.9.3, and any other type may be
// one that declares the operator with a result of its own
/// The type of the negation of a value of the type `ty`, with the negated value where that is known.
fn negated(ty: &str) -> String {
    match type_of(ty) {
        "Int32" => ty.replace('=', "=-"),
        "Int64" | "Single" | "Double" | "Decimal" => ty.to_owned(),
        _ => UNKNOWN.to_owned(),
    }
}

fn is_an_operation(node: &Node<'_>) -> bool {
    node.kind() == "binary_expression"
}

/// The type of an argument written as `text`, a constant's without its value.
fn type_of(text: &str) -> &str {
    text.split('=').next().unwrap_or_default()
}

/// The type that `part`, a child of a parameter list, declares, that of the parameter array where `is_variadic` holds.
fn parameters_type(part: Node<'_>, is_variadic: bool) -> Option<Node<'_>> {
    if part.kind() == "parameter" {
        return part.child_by_field_name("type");
    }
    (is_variadic && part.is_named() && part.kind() != "attribute_list").then_some(part)
}

/// The names of the type parameters `node` declares.
fn declared_type_parameters(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    named_child_nodes(node)
        .filter(|part| part.kind() == "type_parameter_list")
        .flat_map(named_child_nodes)
        .filter_map(|parameter| parameter.child_by_field_name("name"))
}

/// The text a call records of the type arguments `head` and the arguments `passed`, the type of a field's as `field`
/// tells; `None` where it tells no more than their count.
fn written(
    mut head: String,
    passed: Vec<Passed>,
    field: impl Fn(&str, &str) -> Option<String>,
) -> Option<String> {
    let mut is_known = !head.is_empty();
    for (at, passed) in passed.into_iter().enumerate() {
        let ty = match passed {
            Passed::Text(ty) => ty,
            Passed::Field(name, members) => {
                field(&name, &members).unwrap_or_else(|| UNKNOWN.to_owned())
            }
        };
        is_known |= ty != UNKNOWN;
        head.push_str(if at == 0 { "" } else { ";" });
        head.push_str(&ty);
    }
    is_known.then_some(head)
}

/// Writes the arguments' types of each call of `pending`, now that every field of the file is known.
pub(super) fn finish(
    raw: &mut RawExtraction,
    names: &Names<'_>,
    source: &[u8],
    pending: Vec<PendingArguments>,
) {
    for (at, owners, this, head, passed) in pending {
        let symbols = &raw.symbols;
        // constraint: a simple name names a local, else a member of a type around it, its inherited members among them,
        // else a type, C# standard `expressions.md` 12.8.4
        let field = |name: &str, members: &str| {
            let declared = owners.iter().find_map(|&SymbolId(owner)| {
                names.member_type(&symbols[owner as usize].qualified_name, name)
            });
            let ty = match declared {
                Some(ty) => {
                    let variables = type_parameters_around(ty, source);
                    let is_variable = |name: &str| variables.contains(&name.as_bytes());
                    type_of_the_declared(ty, whole(ty, source, names, &is_variable))
                }
                None if !members.is_empty() && name.starts_with(char::is_uppercase) => {
                    names.aliased_type(name).unwrap_or(name).to_owned()
                }
                None if this.is_empty() => return None,
                None => format!("{this}.{name}"),
            };
            Some(
                if members.is_empty() || ty.starts_with(char::is_alphabetic) {
                    ty + members
                } else {
                    UNKNOWN.to_owned()
                },
            )
        };
        raw.calls[at].argument_types = written(head, passed, field);
    }
}

// constraint: an integer literal is of the first of `int`, `uint`, `long` and `ulong` that holds its value, those its
// suffix leaves, C# standard `lexical-structure.md` 6.4.5.3, and a constant of `int` converts to a smaller type that
// holds it, `conversions.md` 10.2.11
/// The type of the integer `literal`, a constant, and for one of `int` the greatest value of the smallest type that
/// holds it, or `0`.
fn integer(literal: &str) -> &'static str {
    let digits = literal.replace('_', "").to_ascii_lowercase();
    let written = digits.trim_end_matches(['u', 'l']);
    let suffix = &digits[written.len()..];
    let value = match written.get(..2) {
        Some("0x") => u64::from_str_radix(&written[2..], 16),
        Some("0b") => u64::from_str_radix(&written[2..], 2),
        _ => written.parse(),
    }
    .unwrap_or(u64::MAX);
    match (suffix, value) {
        ("", 0) => "Int32=0",
        ("", 1..=0x7f) => "Int32=127",
        ("", 0x80..=0xff) => "Int32=255",
        ("", 0x100..=0x7fff) => "Int32=32767",
        ("", 0x8000..=0xffff) => "Int32=65535",
        ("", 0x1_0000..=0x7fff_ffff) => "Int32=2147483647",
        ("" | "u", 0..=0xffff_ffff) => "UInt32=?",
        ("" | "l", 0..=0x7fff_ffff_ffff_ffff) => "Int64=?",
        _ => "UInt64=?",
    }
}

// constraint: an anonymous function converts to a delegate of its count of parameters, one with no parameter list to a
// delegate of any, and only one whose body is an expression a statement may be, or a block that returns no value, to a
// delegate that returns none, C# standard `conversions.md` 10.7.1
/// What `value`, a lambda or an anonymous method, converts by: a `#`, its count of parameters, `_` for one that writes
/// none, `a` for one declared `async`, and `v` where its body gives a value or `s` where it gives none, neither where
/// it may do both.
fn function(value: Node<'_>, is_async: bool) -> String {
    let mut written = match value.child_by_field_name("parameters") {
        None => "#_".to_owned(),
        Some(one) if one.kind() == "implicit_parameter" => "#1".to_owned(),
        Some(list) => {
            let parameters = named_child_nodes(list)
                .filter(|part| matches!(part.kind(), "parameter" | "implicit_parameter"));
            format!("#{}", parameters.count())
        }
    };
    if is_async {
        written.push('a');
    }
    let Some(body) = named_child_nodes(value).last() else {
        return written;
    };
    let ends_in_a_throw = |block: Node<'_>| {
        (named_child_nodes(block).last()).is_some_and(|last| last.kind() == "throw_statement")
    };
    match body.kind() {
        "block" if returns_a_value(body) => written.push('v'),
        "block" if ends_in_a_throw(body) => {}
        "block" => written.push('s'),
        "invocation_expression"
        | "assignment_expression"
        | "object_creation_expression"
        | "implicit_object_creation_expression"
        | "await_expression"
        | "postfix_unary_expression"
        | "prefix_unary_expression"
        | "conditional_access_expression"
        | "throw_expression" => {}
        _ => written.push('v'),
    }
    written
}

/// Whether `body` holds a `return` of a value outside a function of its own.
fn returns_a_value(body: Node<'_>) -> bool {
    let mut returns = false;
    preorder(body, |part| match part.kind() {
        "return_statement" => {
            returns |= part.named_child_count() > 0;
            false
        }
        "lambda_expression" | "anonymous_method_expression" | "local_function_statement" => false,
        _ => !returns,
    });
    returns
}
