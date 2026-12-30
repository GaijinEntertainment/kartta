//! Objective-C and Objective-C++, read through the C and C++ walk.
//!
//! The Objective-C grammar reads C and Objective-C but no C++, and the C++ grammar no Objective-C, so neither tree
//! alone serves an `.mm` file, which writes both. The Objective-C tree locates what C++ cannot read, and a copy of the
//! file that keeps every line where it stands writes each such construct as C++ the walk reads: a class interface and
//! a protocol as a class, a method as a member function named by its selector, an implementation's methods as
//! out-of-line definitions. The C and C++ walk then reads the copy as it reads any other file, and the selectors and
//! the signatures as the file writes them are put back.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use kartta_lang::tree::{child_nodes, line, named_child_nodes, parse, text, uncommented};
use kartta_lang::{RawExtraction, SymbolKind};
use tree_sitter::{Node, TreeCursor};

/// The tree-sitter Objective-C grammar.
pub(crate) fn grammar() -> tree_sitter::Language {
    tree_sitter_objc::LANGUAGE.into()
}

/// Whether `source` opens as the scripts and functions MATLAB and Octave write in `.m` files do, with a `%` comment
/// or a `function` line, which no Objective-C file opens with.
pub(crate) fn opens_as_matlab(source: &[u8]) -> bool {
    let opening = source.trim_ascii_start();
    opening.first() == Some(&b'%')
        || (opening.strip_prefix(b"function"))
            .is_some_and(|rest| rest.first().is_some_and(u8::is_ascii_whitespace))
}

pub(crate) fn extract(source: &[u8]) -> RawExtraction {
    if opens_as_matlab(source) {
        return RawExtraction::default();
    }
    let repaired = crate::repair::for_objc_parse(source);
    let source = repaired.as_deref().unwrap_or(source);
    let Some(tree) = parse(&grammar(), source) else {
        return RawExtraction::default();
    };
    let mut copy = Copy::new(source);
    copy.walk(tree.root_node());
    copy.copy_to(source.len());
    drop(tree);

    let mut raw = crate::extract(&copy.out, true);
    copy.restore(&mut raw);
    raw
}

/// Whether a line of `source` opens an Objective-C class interface or protocol, `@interface` or `@protocol` after
/// nothing but blanks, which no C or C++ file writes.
pub(crate) fn declares_a_class(source: &[u8]) -> bool {
    memchr::memchr_iter(b'@', source).any(|at| {
        let opens_its_line = source[..at]
            .iter()
            .rev()
            .take_while(|&&byte| byte != b'\n')
            .all(|&byte| byte == b' ' || byte == b'\t');
        let keyword = &source[at + 1..];
        opens_its_line
            && [&b"interface"[..], b"protocol"].iter().any(|word| {
                keyword.starts_with(word)
                    && keyword
                        .get(word.len())
                        .is_none_or(|&byte| !is_name_byte(char::from(byte)))
            })
    })
}

/// Where a member the walk meets is declared, which decides how the copy writes it.
enum Members {
    /// Outside every class: a member there is a misreading, and the copy blanks it.
    None,
    /// A class interface or a protocol, which the copy writes as a class body.
    Class,
    /// A category, an extension or the implementation of the class, whose methods the copy writes out of line.
    OutOfLine(String),
}

/// What the copy wrote for a definition, to put back what the file writes.
struct Head {
    line: u32,
    name: String,
    signature: Option<String>,
    kind: Option<SymbolKind>,
}

struct Copy<'s> {
    source: &'s [u8],
    out: Vec<u8>,
    at: usize,
    members: Members,
    within: Option<String>,
    supers: HashMap<String, String>,
    selectors: HashMap<String, String>,
    encodings: HashMap<String, String>,
    written: Option<HashSet<String>>,
    declared: Option<HashSet<String>>,
    heads: Vec<Head>,
    sent: HashMap<String, String>,
}

impl<'s> Copy<'s> {
    fn new(source: &'s [u8]) -> Self {
        Self {
            source,
            out: Vec::with_capacity(source.len() + source.len() / 8),
            at: 0,
            members: Members::None,
            within: None,
            supers: HashMap::new(),
            selectors: HashMap::new(),
            encodings: HashMap::new(),
            written: None,
            declared: None,
            heads: Vec::new(),
            sent: HashMap::new(),
        }
    }

    /// Copies the source up to `end` as it is.
    fn copy_to(&mut self, end: usize) {
        if end > self.at {
            self.out.extend_from_slice(&self.source[self.at..end]);
            self.at = end;
        }
    }

    /// Drops the source up to `end`, keeping its line breaks so every later line stays where it stands.
    fn skip_to(&mut self, end: usize) {
        if end > self.at {
            let breaks = memchr::memchr_iter(b'\n', &self.source[self.at..end]).count();
            self.out.extend(std::iter::repeat_n(b'\n', breaks));
            self.at = end;
        }
    }

    fn emit(&mut self, text: &str) {
        self.out.extend_from_slice(text.as_bytes());
    }

    /// Writes `text` in place of `node`.
    fn replace(&mut self, node: Node<'_>, text: &str) {
        self.copy_to(node.start_byte());
        self.emit(text);
        self.skip_to(node.end_byte());
    }

    fn walk(&mut self, root: Node<'_>) {
        let mut cursor = root.walk();
        loop {
            if self.enter(cursor.node()) && cursor.goto_first_child() {
                continue;
            }
            if !next_in_preorder(&mut cursor) {
                return;
            }
        }
    }

    /// Writes `node` into the copy where C++ cannot read it as written, and answers whether its children are still
    /// to be walked.
    fn enter(&mut self, node: Node<'_>) -> bool {
        match node.kind() {
            "class_interface" | "protocol_declaration" => self.interface(node),
            "class_implementation" => self.implementation(node),
            "method_declaration" | "method_definition" => self.method(node),
            "property_declaration" => self.property(node),
            "instance_variables" => self.instance_variables(node),
            "class_declaration"
            | "protocol_forward_declaration"
            | "module_import"
            | "compatibility_alias_declaration"
            | "property_implementation"
            | "visibility_specification" => self.replace(node, ""),
            "message_expression" if !node.has_error() => self.send(node),
            "block_literal" => self.block(node),
            "array_literal" | "dictionary_literal" => self.collection(node),
            "selector_expression" | "encode_expression" | "available_expression" => {
                self.replace(node, "0");
            }
            "identifier" if self.within.is_some() && &self.source[node.byte_range()] == b"self" => {
                self.replace(node, "this");
            }
            "typeof_specifier" if self.within.is_some() && is_typeof_self(node, self.source) => {
                let class = self.within.as_ref().map(|class| format!("{class} *"));
                self.replace(node, class.as_deref().unwrap_or_default());
            }
            "block_pointer_declarator" | "abstract_block_pointer_declarator" => {
                if let Some(caret) = node.child(0).filter(|caret| caret.kind() == "^") {
                    self.replace(caret, "*");
                }
                return true;
            }
            "type_qualifier" if !is_cpp_qualifier(&self.source[node.byte_range()]) => {
                self.replace(node, "");
            }
            "@end" if matches!(self.members, Members::Class) => self.replace(node, "};"),
            "in" if !node.is_named() => self.replace(node, ":"),
            "#import" => self.replace(node, "#include"),
            keyword if !node.is_named() && keyword.starts_with('@') => {
                self.replace(node, at_keyword(keyword));
            }
            _ => return true,
        }
        false
    }

    /// A class interface, a category, an extension or a protocol: a class's interface and a protocol become a class,
    /// whose parents are its superclass and the protocols it adopts, and a category's or an extension's declarations
    /// declare members of the class out of line.
    fn interface(&mut self, node: Node<'_>) {
        let Some(name) = class_name(node, self.source) else {
            self.replace(node, "");
            return;
        };
        let body = head_end(node);
        self.declared = None;
        let extends = node.child_by_field_name("category").is_some()
            || child_nodes(node).any(|child| child.kind() == "(");
        let outer = if extends {
            self.replace_range(node.start_byte(), body, "");
            std::mem::replace(&mut self.members, Members::OutOfLine(name))
        } else {
            let mut parents: Vec<String> = node
                .child_by_field_name("superclass")
                .map(|superclass| text(superclass, self.source))
                .into_iter()
                .collect();
            if let Some(superclass) = parents.first() {
                self.supers.insert(name.clone(), superclass.clone());
            }
            parents.extend(adopted(node, self.source));
            let head = if parents.is_empty() {
                format!("class {name} {{public:")
            } else {
                format!(
                    "class {name} : public {} {{public:",
                    parents.join(", public ")
                )
            };
            self.replace_range(node.start_byte(), body, &head);
            if node.kind() == "protocol_declaration" {
                self.heads.push(Head {
                    line: line(node.start_position().row),
                    name,
                    signature: None,
                    kind: Some(SymbolKind::Interface),
                });
            }
            std::mem::replace(&mut self.members, Members::Class)
        };
        self.walk_from(node, body);
        self.members = outer;
    }

    /// A class's implementation, whose methods define members of the class out of line.
    fn implementation(&mut self, node: Node<'_>) {
        let Some(name) = class_name(node, self.source) else {
            self.replace(node, "");
            return;
        };
        let body = head_end(node);
        self.replace_range(node.start_byte(), body, "");
        if let Some(superclass) = node.child_by_field_name("superclass") {
            self.supers
                .insert(name.clone(), text(superclass, self.source));
        }
        let outer = std::mem::replace(&mut self.members, Members::OutOfLine(name));
        self.walk_from(node, body);
        self.members = outer;
    }

    /// Walks the children of `node` that start at `from` or after it.
    fn walk_from(&mut self, node: Node<'_>, from: usize) {
        for child in child_nodes(node).filter(|child| child.start_byte() >= from) {
            self.walk(child);
        }
    }

    fn replace_range(&mut self, start: usize, end: usize, text: &str) {
        self.copy_to(start);
        self.emit(text);
        self.skip_to(end);
    }

    /// A method's head, written as a member function's: in a class body as declared, in a category as declared out of
    /// line, and in an implementation as defined out of line, before the body it keeps.
    fn method(&mut self, node: Node<'_>) {
        let owner = match &self.members {
            Members::None => {
                self.replace(node, "");
                return;
            }
            Members::Class => None,
            Members::OutOfLine(owner) => Some(owner.clone()),
        };
        let method = Method::of(node, self.source);
        let body = child_nodes(node).find(|child| child.kind() == "compound_statement");
        let end = body.map_or_else(|| node.end_byte(), |body| body.start_byte());
        let encoded = self.encode(&method.selector);

        let mut head = String::new();
        if owner.is_none() && method.of_class {
            head.push_str("static ");
        }
        head.push_str(&method.returns);
        head.push(' ');
        if let Some(owner) = &owner {
            head.push_str(owner);
            head.push_str("::");
        }
        head.push_str(&encoded);
        head.push('(');
        head.push_str(&method.parameters.join(", "));
        head.push_str(if body.is_some() { ") " } else { ");" });
        self.replace_range(node.start_byte(), end, &head);

        let signature = uncommented(node, node.start_byte()..end, self.source);
        let signature = signature.trim_end().trim_end_matches(';').trim_end();
        self.heads.push(Head {
            line: line(node.start_position().row),
            name: method.selector,
            signature: (!signature.is_empty()).then(|| signature.to_owned()),
            kind: None,
        });
        if let Some(body) = body {
            let outer = std::mem::replace(&mut self.within, owner);
            self.walk(body);
            self.within = outer;
        }
    }

    /// A message send, written as the call of a member named by its selector on its receiver: `this` for `self` in a
    /// method, the superclass the file names for `super`, through its scope, as a class whose name the receiver
    /// spells, capitalized as a class's name is, and on any other receiver as on a value. The member's name is the one
    /// [`sent`](Self::sent) gives the selector, which tells the send from a call of C++ beside it.
    fn send(&mut self, node: Node<'_>) {
        let Some(receiver) = node.child_by_field_name("receiver") else {
            self.replace(node, "0");
            return;
        };
        let mut selector = String::new();
        let mut named_at = None;
        let mut arguments = Vec::new();
        for at in 0..node.child_count() {
            let Some(child) = node.child(at) else {
                continue;
            };
            match (node.field_name_for_child(at), child.kind()) {
                (Some("method"), _) => {
                    selector.push_str(&text(child, self.source));
                    named_at = named_at.or_else(|| Some(child.start_byte()));
                }
                (_, ":") => selector.push(':'),
                (Some("receiver"), _) | (_, "comment") => {}
                _ if child.is_named() => arguments.push(child),
                _ => {}
            }
        }
        let encoded = self.encode(&selector);
        self.replace_range(node.start_byte(), receiver.start_byte(), "");
        let operator = self.receiver(receiver);
        let name = self.sent(&selector, &encoded);
        self.skip_to(named_at.unwrap_or(self.at));
        self.emit(operator);
        self.emit(&name);
        self.emit("(");
        for (at, argument) in arguments.into_iter().enumerate() {
            self.skip_to(argument.start_byte());
            if at > 0 {
                self.emit(", ");
            }
            self.walk(argument);
            self.copy_to(argument.end_byte());
        }
        self.emit(")");
        self.skip_to(node.end_byte());
    }

    /// Writes a send's receiver, and answers the operator that takes the member after it.
    fn receiver(&mut self, receiver: Node<'_>) -> &'static str {
        if let Some((written, operator)) = named_class(receiver, self.source, self.within.is_some())
        {
            self.replace(receiver, written);
            return operator;
        }
        match receiver.kind() {
            "identifier" => {
                let name = text(receiver, self.source);
                let (written, operator) = match name.as_str() {
                    "self" if self.within.is_some() => ("this".to_owned(), "->"),
                    "super" => self
                        .within
                        .as_ref()
                        .and_then(|class| self.supers.get(class))
                        .map_or_else(|| (name.clone(), "::"), |base| (base.clone(), "::")),
                    _ if names_a_class(&name) => (name, "::"),
                    _ => (name, "->"),
                };
                self.replace(receiver, &written);
                operator
            }
            "field_expression"
            | "call_expression"
            | "message_expression"
            | "subscript_expression"
            | "parenthesized_expression" => {
                self.walk(receiver);
                self.copy_to(receiver.end_byte());
                "->"
            }
            _ => {
                self.copy_to(receiver.start_byte());
                self.emit("(");
                self.walk(receiver);
                self.copy_to(receiver.end_byte());
                self.emit(")");
                "->"
            }
        }
    }

    /// A block literal, written as a lambda that captures by reference, so the calls and the reads of its body are
    /// the enclosing function's.
    fn block(&mut self, node: Node<'_>) {
        let Some(body) = child_nodes(node).find(|child| child.kind() == "compound_statement")
        else {
            self.replace(node, "0");
            return;
        };
        self.copy_to(node.start_byte());
        self.emit("[&]");
        match child_nodes(node).find(|child| child.kind() == "parameter_list") {
            Some(parameters) => {
                self.skip_to(parameters.start_byte());
                self.walk(parameters);
                self.copy_to(parameters.end_byte());
            }
            None => self.emit("()"),
        }
        self.skip_to(body.start_byte());
        self.walk(body);
    }

    /// An array or a dictionary literal, written as a parenthesized list of its elements, keys and values alike.
    fn collection(&mut self, node: Node<'_>) {
        if node.named_child_count() == 0 {
            self.replace(node, "0");
            return;
        }
        for child in child_nodes(node) {
            match child.kind() {
                "@" => self.replace(child, ""),
                "[" | "{" => self.replace(child, "("),
                "]" | "}" => self.replace(child, ")"),
                ":" => self.replace(child, ","),
                "dictionary_pair" => self.collection(child),
                _ => self.walk(child),
            }
        }
    }

    /// A property, a field of its class followed by the accessors it declares: its attributes are dropped, and in a
    /// category or an extension, which declares no field of its own, only the accessors are written, out of line.
    fn property(&mut self, node: Node<'_>) {
        let declaration = child_nodes(node).find(|child| child.kind() == "struct_declaration");
        let Some(declaration) = declaration.filter(|_| !matches!(self.members, Members::None))
        else {
            self.replace(node, "");
            return;
        };
        let accessors = self.accessors(node, declaration);
        if matches!(self.members, Members::Class) {
            self.replace_range(node.start_byte(), declaration.start_byte(), "");
            self.walk(declaration);
            self.copy_to(declaration.end_byte());
        } else {
            self.replace_range(node.start_byte(), declaration.end_byte(), "");
        }
        self.emit(&accessors);
    }

    // constraint: a property declares a getter named by its `getter=` or else its own name, and unless it is
    // `readonly` a setter named by its `setter=` or else `set` and its name capitalized, each only where its class,
    // category or extension declares no method of that selector (`SemaObjC::ProcessPropertyDecl`,
    // clang/lib/Sema/SemaObjCProperty.cpp:2372 and :2451, `SelectorTable::constructSetterName`,
    // clang/lib/Basic/IdentifierTable.cpp:758)
    /// The accessors `node` declares, written as member functions' declarations in the class body or out of line,
    /// with the property's head as their signature.
    fn accessors(&mut self, node: Node<'_>, declaration: Node<'_>) -> String {
        let attributes = Attributes::of(node, self.source);
        let owner = match &self.members {
            Members::OutOfLine(owner) => format!("{owner}::"),
            _ => String::new(),
        };
        let of_class = if attributes.of_class && owner.is_empty() {
            "static "
        } else {
            ""
        };
        let line = line(declaration.end_position().row);
        let head = uncommented(node, node.start_byte()..declaration.end_byte(), self.source);
        let head = head.trim_end().trim_end_matches(';').trim_end().to_owned();
        let declarators: Vec<Node<'_>> = child_nodes(declaration)
            .filter(|child| child.kind() == "struct_declarator")
            .filter_map(|declarator| declarator.named_child(0))
            .collect();
        let specifiers = declarators
            .first()
            .map_or_else(|| declaration.start_byte(), Node::start_byte);
        let specifiers =
            String::from_utf8_lossy(&self.source[declaration.start_byte()..specifiers]);
        let mut written = String::new();
        for declarator in declarators {
            let Some(name) = declared_name(declarator) else {
                continue;
            };
            let before = cpp_type(&format!(
                "{specifiers} {}",
                String::from_utf8_lossy(&self.source[declarator.start_byte()..name.start_byte()])
            ));
            let after =
                String::from_utf8_lossy(&self.source[name.end_byte()..declarator.end_byte()]);
            let after = if after.trim().is_empty() {
                String::new()
            } else {
                cpp_type(&after)
            };
            let property = text(name, self.source);
            let getter = (attributes.getter.clone()).unwrap_or_else(|| property.clone());
            let (returns, trailing) = if after.is_empty() {
                (before.as_str(), String::new())
            } else {
                ("auto", format!(" -> {before}{after}"))
            };
            if let Some(getter) = self.undeclared(node, getter, (line, &head)) {
                let _ = write!(written, " {of_class}{returns} {owner}{getter}(){trailing};");
            }
            let setter = (attributes.setter.clone()).unwrap_or_else(|| setter_of(&property));
            if !attributes.readonly
                && let Some(setter) = self.undeclared(node, setter, (line, &head))
            {
                let _ = write!(
                    written,
                    " void {owner}{setter}({before} {property}{after});"
                );
            }
        }
        written
    }

    /// The name the copy writes `selector` under where the class, the category or the extension that declares the
    /// property `node` declares no method of it, recording the accessor's head at `line`.
    fn undeclared(
        &mut self,
        node: Node<'_>,
        selector: String,
        (line, head): (u32, &str),
    ) -> Option<String> {
        if self.declares(node, &selector) {
            return None;
        }
        let encoded = self.encode(&selector);
        self.heads.push(Head {
            line,
            name: selector,
            signature: Some(head.to_owned()),
            kind: None,
        });
        Some(encoded)
    }

    /// Whether the class, the category or the extension that declares the property `node` declares a method of
    /// `selector` itself.
    fn declares(&mut self, node: Node<'_>, selector: &str) -> bool {
        let source = self.source;
        let declared = self.declared.get_or_insert_with(|| {
            (node.parent().into_iter())
                .flat_map(child_nodes)
                .filter(|child| child.kind() == "method_declaration")
                .map(|method| Method::of(method, source).selector)
                .collect()
        });
        declared.contains(selector)
    }

    /// The instance variables of a class, fields of its body; an implementation's, outside every class body the copy
    /// writes, are dropped.
    fn instance_variables(&mut self, node: Node<'_>) {
        if !matches!(self.members, Members::Class) {
            self.replace(node, "");
            return;
        }
        for child in child_nodes(node) {
            if matches!(child.kind(), "{" | "}") {
                self.replace(child, "");
            } else {
                self.walk(child);
            }
        }
    }

    /// The name C++ reads for `selector`: each colon written as `_0_`, which keeps the name one the walk keys, and as
    /// many `_0_` more as set it apart from a keyword of C++, from another selector's name and from every name the
    /// file writes, so that only the names the copy wrote are read back as selectors.
    fn encode(&mut self, selector: &str) -> String {
        if !selector.contains(':') && !is_cpp_keyword(selector) {
            return selector.to_owned();
        }
        if let Some(encoded) = self.encodings.get(selector) {
            return encoded.clone();
        }
        let written = (self.written).get_or_insert_with(|| encoded_spellings(self.source));
        let mut encoded = selector.replace(':', ENCODED_COLON);
        while is_cpp_keyword(&encoded)
            || self.selectors.contains_key(&encoded)
            || written.contains(&encoded)
        {
            encoded.push_str(ENCODED_COLON);
        }
        self.selectors.insert(encoded.clone(), selector.to_owned());
        self.encodings.insert(selector.to_owned(), encoded.clone());
        encoded
    }

    /// The name the copy writes a send under: `_0_` before the selector's `encoded` name, and as many `_0_` more as
    /// set it apart from every other name of the copy and of the file, so that a call of that name is the send and no
    /// C++ call beside it.
    fn sent(&mut self, selector: &str, encoded: &str) -> String {
        if let Some(sent) = self.sent.get(selector) {
            return sent.clone();
        }
        let written = (self.written).get_or_insert_with(|| encoded_spellings(self.source));
        let mut sent = format!("{ENCODED_COLON}{encoded}");
        while self.selectors.contains_key(&sent) || written.contains(&sent) {
            sent.push_str(ENCODED_COLON);
        }
        self.selectors.insert(sent.clone(), selector.to_owned());
        self.sent.insert(selector.to_owned(), sent.clone());
        sent
    }

    /// Puts back the sends, the selectors, the signatures and the kinds the file writes into what the walk read from
    /// the copy.
    fn restore(&self, raw: &mut RawExtraction) {
        if !self.sent.is_empty() {
            for call in &mut raw.calls {
                let name = call.callee.rsplit("::").next().unwrap_or_default();
                call.sends_a_message |= (self.selectors.get(name))
                    .and_then(|selector| self.sent.get(selector))
                    .is_some_and(|sent| sent == name);
            }
        }
        if !self.selectors.is_empty() {
            self.decode_names(raw);
        }
        let heads: HashMap<(u32, &str), &Head> = (self.heads.iter())
            .map(|head| ((head.line, head.name.as_str()), head))
            .collect();
        for symbol in &mut raw.symbols {
            let Some(head) = heads
                .get(&(symbol.line, symbol.name.as_str()))
                .filter(|_| symbol.kind != SymbolKind::Field)
            else {
                continue;
            };
            if head.signature.is_some() {
                symbol.signature.clone_from(&head.signature);
            }
            symbol.kind = head.kind.unwrap_or(symbol.kind);
        }
    }

    fn decode_names(&self, raw: &mut RawExtraction) {
        for symbol in &mut raw.symbols {
            self.decode(&mut symbol.name);
            self.decode(&mut symbol.qualified_name);
            symbol
                .signature
                .iter_mut()
                .for_each(|signature| self.decode(signature));
        }
        for callable in &mut raw.callables {
            self.decode(&mut callable.key);
        }
        for call in &mut raw.calls {
            self.decode(&mut call.callee);
        }
        for used in &mut raw.uses {
            self.decode(&mut used.name);
        }
    }

    /// Writes back each name in `text` that the copy encoded a selector as.
    fn decode(&self, text: &mut String) {
        if !text.contains(ENCODED_COLON) {
            return;
        }
        let mut decoded = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some(start) = rest.find(is_name_byte) {
            decoded.push_str(&rest[..start]);
            rest = &rest[start..];
            let end = rest
                .find(|ch: char| !is_name_byte(ch))
                .unwrap_or(rest.len());
            let name = &rest[..end];
            decoded.push_str(self.selectors.get(name).map_or(name, String::as_str));
            rest = &rest[end..];
        }
        decoded.push_str(rest);
        *text = decoded;
    }
}

/// What a send's receiver that names a class is written as, with the operator after it: the class `[Widget alloc]`
/// or `[Widget new]` makes an instance of, `Widget::`, whose receiver a class's name spells, and in a method, for
/// `[self class]`, `self.class`, `[self alloc]` and `[self new]`, the method's own object, `this->`, as `self` is.
fn named_class<'s>(
    node: Node<'_>,
    source: &'s [u8],
    in_a_method: bool,
) -> Option<(&'s str, &'static str)> {
    let (receiver, method) = match node.kind() {
        "message_expression" if node.named_child_count() == 2 && !node.has_error() => (
            node.child_by_field_name("receiver")?,
            node.child_by_field_name("method")?,
        ),
        "field_expression" => (
            node.child_by_field_name("argument")?,
            node.child_by_field_name("field")?,
        ),
        _ => return None,
    };
    if receiver.kind() != "identifier" {
        return None;
    }
    let class = std::str::from_utf8(&source[receiver.byte_range()]).ok()?;
    let method = &source[method.byte_range()];
    if class == "self" {
        let own = match node.kind() {
            "field_expression" => method == b"class",
            _ => matches!(method, b"class" | b"alloc" | b"new"),
        };
        return (in_a_method && own).then_some(("this", "->"));
    }
    (node.kind() == "message_expression"
        && matches!(method, b"alloc" | b"new")
        && names_a_class(class))
    .then_some((class, "::"))
}

/// Whether a send's receiver written as `name` names a class: a capitalized name, after any leading `_` a private
/// class takes, as `_ASPendingState`, where an instance variable's `_name` is in lower case.
fn names_a_class(name: &str) -> bool {
    name.trim_start_matches('_')
        .starts_with(|ch: char| ch.is_ascii_uppercase())
}

/// Whether `node` is `typeof(self)` or a spelling of it, `__typeof__(self)`, which types a block's `weakSelf`.
fn is_typeof_self(node: Node<'_>, source: &[u8]) -> bool {
    let mut named = named_child_nodes(node);
    named
        .next()
        .is_some_and(|only| only.kind() == "identifier" && &source[only.byte_range()] == b"self")
        && named.next().is_none()
}

/// What a property's attributes say of its accessors: the getter and the setter they name, whether it has no setter,
/// and whether it is the class's own.
#[derive(Default)]
struct Attributes {
    getter: Option<String>,
    setter: Option<String>,
    readonly: bool,
    of_class: bool,
}

impl Attributes {
    fn of(node: Node<'_>, source: &[u8]) -> Self {
        let mut attributes = Self::default();
        let written = child_nodes(node)
            .filter(|child| child.kind() == "property_attributes_declaration")
            .flat_map(named_child_nodes);
        for attribute in written {
            let mut words = named_child_nodes(attribute).map(|word| text(word, source));
            match (words.next().as_deref(), words.next()) {
                (Some("readonly"), _) => attributes.readonly = true,
                (Some("class"), _) => attributes.of_class = true,
                (Some("getter"), Some(name)) => attributes.getter = Some(name),
                (Some("setter"), Some(name)) => attributes.setter = Some(format!("{name}:")),
                _ => {}
            }
        }
        attributes
    }
}

/// The name a property's declarator declares, inside its pointers, its block and its parentheses.
fn declared_name(declarator: Node<'_>) -> Option<Node<'_>> {
    let mut declarator = declarator;
    while !matches!(declarator.kind(), "identifier" | "field_identifier") {
        declarator =
            (declarator.child_by_field_name("declarator")).or_else(|| declarator.named_child(0))?;
    }
    Some(declarator)
}

/// The selector of the setter a property of `name` declares where it names none: `set`, then `name` with its first
/// letter in upper case, then the colon of its one argument.
pub(crate) fn setter_of(name: &str) -> String {
    let mut letters = name.chars();
    let first = letters.next().map(|first| first.to_ascii_uppercase());
    format!(
        "set{}{}:",
        first.map(String::from).unwrap_or_default(),
        letters.as_str()
    )
}

/// Moves `cursor` past the subtree it stands on to the next node in preorder, and answers whether it found one.
fn next_in_preorder(cursor: &mut TreeCursor<'_>) -> bool {
    while !cursor.goto_next_sibling() {
        if !cursor.goto_parent() {
            return false;
        }
    }
    true
}

/// The names `source` writes that hold an encoded colon, which no selector may be encoded as.
fn encoded_spellings(source: &[u8]) -> HashSet<String> {
    let is_name = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
    let mut spellings = HashSet::new();
    let mut at = 0;
    while let Some(found) = source[at..]
        .windows(ENCODED_COLON.len())
        .position(|window| window == ENCODED_COLON.as_bytes())
    {
        let hit = at + found;
        let start = source[..hit]
            .iter()
            .rposition(|byte| !is_name(byte))
            .map_or(0, |before| before + 1);
        let end = source[hit..]
            .iter()
            .position(|byte| !is_name(byte))
            .map_or(source.len(), |after| hit + after);
        spellings.insert(String::from_utf8_lossy(&source[start..end]).into_owned());
        at = end;
    }
    spellings
}

/// What a method's head declares.
struct Method {
    selector: String,
    returns: String,
    parameters: Vec<String>,
    of_class: bool,
}

impl Method {
    fn of(node: Node<'_>, source: &[u8]) -> Self {
        let mut method = Self {
            selector: String::new(),
            returns: "id".to_owned(),
            parameters: Vec::new(),
            of_class: false,
        };
        let mut first: Option<Node<'_>> = None;
        let mut keyword: Option<Node<'_>> = None;
        for child in child_nodes(node) {
            match child.kind() {
                "+" => method.of_class = true,
                "method_type" if first.is_none() => method.returns = type_text(child, source),
                "identifier" => {
                    first.get_or_insert(child);
                    keyword = Some(child);
                }
                "method_parameter" => {
                    let keyword = keyword.take().map(|keyword| text(keyword, source));
                    method
                        .selector
                        .push_str(keyword.as_deref().unwrap_or_default());
                    method.selector.push(':');
                    method.parameters.push(parameter(child, source));
                }
                "..." => method.parameters.push("...".to_owned()),
                _ => {}
            }
        }
        if method.parameters.is_empty()
            && let Some(first) = first
        {
            method.selector = text(first, source);
        }
        method
    }
}

/// A method's parameter as C++ declares one: its type, `id` where it writes none, and its name.
fn parameter(node: Node<'_>, source: &[u8]) -> String {
    let written = child_nodes(node)
        .find(|child| child.kind() == "method_type")
        .map_or_else(|| "id".to_owned(), |type_| type_text(type_, source));
    let name = child_nodes(node)
        .rfind(|child| child.kind() == "identifier")
        .map(|name| text(name, source))
        .unwrap_or_default();
    format!("{written} {name}")
}

/// The type a method's `(type)` writes, without the parentheses, as [`cpp_type`] writes it.
fn type_text(node: Node<'_>, source: &[u8]) -> String {
    let mut named = named_child_nodes(node);
    let Some(first) = named.next() else {
        return "id".to_owned();
    };
    let last = named.last().unwrap_or(first);
    cpp_type(&String::from_utf8_lossy(
        &source[first.start_byte()..last.end_byte()],
    ))
}

/// A type as `written`, on one line, without the qualifiers C++ has no word for, and with a block's `^` read as a
/// pointer; `id` where nothing is left.
fn cpp_type(written: &str) -> String {
    let mut kept = String::with_capacity(written.len());
    let mut rest = written;
    while !rest.is_empty() {
        let end = rest
            .find(|ch: char| is_name_byte(ch) != rest.starts_with(is_name_byte))
            .unwrap_or(rest.len());
        let piece = &rest[..end];
        if !OBJC_QUALIFIERS.contains(&piece) {
            kept.extend(piece.chars().map(|ch| match ch {
                '^' => '*',
                '\n' | '\r' => ' ',
                other => other,
            }));
        }
        rest = &rest[end..];
    }
    let kept = kept.trim();
    if kept.is_empty() {
        "id".to_owned()
    } else {
        kept.to_owned()
    }
}

/// The name of a class, a category's or a protocol: the first identifier the head writes.
fn class_name(node: Node<'_>, source: &[u8]) -> Option<String> {
    child_nodes(node)
        .find(|child| child.kind() == "identifier")
        .map(|name| text(name, source))
}

/// The protocols a class or a protocol adopts, `<Drawable, Sized>`.
fn adopted(node: Node<'_>, source: &[u8]) -> Vec<String> {
    child_nodes(node)
        .filter(|list| {
            matches!(
                list.kind(),
                "protocol_reference_list" | "parameterized_arguments"
            )
        })
        .flat_map(named_child_nodes)
        .map(|name| text(name, source))
        .filter(|written| {
            written
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
        .collect()
}

/// Where the head of a class's interface, implementation or protocol ends: past its name, its superclass, its
/// category and the protocols it adopts.
fn head_end(node: Node<'_>) -> usize {
    child_nodes(node)
        .take_while(|child| {
            matches!(
                child.kind(),
                "@interface"
                    | "@implementation"
                    | "@protocol"
                    | "identifier"
                    | ":"
                    | "("
                    | ")"
                    | "protocol_reference_list"
                    | "parameterized_arguments"
            )
        })
        .last()
        .map_or_else(|| node.start_byte(), |last| last.end_byte())
}

/// What C++ writes for an Objective-C keyword outside a declaration: the exception statements' own words, a
/// `@synchronized` block as the `if` that keeps its operand a read, and nothing for the rest.
fn at_keyword(keyword: &str) -> &'static str {
    match keyword {
        "@try" => "try",
        "@catch" => "catch",
        "@finally" => "catch (...)",
        "@throw" => "throw",
        "@synchronized" => "if",
        _ => "",
    }
}

const fn is_cpp_qualifier(written: &[u8]) -> bool {
    matches!(
        written,
        b"const"
            | b"volatile"
            | b"restrict"
            | b"__restrict"
            | b"__restrict__"
            | b"_Atomic"
            | b"constexpr"
    )
}

/// The words Objective-C qualifies a type with, which C++ would read as a type of their own.
const OBJC_QUALIFIERS: [&str; 24] = [
    "nullable",
    "nonnull",
    "null_unspecified",
    "null_resettable",
    "_Nullable",
    "_Nonnull",
    "_Null_unspecified",
    "__nullable",
    "__nonnull",
    "__kindof",
    "__weak",
    "__strong",
    "__autoreleasing",
    "__unsafe_unretained",
    "__block",
    "__bridge",
    "__bridge_transfer",
    "__bridge_retained",
    "oneway",
    "in",
    "out",
    "inout",
    "bycopy",
    "byref",
];

fn is_cpp_keyword(name: &str) -> bool {
    CPP_KEYWORDS.binary_search(&name).is_ok()
}

/// The keywords of C++, sorted, which no name the walk reads can spell.
const CPP_KEYWORDS: [&str; 92] = [
    "alignas",
    "alignof",
    "and",
    "and_eq",
    "asm",
    "auto",
    "bitand",
    "bitor",
    "bool",
    "break",
    "case",
    "catch",
    "char",
    "char16_t",
    "char32_t",
    "char8_t",
    "class",
    "co_await",
    "co_return",
    "co_yield",
    "compl",
    "concept",
    "const",
    "const_cast",
    "consteval",
    "constexpr",
    "constinit",
    "continue",
    "decltype",
    "default",
    "delete",
    "do",
    "double",
    "dynamic_cast",
    "else",
    "enum",
    "explicit",
    "export",
    "extern",
    "false",
    "float",
    "for",
    "friend",
    "goto",
    "if",
    "inline",
    "int",
    "long",
    "mutable",
    "namespace",
    "new",
    "noexcept",
    "not",
    "not_eq",
    "nullptr",
    "operator",
    "or",
    "or_eq",
    "private",
    "protected",
    "public",
    "register",
    "reinterpret_cast",
    "requires",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "static_assert",
    "static_cast",
    "struct",
    "switch",
    "template",
    "this",
    "thread_local",
    "throw",
    "true",
    "try",
    "typedef",
    "typeid",
    "typename",
    "union",
    "unsigned",
    "using",
    "virtual",
    "void",
    "volatile",
    "wchar_t",
    "while",
    "xor",
    "xor_eq",
];

const fn is_name_byte(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

/// What the copy writes for a selector's colon.
const ENCODED_COLON: &str = "_0_";

#[cfg(test)]
mod tests {
    use std::assert_matches;

    use kartta_lang::{Language, Receiver, Symbol};

    use super::*;

    fn symbol<'r>(raw: &'r RawExtraction, qualified_name: &str, line: u32) -> &'r Symbol {
        raw.symbols
            .iter()
            .find(|symbol| symbol.qualified_name == qualified_name && symbol.line == line)
            .unwrap_or_else(|| panic!("no {qualified_name} at {line} in {:#?}", raw.symbols))
    }

    fn outline(raw: &RawExtraction) -> Vec<(String, u32, SymbolKind)> {
        let mut outline: Vec<(String, u32, SymbolKind)> = (raw.symbols.iter())
            .map(|symbol| (symbol.qualified_name.clone(), symbol.line, symbol.kind))
            .collect();
        outline.sort_by_key(|entry| entry.1);
        outline
    }

    const WIDGET: &[u8] = b"#import <Foundation/Foundation.h>

@protocol Drawable <NSObject>
- (void)draw;
@optional
+ (int)count;
@end

@interface Widget : NSObject <Drawable> {
  int _x;
}
@property (nonatomic, nullable) NSString *title;
- (instancetype)initWithFrame:(CGRect)frame
                        style:(int)style;
+ (Widget *)make;
@end

@interface Widget (Extras)
- (void)extra;
@end

@implementation Widget
@synthesize title = _title;
- (instancetype)initWithFrame:(CGRect)frame
                        style:(int)style {
  return self;
}
- (void)draw {}
+ (Widget *)make { return 0; }
- (void)hidden:(int)a :(int)b {}
@end
";

    #[test]
    fn a_class_its_protocol_and_its_category_keep_their_methods_named_by_selector() {
        let raw = extract(WIDGET);

        assert_eq!(
            outline(&raw),
            [
                ("Drawable".to_owned(), 3, SymbolKind::Interface),
                ("Drawable::draw".to_owned(), 4, SymbolKind::Method),
                ("Drawable::count".to_owned(), 6, SymbolKind::Method),
                ("Widget".to_owned(), 9, SymbolKind::Class),
                ("Widget::_x".to_owned(), 10, SymbolKind::Field),
                ("Widget::title".to_owned(), 12, SymbolKind::Field),
                ("Widget::title".to_owned(), 12, SymbolKind::Method),
                ("Widget::setTitle:".to_owned(), 12, SymbolKind::Method),
                ("Widget::extra".to_owned(), 19, SymbolKind::Method),
                (
                    "Widget::initWithFrame:style:".to_owned(),
                    24,
                    SymbolKind::Method
                ),
                ("Widget::draw".to_owned(), 28, SymbolKind::Method),
                ("Widget::make".to_owned(), 29, SymbolKind::Method),
                ("Widget::hidden::".to_owned(), 30, SymbolKind::Method),
            ]
        );
        assert_eq!(symbol(&raw, "Widget", 9).parents, ["NSObject", "Drawable"]);
        assert_eq!(symbol(&raw, "Drawable", 3).parents, ["NSObject"]);
    }

    #[test]
    fn a_typedef_of_a_block_or_a_function_pointer_is_an_alias() {
        let raw = extract(
            b"typedef void (^Done)(NSError *error);\ntypedef NSString *(^Name)(int);\n\
              typedef void (*Hook)(int);\n@interface Task : NSObject\n- (void)run:(Done)done;\n@end\n",
        );

        assert_eq!(
            outline(&raw),
            [
                ("Done".to_owned(), 1, SymbolKind::TypeAlias),
                ("Name".to_owned(), 2, SymbolKind::TypeAlias),
                ("Hook".to_owned(), 3, SymbolKind::TypeAlias),
                ("Task".to_owned(), 4, SymbolKind::Class),
                ("Task::run:".to_owned(), 5, SymbolKind::Method),
            ]
        );
    }

    #[test]
    fn a_method_keeps_its_head_as_the_file_writes_it_and_folds_the_declaration_its_class_makes() {
        let raw = extract(WIDGET);

        let init = symbol(&raw, "Widget::initWithFrame:style:", 24);
        assert_eq!(init.name, "initWithFrame:style:");
        assert_eq!(init.owner.as_deref(), Some("Widget"));
        assert_eq!(
            init.signature.as_deref(),
            Some(
                "- (instancetype)initWithFrame:(CGRect)frame\n                        style:(int)style"
            )
        );
        assert_eq!(
            symbol(&raw, "Widget::make", 29).signature.as_deref(),
            Some("+ (Widget *)make")
        );
        let folded: Vec<u32> = raw
            .folded_declarations
            .iter()
            .map(|folded| folded.line)
            .collect();
        assert_eq!(folded, [13, 15]);
        let keys: Vec<&str> = raw
            .callables
            .iter()
            .map(|callable| callable.key.as_str())
            .collect();
        assert!(
            keys.contains(&"Widget::initWithFrame:style:(CGRect,int)"),
            "{keys:?}"
        );
    }

    #[test]
    fn a_property_declares_the_accessors_its_class_does_not_declare() {
        let raw = extract(
            b"@interface Widget : NSObject
@property (nonatomic, readonly) int count;
@property (nonatomic, getter=isHidden, setter=hide:) BOOL hidden;
@property (class) Widget *shared;
@property (copy) void (^handler)(int code);
@property int x, y;
- (int)y;
@end

@interface Widget ()
@property (nonatomic) NSString *secret;
@end
",
        );

        assert_eq!(
            outline(&raw),
            [
                ("Widget".to_owned(), 1, SymbolKind::Class),
                ("Widget::count".to_owned(), 2, SymbolKind::Field),
                ("Widget::count".to_owned(), 2, SymbolKind::Method),
                ("Widget::hidden".to_owned(), 3, SymbolKind::Field),
                ("Widget::isHidden".to_owned(), 3, SymbolKind::Method),
                ("Widget::hide:".to_owned(), 3, SymbolKind::Method),
                ("Widget::shared".to_owned(), 4, SymbolKind::Field),
                ("Widget::shared".to_owned(), 4, SymbolKind::Method),
                ("Widget::setShared:".to_owned(), 4, SymbolKind::Method),
                ("Widget::handler".to_owned(), 5, SymbolKind::Field),
                ("Widget::handler".to_owned(), 5, SymbolKind::Method),
                ("Widget::setHandler:".to_owned(), 5, SymbolKind::Method),
                ("Widget::x".to_owned(), 6, SymbolKind::Field),
                ("Widget::y".to_owned(), 6, SymbolKind::Field),
                ("Widget::x".to_owned(), 6, SymbolKind::Method),
                ("Widget::setX:".to_owned(), 6, SymbolKind::Method),
                ("Widget::setY:".to_owned(), 6, SymbolKind::Method),
                ("Widget::y".to_owned(), 7, SymbolKind::Method),
                ("Widget::secret".to_owned(), 11, SymbolKind::Method),
                ("Widget::setSecret:".to_owned(), 11, SymbolKind::Method),
            ]
        );
        let keys: Vec<&str> = (raw.callables.iter())
            .map(|callable| callable.key.as_str())
            .collect();
        assert_eq!(
            keys,
            [
                "Widget::count()",
                "Widget::isHidden()",
                "Widget::hide:(BOOL)",
                "Widget::shared()",
                "Widget::setShared:(Widget *)",
                "Widget::x()",
                "Widget::setX:(int)",
                "Widget::setY:(int)",
                "Widget::y()",
                "Widget::secret()",
                "Widget::setSecret:(NSString *)"
            ]
        );
        assert_eq!(
            symbol(&raw, "Widget::setSecret:", 11).signature.as_deref(),
            Some("@property (nonatomic) NSString *secret")
        );
        let count: Vec<(SymbolKind, Option<&str>)> = (raw.symbols.iter())
            .filter(|symbol| symbol.qualified_name == "Widget::count")
            .map(|symbol| (symbol.kind, symbol.signature.as_deref()))
            .collect();
        assert_eq!(
            count,
            [
                (SymbolKind::Field, Some("int count")),
                (
                    SymbolKind::Method,
                    Some("@property (nonatomic, readonly) int count")
                )
            ]
        );
    }

    #[test]
    fn a_dot_on_this_or_on_a_pointer_calls_an_accessor_in_an_objective_c_copy_alone() {
        const SOURCE: &[u8] = b"struct Shade { float f(); };
struct Light {
  float r;
  Shade s;
  float level() { return this.r + this.s.f(); }
};
float shade(Light *light) { return light.r; }
";
        let calls = |raw: RawExtraction| -> Vec<(String, Option<String>)> {
            (raw.calls.into_iter())
                .map(|call| (call.callee, call.receiver))
                .collect()
        };
        let call = |callee: &str, receiver: &str| (callee.to_owned(), Some(receiver.to_owned()));

        assert_eq!(calls(crate::extract(SOURCE, false)), [call("f", "")]);
        assert_eq!(
            calls(crate::extract(SOURCE, true)),
            [
                call("r", "Light"),
                call("f", ".s"),
                call("s", "Light"),
                call("r", "Light")
            ]
        );
    }

    #[test]
    fn dot_syntax_on_self_or_on_a_pointer_sends_the_getter_to_read_and_the_setter_to_write() {
        let raw = extract(
            b"@implementation Widget
- (void)draw {
  self.title = self.name;
  self.count += 1;
  Widget *other = nil;
  int n = other.count;
  other.title = 0;
  CGRect frame;
  frame.size = other.frame.size;
  dispatch_async(queue, ^{ self.done = YES; });
  [other draw];
  [self.layer display];
}
@end
",
        );

        assert_eq!(
            calls(&raw),
            [
                ("Widget::draw -> setTitle:".to_owned(), Some("Widget"), 3),
                ("Widget::draw -> name".to_owned(), Some("Widget"), 3),
                ("Widget::draw -> count".to_owned(), Some("Widget"), 4),
                ("Widget::draw -> setCount:".to_owned(), Some("Widget"), 4),
                ("Widget::draw -> count".to_owned(), Some("Widget"), 6),
                ("Widget::draw -> setTitle:".to_owned(), Some("Widget"), 7),
                ("Widget::draw -> frame".to_owned(), Some("Widget"), 9),
                ("Widget::draw -> dispatch_async".to_owned(), None, 10),
                ("Widget::draw -> setDone:".to_owned(), Some("Widget"), 10),
                ("Widget::draw -> draw".to_owned(), Some("Widget"), 11),
                ("Widget::draw -> display".to_owned(), Some("->layer"), 12),
                ("Widget::draw -> layer".to_owned(), Some("Widget"), 12),
            ]
        );
        let marked: Vec<bool> = raw.calls.iter().map(|call| call.sends_a_message).collect();
        assert_eq!(
            marked,
            [
                true, true, true, true, true, true, true, false, true, true, true, true
            ]
        );
        let reads: Vec<(&str, u32)> = (raw.uses.iter())
            .filter(|used| matches!(used.name.as_str(), "title" | "count" | "size"))
            .map(|used| (used.name.as_str(), used.line))
            .collect();
        assert_eq!(
            reads,
            [
                ("title", 3),
                ("count", 4),
                ("count", 6),
                ("title", 7),
                ("size", 9),
                ("size", 9)
            ]
        );
    }

    #[test]
    fn a_selector_spelled_as_a_keyword_of_cpp_keeps_its_name() {
        let raw = extract(b"@interface Box : NSObject\n+ (id)new;\n- (id)class;\n- (void)delete:(id)item;\n@end\n");

        assert_eq!(
            outline(&raw),
            [
                ("Box".to_owned(), 1, SymbolKind::Class),
                ("Box::new".to_owned(), 2, SymbolKind::Method),
                ("Box::class".to_owned(), 3, SymbolKind::Method),
                ("Box::delete:".to_owned(), 4, SymbolKind::Method),
            ]
        );
    }

    #[test]
    fn the_cpp_of_an_objective_cpp_file_reads_as_cpp() {
        let raw = extract(
            b"namespace gfx {
class Device {
public:
  void present();
};
}
void gfx::Device::present() {
  for (id item in items()) {
    flush(item);
  }
  @autoreleasepool {
    [layer display];
  }
}
int objcTwice(int x) { return x * 2; }
",
        );

        assert_eq!(
            outline(&raw),
            [
                ("gfx::Device".to_owned(), 2, SymbolKind::Class),
                ("Device::present".to_owned(), 7, SymbolKind::Method),
                ("objcTwice".to_owned(), 15, SymbolKind::Function),
            ]
        );
        assert_eq!(symbol(&raw, "Device::present", 7).end_line, 14);
    }

    #[test]
    fn an_import_records_the_file_it_names_as_an_include_does() {
        let raw = extract(
            b"#import <Foundation/Foundation.h>\n#import \"Widget.h\"\n@import UIKit;\n#include \"c.h\"\n",
        );

        let includes: Vec<(&str, u32, u32)> = (raw.directives.iter())
            .map(|directive| (directive.spec.as_str(), directive.form, directive.line))
            .collect();
        assert_eq!(
            includes,
            [
                ("Foundation/Foundation.h", crate::BRACKET_INCLUDE, 1),
                ("Widget.h", crate::QUOTED_INCLUDE, 2),
                ("c.h", crate::QUOTED_INCLUDE, 4)
            ]
        );
    }

    fn calls(raw: &RawExtraction) -> Vec<(String, Option<&str>, u32)> {
        (raw.calls.iter())
            .map(|call| {
                let caller = raw.symbols.get(call.site_of.0 as usize);
                (
                    format!(
                        "{} -> {}",
                        caller.map_or("", |caller| caller.qualified_name.as_str()),
                        call.callee
                    ),
                    call.receiver.as_deref(),
                    call.line,
                )
            })
            .collect()
    }

    #[test]
    fn a_send_in_a_chain_takes_the_line_of_its_selector() {
        let raw = extract(
            b"void multi(void)
{
  [[make()
      stage]
      load:first()
      into:second()];
}
",
        );

        assert_eq!(
            calls(&raw),
            [
                ("multi -> load:into:".to_owned(), Some(""), 5),
                ("multi -> stage".to_owned(), Some(""), 4),
                ("multi -> make".to_owned(), None, 3),
                ("multi -> first".to_owned(), None, 5),
                ("multi -> second".to_owned(), None, 6),
            ]
        );
    }

    #[test]
    fn a_conditional_whose_branches_each_open_with_else_keeps_the_methods_around_it() {
        let raw = extract(
            b"@interface W
- (void)a;
- (void)later;
- (void)ping;
@end

@implementation W
- (void)a {
  if (x) {
    [self ping];
  }
#ifdef A
  else if (y) {
#else
  else {
#endif
    [self ping];
  }
}
- (void)later {
  [self ping];
}
- (void)ping {
}
@end
",
        );

        assert_eq!(
            calls(&raw),
            [
                ("W::a -> ping".to_owned(), Some("W"), 10),
                ("W::a -> ping".to_owned(), Some("W"), 17),
                ("W::later -> ping".to_owned(), Some("W"), 21),
            ]
        );
    }

    #[test]
    fn a_condition_each_branch_writes_keeps_the_methods_around_it() {
        let raw = extract(
            b"@implementation View
- (void)handle:(int)type {
#if NEW_SDK
  if (type == 1)
#else
  if (type == 2)
#endif
  {
    [self ping];
  }
#if NEW_SDK
  else if (type == 3)
#else
  else if (type == 4)
#endif
  {
    [self ping];
  }
}
- (void)later {
  [self ping];
}
@end
",
        );

        assert_eq!(
            calls(&raw),
            [
                ("View::handle: -> ping".to_owned(), Some("View"), 9),
                ("View::handle: -> ping".to_owned(), Some("View"), 17),
                ("View::later -> ping".to_owned(), Some("View"), 21),
            ]
        );
    }

    #[test]
    fn a_class_below_a_macro_alone_on_its_line_keeps_its_members() {
        let header = extract(
            b"NS_ASSUME_NONNULL_BEGIN

@interface W : NSObject
@property (nonatomic) int size;
- (void)go;
@end

NS_ASSUME_NONNULL_END
",
        );
        let protocol = extract(
            b"FOO_BEGIN

@protocol P
- (void)ping;
@end
",
        );
        let implementation = extract(
            b"NS_ASSUME_NONNULL_BEGIN

@implementation W
- (void)go {
  [self go];
}
@end
",
        );

        assert_eq!(
            outline(&header),
            [
                ("W".to_owned(), 3, SymbolKind::Class),
                ("W::size".to_owned(), 4, SymbolKind::Field),
                ("W::size".to_owned(), 4, SymbolKind::Method),
                ("W::setSize:".to_owned(), 4, SymbolKind::Method),
                ("W::go".to_owned(), 5, SymbolKind::Method),
            ]
        );
        assert_eq!(
            outline(&protocol),
            [
                ("P".to_owned(), 3, SymbolKind::Interface),
                ("P::ping".to_owned(), 4, SymbolKind::Method),
            ]
        );
        assert_eq!(
            calls(&implementation),
            [("W::go -> go".to_owned(), Some("W"), 5)]
        );
    }

    #[test]
    fn a_macro_above_the_block_it_opens_keeps_the_sends_after_it_in_the_method() {
        let raw = extract(
            b"@implementation W
- (void)load {
  MY_TRY
  {
    [self open];
  }
  MY_CATCH(...) {}
  [self close];
}
@end
",
        );

        assert_eq!(
            calls(&raw),
            [
                ("W::load -> open".to_owned(), Some("W"), 5),
                ("W::load -> close".to_owned(), Some("W"), 8),
            ]
        );
    }

    const SENDS: &[u8] = b"@interface Widget : NSObject
- (void)drawIn:(int)rect;
@property (nonatomic) int title;
@end

@implementation Widget
- (void)drawIn:(int)rect {
  [self drawIn:rect];
  [super drawIn:helper(rect)];
  [Widget make];
  [[Widget alloc] initWithFrame:rect
                          style:1];
  Widget *other = nil;
  [other drawIn:self.title];
  dispatch_async(queue, ^{ [self finish]; });
  NSArray *items = @[@(count()), @{@\"key\": value()}];
}
@end

void draw(Widget *widget) {
  [widget drawIn:3];
}

@implementation Gadget
- (void)draw {
  [super draw];
}
@end
";

    #[test]
    fn a_message_send_calls_its_selector_on_the_class_its_receiver_names() {
        let raw = extract(SENDS);

        assert_eq!(
            calls(&raw),
            [
                ("Widget::drawIn: -> drawIn:".to_owned(), Some("Widget"), 8),
                ("Widget::drawIn: -> NSObject::drawIn:".to_owned(), None, 9),
                ("Widget::drawIn: -> helper".to_owned(), None, 9),
                ("Widget::drawIn: -> Widget::make".to_owned(), None, 10),
                (
                    "Widget::drawIn: -> Widget::initWithFrame:style:".to_owned(),
                    None,
                    11
                ),
                ("Widget::drawIn: -> drawIn:".to_owned(), Some("Widget"), 14),
                ("Widget::drawIn: -> title".to_owned(), Some("Widget"), 14),
                ("Widget::drawIn: -> dispatch_async".to_owned(), None, 15),
                ("Widget::drawIn: -> finish".to_owned(), Some("Widget"), 15),
                ("Widget::drawIn: -> count".to_owned(), None, 16),
                ("Widget::drawIn: -> value".to_owned(), None, 16),
                ("draw -> drawIn:".to_owned(), Some("Widget"), 21),
                ("Gadget::draw -> super::draw".to_owned(), None, 26),
            ]
        );
    }

    #[test]
    fn every_send_is_marked_and_a_call_of_c_inside_one_is_not() {
        let raw = extract(SENDS);

        let sends: Vec<(&str, bool)> = (raw.calls.iter())
            .map(|call| (call.callee.as_str(), call.sends_a_message))
            .collect();
        assert_eq!(
            sends,
            [
                ("drawIn:", true),
                ("NSObject::drawIn:", true),
                ("helper", false),
                ("Widget::make", true),
                ("Widget::initWithFrame:style:", true),
                ("drawIn:", true),
                ("title", true),
                ("dispatch_async", false),
                ("finish", true),
                ("count", false),
                ("value", false),
                ("drawIn:", true),
                ("super::draw", true),
            ]
        );
    }

    #[test]
    fn a_call_of_cpp_beside_a_send_of_its_name_is_no_send() {
        let raw = extract(
            b"@implementation Widget\n- (void)draw {\n  [value foo]; foo(); other->foo();\n}\n@end\n",
        );

        let sends: Vec<(&str, Option<&str>, bool)> = (raw.calls.iter())
            .map(|call| {
                (
                    call.callee.as_str(),
                    call.receiver.as_deref(),
                    call.sends_a_message,
                )
            })
            .collect();
        assert_eq!(
            sends,
            [
                ("foo", Some("->value"), true),
                ("foo", None, false),
                ("foo", Some("->other"), false)
            ]
        );
    }

    #[test]
    fn the_class_self_gives_reads_as_self() {
        let raw = extract(
            b"@implementation Widget\n+ (id)make {\n  [[self class] reset];\n  [self.class reset];\n\
              __weak __typeof__(self) weakSelf = self;\n  [weakSelf reset];\n  [[_Gadget alloc] init];\n\
              return [[self alloc] init];\n}\n@end\n",
        );

        assert_eq!(
            calls(&raw),
            [
                ("Widget::make -> reset".to_owned(), Some("Widget"), 3),
                ("Widget::make -> reset".to_owned(), Some("Widget"), 4),
                ("Widget::make -> reset".to_owned(), Some("Widget"), 6),
                ("Widget::make -> _Gadget::init".to_owned(), None, 7),
                ("Widget::make -> init".to_owned(), Some("Widget"), 8),
            ]
        );
        let sends: Vec<bool> = raw.calls.iter().map(|call| call.sends_a_message).collect();
        assert_eq!(sends, [true; 5]);
    }

    #[test]
    fn a_property_read_through_self_is_a_use_of_the_method_s_class() {
        let raw = extract(SENDS);

        let title = raw.uses.iter().find(|used| used.name == "title");
        assert_matches!(title, Some(used) if used.receiver == Receiver::Own && used.line == 14);
    }

    #[test]
    fn a_name_the_file_writes_keeps_its_spelling_beside_a_selector_encoded_like_it() {
        let raw = extract(
            b"@interface Box : NSObject\n- (void)foo:(int)a;\n- (void)foo_0_bar:(int)a;\n\
              - (void)foo:(int)a bar_0_:(int)b;\n@end\nint foo_0_(int a) { return a; }\n",
        );

        assert_eq!(
            outline(&raw),
            [
                ("Box".to_owned(), 1, SymbolKind::Class),
                ("Box::foo:".to_owned(), 2, SymbolKind::Method),
                ("Box::foo_0_bar:".to_owned(), 3, SymbolKind::Method),
                ("Box::foo:bar_0_:".to_owned(), 4, SymbolKind::Method),
                ("foo_0_".to_owned(), 6, SymbolKind::Function),
            ]
        );
    }

    #[test]
    fn a_file_that_opens_a_class_interface_or_a_protocol_on_a_line_declares_objective_c() {
        assert!(declares_a_class(
            b"#import <Foundation/Foundation.h>\n@interface Widget : NSObject\n@end\n"
        ));
        assert!(declares_a_class(b"\t @protocol Drawing\n@end\n"));
        assert!(!declares_a_class(
            b"/**\n * @interface Widget\n */\nint draw(void);\n"
        ));
        assert!(!declares_a_class(b"int draw(void); // @protocol\n"));
        assert!(!declares_a_class(b"@interfaces\nint draw(void);\n"));
    }

    #[test]
    fn a_matlab_script_yields_nothing() {
        let raw =
            extract(b"% out = diagnose(a)\nfunction out = diagnose(a)\n  printf('%d', a);\nend\n");
        let bare = extract(b"\nfunction out = diagnose(a)\n  printf('%d', a);\nend\n");

        assert_eq!(raw, RawExtraction::default());
        assert_eq!(bare, RawExtraction::default());
    }

    #[test]
    fn a_matlab_script_alone_is_left_unread_and_says_why() {
        let objc = crate::ObjC::new();

        for script in ["% diagnose\n", "\nfunction out = diagnose(a)\nend\n"] {
            assert_eq!(
                objc.leaves_unread(script.as_bytes()),
                Some("it opens as a MATLAB or Octave script does, not as Objective-C")
            );
        }
        for source in ["", "int functional;\n", "@interface Widget\n@end\n"] {
            assert_eq!(objc.leaves_unread(source.as_bytes()), None, "{source}");
        }
    }

    #[test]
    fn the_keywords_of_cpp_are_sorted_for_their_search() {
        assert!(CPP_KEYWORDS.is_sorted());
    }
}
