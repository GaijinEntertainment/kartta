use tree_sitter::Node;

use super::uses::annotated_type;
use super::{Emitter, Held, Span};
use crate::syntax::{named_child_nodes, type_name};

/// How many type names a context's lookup follows to the declaration they name, so that a cycle of aliases ends.
const NAMES_FOLLOWED: usize = 8;

// constraint: `Readonly<Shape>` has the members of `Shape` and `ReturnType<typeof open>` those of what `open` returns
// (TypeScript `src/lib/es5.d.ts`:306-311, 1552-1662), so the name of such an alias tells no type; each requires a type
// argument, so a name written without one is another type's
const ALIASES_OF_THEIR_ARGUMENTS: [&[u8]; 14] = [
    b"Awaited",
    b"Exclude",
    b"Extract",
    b"InstanceType",
    b"NoInfer",
    b"NonNullable",
    b"Omit",
    b"OmitThisParameter",
    b"Partial",
    b"Pick",
    b"Readonly",
    b"Required",
    b"ReturnType",
    b"ThisParameterType",
];

impl Emitter<'_> {
    // constraint: a function written as a declaration's value, or as a property of an object literal whose type is
    // written beside it, takes its parameters' types from the function type that annotation spells, as the compiler
    // types them by their context: the annotation's own function type, the property's type in an object type, an
    // interface, an index signature or a mapped type, and a type alias or an interface the file declares at its top
    // level by its name
    pub(super) fn contextual_parameters<'t>(&self, function: Node<'t>) -> Option<Node<'t>> {
        let slot = self.slot_type(function)?;
        self.function_type(slot, NAMES_FOLLOWED)?
            .child_by_field_name("parameters")
    }

    /// What the annotation of a parameter or a variable says the value holds: its one type, under
    /// [`Emitter::held_type`], or the types of its union.
    pub(super) fn annotated(&mut self, declared: Node<'_>) -> Option<Held> {
        let annotation = declared.child_by_field_name("type")?;
        if let Some(typed) = self.held_type(annotation) {
            return Some(Held::Type(typed));
        }
        let union = self.spelled_union(annotation)?;
        Some(self.held_through(union))
    }

    /// The span of the one type a value of the annotation holds: the one [`Emitter::named_type`] gives, unless it is
    /// an alias of the standard library that makes its type from the arguments written after it.
    pub(super) fn held_type(&self, annotation: Node<'_>) -> Option<Span> {
        if self.writes_an_alias(annotation) {
            return None;
        }
        self.named_type(annotation)
    }

    /// Whether an annotation is one of [`ALIASES_OF_THEIR_ARGUMENTS`] alone, by its spelling.
    pub(super) fn writes_an_alias(&self, annotation: Node<'_>) -> bool {
        type_in_parentheses(annotation)
            .filter(|written| written.kind() == "generic_type")
            .and_then(|written| written.child_by_field_name("name"))
            .is_some_and(|name| {
                ALIASES_OF_THEIR_ARGUMENTS.contains(&&self.source[name.byte_range()])
            })
    }

    /// The receiver the types an annotation spells are, as [`kartta_lang::Receivers::ReturnPaths`] writes a union:
    /// `| A | B` for `A | B | null`, `|` for `string | null` and for `string`. `None` where it spells no named type
    /// and one the walk cannot name.
    pub(super) fn spelled_union(&self, annotation: Node<'_>) -> Option<String> {
        let mut waiting = vec![type_in_parentheses(annotation)?];
        let mut names: Vec<&[u8]> = Vec::new();
        while let Some(member) = waiting.pop() {
            match member.kind() {
                "union_type" | "parenthesized_type" | "readonly_type" => {
                    waiting.extend(named_child_nodes(member).rev());
                }
                _ if holds_no_member_of_the_tree(member, self.source) => {}
                _ => names.push(
                    self.held_type(member)
                        .map_or(&b"?"[..], |(start, end)| &self.source[start..end]),
                ),
            }
        }
        if names.iter().all(|&name| name == b"?") {
            return names.is_empty().then(|| "|".to_owned());
        }
        let mut spelled = String::new();
        for (at, name) in names.iter().enumerate() {
            if names[..at].contains(name) {
                continue;
            }
            spelled.push_str(if at == 0 { "| " } else { " | " });
            spelled.push_str(&String::from_utf8_lossy(name));
        }
        Some(spelled)
    }

    /// The span of the one type an annotation spells, unless that type is a type parameter of a declaration around it.
    fn named_type(&self, annotation: Node<'_>) -> Option<Span> {
        let span = annotated_type(annotation)?;
        let written = &self.source[span.0..span.1];
        let generic = std::iter::successors(Some(annotation), Node::parent)
            .filter_map(|around| around.child_by_field_name("type_parameters"))
            .flat_map(named_child_nodes)
            .filter_map(|declared| declared.child_by_field_name("name"))
            .any(|name| &self.source[name.byte_range()] == written);
        (!generic).then_some(span)
    }

    /// The value type a function's return annotation spells: its one type, or the types of its union as
    /// [`Emitter::spelled_union`] spells them, after a `?` where a `Promise` holds them. None where it names no type.
    /// An alias of [`ALIASES_OF_THEIR_ARGUMENTS`] keeps its name here. Where the graph holds no type of that name, a
    /// call on the result binds nothing past the owner tier, and a type the graph holds keeps every tier. With no type
    /// the call would bind by the member's name alone, which is most often another object's.
    pub(super) fn returned_type(&self, function: Node<'_>) -> Vec<String> {
        let Some(annotation) = function.child_by_field_name("return_type") else {
            return Vec::new();
        };
        let promised = written_type(annotation)
            .filter(|written| self.is_promise(*written))
            .and_then(|promise| {
                promise
                    .child_by_field_name("type_arguments")?
                    .named_child(0)
            });
        let spelled = |at| {
            (self.named_type(at).map(|span| self.spelled(span)))
                .or_else(|| self.spelled_union(at).filter(|union| union != "|"))
        };
        promised
            .map_or_else(
                || spelled(annotation),
                |held| spelled(held).map(|held| format!("?{held}")),
            )
            .into_iter()
            .collect()
    }

    fn is_promise(&self, written: Node<'_>) -> bool {
        written.kind() == "generic_type"
            && (written.child_by_field_name("name"))
                .is_some_and(|name| &self.source[name.byte_range()] == b"Promise")
    }

    fn slot_type<'t>(&self, function: Node<'t>) -> Option<Node<'t>> {
        let parent = function.parent()?;
        let is_value = parent.child_by_field_name("value") == Some(function);
        match parent.kind() {
            "variable_declarator" if is_value => written_type(parent.child_by_field_name("type")?),
            "pair" if is_value => {
                let object = parent.parent()?;
                self.member_type(
                    literal_annotation(object)?,
                    parent.child_by_field_name("key")?,
                )
            }
            "object" if function.kind() == "method_definition" => self.member_type(
                literal_annotation(parent)?,
                function.child_by_field_name("name")?,
            ),
            _ => None,
        }
    }

    fn member_type<'t>(&self, annotation: Node<'t>, key: Node<'_>) -> Option<Node<'t>> {
        let body = match annotation.kind() {
            "object_type" => annotation,
            _ => self.declared_type(annotation)?,
        };
        let key = type_name(key, self.source);
        named_child_nodes(body).find_map(|member| match member.kind() {
            "property_signature" if self.names(member, &key) => {
                written_type(member.child_by_field_name("type")?)
            }
            "method_signature" if self.names(member, &key) => Some(member),
            "index_signature" => written_type(member.child_by_field_name("type")?),
            _ => None,
        })
    }

    fn function_type<'t>(&self, slot: Node<'t>, names_left: usize) -> Option<Node<'t>> {
        match slot.kind() {
            "function_type" | "method_signature" => Some(slot),
            "parenthesized_type" => self.function_type(slot.named_child(0)?, names_left),
            _ if names_left > 0 => self.function_type(self.declared_type(slot)?, names_left - 1),
            _ => None,
        }
    }

    // constraint: a type name selects the type alias's value or the interface's body that the file declares at its
    // top level under that name, its type arguments aside
    fn declared_type<'t>(&self, written: Node<'t>) -> Option<Node<'t>> {
        let name = match written.kind() {
            "type_identifier" => written,
            "generic_type" => written.child_by_field_name("name")?,
            _ => return None,
        };
        let declared = self
            .type_declarations
            .get(&self.source[name.byte_range()])?;
        let program = std::iter::successors(Some(written), Node::parent).last()?;
        let declaration = program.descendant_for_byte_range(declared.start, declared.end)?;
        match declaration.kind() {
            "type_alias_declaration" => declaration.child_by_field_name("value"),
            "interface_declaration" => declaration.child_by_field_name("body"),
            _ => None,
        }
    }

    fn names(&self, member: Node<'_>, key: &str) -> bool {
        member
            .child_by_field_name("name")
            .is_some_and(|name| type_name(name, self.source) == key)
    }
}

/// The parameters a parameter list declares, in order.
pub(super) fn parameters_of(parameters: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    named_child_nodes(parameters).filter(|parameter| parameter.kind() != "comment")
}

/// The name a parameter binds where it is one identifier and no annotation spells its type.
pub(super) fn untyped_name(parameter: Node<'_>) -> Option<Node<'_>> {
    match parameter.kind() {
        "identifier" => Some(parameter),
        "required_parameter" | "optional_parameter"
            if parameter.child_by_field_name("type").is_none() =>
        {
            parameter
                .child_by_field_name("pattern")
                .filter(|pattern| pattern.kind() == "identifier")
        }
        _ => None,
    }
}

/// The name a parameter binds where it is one identifier.
pub(super) fn parameter_name(parameter: Node<'_>) -> Option<Node<'_>> {
    parameter
        .child_by_field_name("pattern")
        .filter(|pattern| pattern.kind() == "identifier")
}

/// The type an object literal's annotation, `as` or `satisfies` writes beside it.
pub(super) fn literal_annotation(object: Node<'_>) -> Option<Node<'_>> {
    let parent = object.parent()?;
    match parent.kind() {
        "variable_declarator" | "public_field_definition" | "field_definition"
            if parent.child_by_field_name("value") == Some(object) =>
        {
            written_type(parent.child_by_field_name("type")?)
        }
        "as_expression" | "satisfies_expression" => parent.named_child(1),
        _ => None,
    }
}

/// Whether a type of a union is one the language defines, whose members no file declares: a primitive, a literal, an
/// array, a tuple, a function or a constructor type, and `null` and `undefined`.
fn holds_no_member_of_the_tree(written: Node<'_>, source: &[u8]) -> bool {
    match written.kind() {
        "predefined_type" => !matches!(
            &source[written.byte_range()],
            b"any" | b"unknown" | b"object"
        ),
        "literal_type"
        | "template_literal_type"
        | "array_type"
        | "tuple_type"
        | "function_type"
        | "constructor_type"
        | "comment" => true,
        _ => false,
    }
}

/// The type an annotation writes, out of the parentheses around it.
fn type_in_parentheses(annotation: Node<'_>) -> Option<Node<'_>> {
    let mut written = written_type(annotation)?;
    while written.kind() == "parenthesized_type" {
        written = written.named_child(0)?;
    }
    Some(written)
}

fn written_type(annotation: Node<'_>) -> Option<Node<'_>> {
    if annotation.kind() == "type_annotation" {
        annotation.named_child(0)
    } else {
        Some(annotation)
    }
}
