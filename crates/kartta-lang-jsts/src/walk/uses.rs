use kartta_lang::tree::text;
use kartta_lang::{Access, FILE_SCOPE, Receiver, SymbolId, UseRef};
use tree_sitter::Node;

use super::calls::names_a_class;
use super::context::literal_annotation;
use super::{Binding, Emitter, Held, Span};
use crate::syntax::{start_line, uncommented_children, unwrapped};

impl Emitter<'_> {
    // constraint: a member called or constructed is a call site already, and a JSX element's name is a call
    pub(super) fn member_use(&mut self, member: Node<'_>, caller: SymbolId) {
        if caller == FILE_SCOPE || is_callee(member) {
            return;
        }
        let (Some(object), Some(property)) = (
            member.child_by_field_name("object").map(unwrapped),
            member.child_by_field_name("property"),
        ) else {
            return;
        };
        if !matches!(
            property.kind(),
            "property_identifier" | "private_property_identifier"
        ) {
            return;
        }
        let receiver = match object.kind() {
            "this" => self.this_receiver(),
            _ => Receiver::Path(self.value_owner(object).unwrap_or_default()),
        };
        let access = access_of(member);
        if let Some(literal) = self.literal_held_by(object) {
            let key = (literal, &self.source[property.byte_range()]);
            let in_closure = self.in_closure(property);
            (self.literals).use_property(caller, key, (access, start_line(property), in_closure));
        }
        self.push_use(caller, property, (receiver, access));
    }

    // constraint: an identifier names a module's value where the file imports it or declares it outside every body, a
    // function or a class included, and a body that binds the name again hides it; a declaration, an import or an
    // export of the name is no use
    pub(super) fn value_use(&mut self, identifier: Node<'_>, caller: SymbolId) {
        let binding = self.binding(&self.source[identifier.byte_range()]);
        if !matches!(
            binding,
            Some(
                Binding::Module(_) | Binding::Definition | Binding::Namespace | Binding::Script(_),
            )
        ) || is_callee(identifier)
            || declares(identifier)
        {
            return;
        }
        if let Some(&Binding::Script((start, end))) = binding
            && !(start..end).contains(&identifier.start_byte())
        {
            self.script_uses.push(self.raw.uses.len());
        }
        let access = access_of(identifier);
        self.push_use(caller, identifier, (Receiver::Bare, access));
    }

    // constraint: a key of an object literal writes a field only where the literal's type is written beside it, a
    // declaration's or a field's annotation, `as` or `satisfies`
    pub(super) fn literal_keys(&mut self, object: Node<'_>, caller: SymbolId) {
        if caller == FILE_SCOPE {
            return;
        }
        let Some(span) = literal_type(object) else {
            return;
        };
        let path = self.spelled(span);
        let mut cursor = object.walk();
        for entry in object.named_children(&mut cursor) {
            let key = match entry.kind() {
                "pair" => entry
                    .child_by_field_name("key")
                    .and_then(|key| match key.kind() {
                        "property_identifier" => Some(key),
                        "string" => key
                            .named_child(0)
                            .filter(|text| text.kind() == "string_fragment"),
                        _ => None,
                    }),
                "shorthand_property_identifier" => Some(entry),
                _ => None,
            };
            if let Some(key) = key {
                self.push_use(caller, key, (Receiver::Path(path.clone()), Access::Write));
            }
        }
    }

    fn this_receiver(&self) -> Receiver {
        let in_its_own_member = (self.scopes.last()).is_some_and(|scope| {
            scope.this_of == Some(scope.id)
                && !names_a_class(self.raw.symbols[scope.id.0 as usize].kind)
        });
        match self.this_class() {
            Some(_) if in_its_own_member => Receiver::Own,
            Some(owner) => Receiver::Path(owner),
            None => Receiver::Path(String::new()),
        }
    }

    // constraint: TypeScript gives a cast the type it names, whatever the value's own (checker.ts:38110,
    // checkAssertionWorker), and a field of `this` the type a call on it is looked up in
    /// The owner of a member read or written on `value`.
    fn value_owner(&self, value: Node<'_>) -> Option<String> {
        match value.kind() {
            "identifier" => Some(self.named_owner(value)),
            "member_expression" => {
                (self.held_by_a_field(value)).or_else(|| self.path_of_a_field(value))
            }
            "call_expression" | "await_expression" if !self.file_is_generated => {
                self.returned_path(value)
            }
            "as_expression" => self.spelled_union(uncommented_children(value).nth(1)?),
            "type_assertion" => {
                self.spelled_union(uncommented_children(value.named_child(0)?).next()?)
            }
            _ => None,
        }
    }

    /// The path of `field`, a field of a value the file knows the owner of, for the graph to follow to the type that
    /// the field holds: `Holder::.shape` for `p.shape`. A field of a field spells none, so that each member of a chain
    /// reads a bounded part of it.
    fn path_of_a_field(&self, field: Node<'_>) -> Option<String> {
        let object = unwrapped(field.child_by_field_name("object")?);
        let owner = match object.kind() {
            "member_expression" => None,
            "this" => self.this_class(),
            _ => self.value_owner(object),
        }?;
        let name = field.child_by_field_name("property")?;
        (!owner.is_empty()).then(|| format!("{owner}::.{}", text(name, self.source)))
    }

    // constraint: a value the file declares names the type its declaration spells, the types of its union, the path of
    // the call that initializes it, or none; any other name, a class, an import or a global, keeps its name, as the
    // receiver of a call does
    fn named_owner(&self, object: Node<'_>) -> String {
        let name = &self.source[object.byte_range()];
        match self.binding(name) {
            Some(
                Binding::Value(held)
                | Binding::Local(_, held)
                | Binding::Module(held)
                | Binding::Parameter(held),
            ) => match held {
                Some(Held::Type(typed) | Held::Constructed(typed)) => self.spelled(*typed),
                Some(Held::Receiver(receiver)) => self.receivers[*receiver].clone(),
                Some(Held::Literal(_)) | None => String::new(),
            },
            Some(Binding::Type | Binding::Definition | Binding::Namespace | Binding::Script(_))
            | None => String::from_utf8_lossy(name).into_owned(),
        }
    }

    // constraint: a declaration with no annotation holds the type of its initializer, which for an object literal is
    // the type of the literal's own members (checker.ts:11883-11944, :33562-33693)
    /// The first byte of the object literal that initializes the value `object` names, where it names one.
    fn literal_held_by(&self, object: Node<'_>) -> Option<usize> {
        if object.kind() != "identifier" {
            return None;
        }
        match self.binding(&self.source[object.byte_range()])? {
            Binding::Value(held)
            | Binding::Local(_, held)
            | Binding::Module(held)
            | Binding::Parameter(held) => match held {
                Some(Held::Literal(literal)) => Some(*literal),
                _ => None,
            },
            Binding::Type | Binding::Definition | Binding::Namespace | Binding::Script(_) => None,
        }
    }

    pub(super) fn binding(&self, name: &[u8]) -> Option<&Binding> {
        self.bindings
            .get(name)
            .or_else(|| self.module_bindings.get(name))
    }

    // constraint: a value of the file's top level is mostly the class that a loader hands out under its own name, as in
    // `const { Shape } = load()`
    /// The name that `new`, a `new` expression, constructs; `None` for any other expression, for the name of a
    /// parameter or a local, and for a dotted name whose first name the file declares as a value.
    pub(super) fn constructed_type(&self, new: Node<'_>) -> Option<Span> {
        let class = new.child_by_field_name("constructor")?;
        let is_a_value = match self.binding(&self.source[named_from(class)?.byte_range()]) {
            Some(Binding::Value(_) | Binding::Local(..) | Binding::Parameter(_)) => true,
            Some(Binding::Module(_)) => class.kind() == "member_expression",
            _ => false,
        };
        (!is_a_value).then(|| (class.start_byte(), class.end_byte()))
    }

    pub(super) fn spelled(&self, (start, end): Span) -> String {
        String::from_utf8_lossy(&self.source[start..end]).into_owned()
    }

    fn push_use(
        &mut self,
        caller: SymbolId,
        name: Node<'_>,
        (receiver, access): (Receiver, Access),
    ) {
        let spelled = String::from_utf8_lossy(&self.source[name.byte_range()]).into_owned();
        let mut site = UseRef::new(caller, spelled, receiver, start_line(name));
        site.access = access;
        site.in_closure = self.in_closure(name);
        self.raw.uses.push(site);
    }
}

pub(super) fn names_a_value(kind: &str) -> bool {
    matches!(
        kind,
        "identifier" | "shorthand_property_identifier" | "shorthand_property_identifier_pattern"
    )
}

fn is_callee(node: Node<'_>) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    let field = match parent.kind() {
        "call_expression" => "function",
        "new_expression" => "constructor",
        "jsx_opening_element" | "jsx_self_closing_element" | "jsx_closing_element" => "name",
        _ => return false,
    };
    parent.child_by_field_name(field) == Some(node)
}

fn declares(identifier: Node<'_>) -> bool {
    let mut at = identifier;
    while let Some(parent) = at.parent() {
        let in_field = |field| parent.child_by_field_name(field) == Some(at);
        return match parent.kind() {
            "object_pattern" | "array_pattern" | "rest_pattern" => {
                at = parent;
                continue;
            }
            "pair_pattern" if in_field("value") => {
                at = parent;
                continue;
            }
            "assignment_pattern" | "object_assignment_pattern" if in_field("left") => {
                at = parent;
                continue;
            }
            "variable_declarator"
            | "function_declaration"
            | "generator_function_declaration"
            | "function_signature"
            | "class_declaration"
            | "abstract_class_declaration"
            | "internal_module"
            | "module"
            | "index_signature" => in_field("name"),
            "for_in_statement" => in_field("left") && parent.child_by_field_name("kind").is_some(),
            "required_parameter" | "optional_parameter" => in_field("pattern"),
            "import_specifier" | "import_clause" | "namespace_import" | "export_specifier" => true,
            _ => false,
        };
    }
    false
}

// constraint: only the outermost expression on the left of an assignment is assigned, a name a destructuring pattern
// there holds included; `a.b` in `a.b.c = v` is read
fn access_of(site: Node<'_>) -> Access {
    let mut at = site;
    while let Some(parent) = at.parent() {
        let left = |field| parent.child_by_field_name(field) == Some(at);
        return match parent.kind() {
            "parenthesized_expression"
            | "non_null_expression"
            | "array_pattern"
            | "object_pattern"
            | "rest_pattern"
            | "pair_pattern" => {
                at = parent;
                continue;
            }
            "assignment_pattern" | "object_assignment_pattern" if left("left") => {
                at = parent;
                continue;
            }
            "assignment_expression" | "for_in_statement" if left("left") => Access::Write,
            "augmented_assignment_expression" if left("left") => Access::Update,
            "update_expression" => Access::Update,
            _ => Access::Read,
        };
    }
    Access::Read
}

fn literal_type(object: Node<'_>) -> Option<Span> {
    annotated_type(literal_annotation(object)?)
}

/// What the `new` that initializes a declaration is written on.
pub(super) fn constructor_of(declaration: Node<'_>) -> Option<Node<'_>> {
    (declaration.child_by_field_name("value"))
        .filter(|value| value.kind() == "new_expression")?
        .child_by_field_name("constructor")
}

/// The first name of a name, qualified or not: `ns` of `ns.Shape`.
pub(super) fn named_from(mut path: Node<'_>) -> Option<Node<'_>> {
    while path.kind() == "member_expression" {
        path = path.child_by_field_name("object")?;
    }
    (path.kind() == "identifier").then_some(path)
}

// constraint: a type names an owner only where it is one name, qualified or not, its type arguments aside
pub(super) fn annotated_type(annotation: Node<'_>) -> Option<Span> {
    let written = if annotation.kind() == "type_annotation" {
        annotation.named_child(0)?
    } else {
        annotation
    };
    let name = match written.kind() {
        "type_identifier" | "nested_type_identifier" | "identifier" => written,
        "generic_type" => written.child_by_field_name("name")?,
        _ => return None,
    };
    Some((name.start_byte(), name.end_byte()))
}
