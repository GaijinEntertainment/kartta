//! A `.proto` file read statement by statement, as protoc's parser reads it (`compiler/parser.cc`), into the
//! definitions it declares.

use kartta_lang::{Banner, RawDirective, RawExtraction, Symbol, SymbolFlags, SymbolId, SymbolKind};

use crate::lex::{Kind, Token, tokens};
use crate::walk::uses::Reference;

mod uses;

/// `import "a/b.proto";`, its specifier the path.
const IMPORT: u32 = 0;

// constraint: protoc rejects a file past 31 nested messages, its groups among them (`descriptor.h`,
// `MaxMessageDeclarationNestingDepth`, checked at `parser.cc:840` and `descriptor.cc:6077`), so a body deeper than this
// holds nothing a valid file declares, and the walk steps over it as a block
const MAX_NESTED_BODIES: usize = 31;

const BANNER: Banner = Banner::new().with_lines(&["//"]).with_block("/*", "*/");

pub(crate) fn raw_walk(source: &[u8]) -> RawExtraction {
    let tokens = tokens(source);
    let package = package(source, &tokens);
    let mut walk = Walk {
        source,
        tokens,
        at: 0,
        flags: SymbolFlags::empty().with_generated(BANNER.opens(source)),
        visibility: Visibility::ExportAll,
        raw: RawExtraction::default(),
        references: Vec::new(),
        nested_bodies: 0,
    };
    let file = Scope {
        qualified: package.clone().unwrap_or_default(),
        owner: None,
        exported: true,
        nested: false,
    };
    while walk.peek().is_some() {
        walk.file_statement(&file);
    }
    uses::record(&mut walk.raw, walk.references, &file.qualified);
    walk.raw.package = package;
    walk.raw
}

// constraint: a top-level definition's full name takes the file's package wherever the package statement stands
// (`descriptor.cc`, `DescriptorBuilder::BuildMessage`), so it is read before the definitions are
fn package(source: &[u8], tokens: &[Token]) -> Option<String> {
    let mut depth = 0_usize;
    for (at, token) in tokens.iter().enumerate() {
        match token.kind {
            Kind::Symbol(b'{') => depth += 1,
            Kind::Symbol(b'}') => depth = depth.saturating_sub(1),
            Kind::Ident if depth == 0 && text(source, token) == "package" => {
                return Some(full_ident(source, &tokens[at + 1..]).0);
            }
            _ => {}
        }
    }
    None
}

/// The name `tokens` start with, `a.b.c` or `.a.b`, its dots and identifiers joined, and how many tokens it spans.
fn full_ident(source: &[u8], tokens: &[Token]) -> (String, usize) {
    let mut name = String::new();
    let mut taken = 0;
    for token in tokens {
        let piece = match token.kind {
            Kind::Ident if name.is_empty() || name.ends_with('.') => text(source, token),
            Kind::Symbol(b'.') if !name.ends_with('.') => ".",
            _ => break,
        };
        name.push_str(piece);
        taken += 1;
    }
    (name, taken)
}

/// The text of a string literal without its quotes, its simple escapes read: `\\\\`, `\\"`, `\\'` and the letters of
/// control characters. Any other escape is kept as written.
fn unquoted(literal: &[u8]) -> String {
    let inner = literal
        .get(1..literal.len().saturating_sub(1))
        .unwrap_or_default();
    let text = String::from_utf8_lossy(inner);
    if !text.contains('\\') {
        return text.into_owned();
    }
    let mut read = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(next) = chars.next() {
        if next != '\\' {
            read.push(next);
            continue;
        }
        match chars.next() {
            Some(escaped @ ('\\' | '"' | '\'')) => read.push(escaped),
            Some('n') => read.push('\n'),
            Some('t') => read.push('\t'),
            Some('r') => read.push('\r'),
            Some(other) => {
                read.push('\\');
                read.push(other);
            }
            None => read.push('\\'),
        }
    }
    read
}

fn text<'s>(source: &'s [u8], token: &Token) -> &'s str {
    std::str::from_utf8(&source[token.start..token.end]).unwrap_or_default()
}

/// Which definitions a file's messages and enums are exported from when they name no visibility, as
/// `features.default_symbol_visibility` defaults by edition (`descriptor.proto`, `VisibilityFeature`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Visibility {
    /// `EXPORT_ALL`, before edition 2024.
    ExportAll,
    /// `EXPORT_TOP_LEVEL`, edition 2024.
    ExportTopLevel,
    /// `STRICT`, edition 2026 on.
    Strict,
}

/// What a definition is declared in: the file, a message, an enum, a service or an extend.
struct Scope {
    /// The full name of what declares it, the package for the file.
    qualified: String,
    /// The simple name of the message, enum or service that declares it.
    owner: Option<String>,
    exported: bool,
    /// Whether it is declared inside a message.
    nested: bool,
}

impl Scope {
    fn qualify(&self, name: &str) -> String {
        if self.qualified.is_empty() {
            name.to_owned()
        } else {
            format!("{}.{name}", self.qualified)
        }
    }

    /// The scope of what `symbol`, a message or a service, declares.
    fn within(symbol: &Symbol) -> Self {
        Self {
            qualified: symbol.qualified_name.clone(),
            owner: Some(symbol.name.clone()),
            exported: symbol.exported,
            nested: true,
        }
    }
}

struct Walk<'s> {
    source: &'s [u8],
    tokens: Vec<Token>,
    at: usize,
    flags: SymbolFlags,
    visibility: Visibility,
    raw: RawExtraction,
    /// The types the file's fields, extends and RPCs name, read once every definition of the file is known.
    references: Vec<Reference>,
    /// How many message and group bodies the walk is inside.
    nested_bodies: usize,
}

impl<'s> Walk<'s> {
    fn file_statement(&mut self, file: &Scope) {
        match self.word() {
            Some("syntax" | "edition") => self.edition(),
            Some("import") => self.import(),
            Some("export" | "local" | "message" | "enum") => self.type_definition(file),
            Some("service") => self.service(file),
            Some("extend") => self.extend(file),
            // constraint: protoc skips a `}` no body opened at file scope (`Parser::Parse`), where in a body it ends
            // the body
            _ if self.symbol_at(self.at) == Some(b'}') => self.at += 1,
            _ => self.skip_statement(),
        }
    }

    fn edition(&mut self) {
        let edition = self.tokens[self.at..]
            .iter()
            .take(4)
            .find(|token| token.kind == Kind::Str)
            .map(|token| text(self.source, token).trim_matches(['"', '\'']))
            .and_then(|year| year.parse::<u32>().ok());
        self.visibility = match edition {
            Some(2026..) => Visibility::Strict,
            Some(2024..) => Visibility::ExportTopLevel,
            _ => Visibility::ExportAll,
        };
        self.skip_statement();
    }

    /// An import, whose adjacent strings join into one path (`Parser::ConsumeString`).
    fn import(&mut self) {
        let line = self.tokens[self.at].line;
        self.at += 1;
        if matches!(self.word(), Some("public" | "weak" | "option")) {
            self.at += 1;
        }
        let mut path = String::new();
        while let Some(token) = self.peek().filter(|token| token.kind == Kind::Str) {
            path.push_str(&unquoted(&self.source[token.start..token.end]));
            self.at += 1;
        }
        if !path.is_empty() {
            self.raw
                .directives
                .push(RawDirective::new(IMPORT, path, line));
        }
        self.skip_statement();
    }

    /// A message or an enum, after the `export` or `local` that may stand before it.
    fn type_definition(&mut self, scope: &Scope) {
        let start = self.at;
        let written = match self.word() {
            Some("export") => Some(true),
            Some("local") => Some(false),
            _ => None,
        };
        if written.is_some() {
            self.at += 1;
        }
        let exported = written.unwrap_or(match self.visibility {
            Visibility::ExportAll => true,
            Visibility::ExportTopLevel => !scope.nested,
            Visibility::Strict => false,
        });
        match self.word() {
            Some("message") => self.message(scope, start, exported),
            Some("enum") => self.enumeration(scope, start, exported),
            _ => self.skip_statement(),
        }
    }

    fn message(&mut self, scope: &Scope, start: usize, exported: bool) {
        self.at += 1;
        let Some(name) = self.ident() else {
            return self.skip_statement();
        };
        let id = self.define(scope, (name, SymbolKind::Struct), start);
        self.raw.symbols[id.0 as usize].exported = exported;
        let inside = Scope::within(&self.raw.symbols[id.0 as usize]);
        self.message_body(&inside);
        self.end(id);
    }

    fn message_body(&mut self, message: &Scope) {
        if self.nested_bodies == MAX_NESTED_BODIES || !self.eat(b'{') {
            return self.skip_statement();
        }
        self.nested_bodies += 1;
        while let Some(token) = self.peek() {
            if token.kind == Kind::Symbol(b'}') {
                self.at += 1;
                break;
            }
            self.message_statement(message);
        }
        self.nested_bodies -= 1;
    }

    fn message_statement(&mut self, message: &Scope) {
        match self.word() {
            Some("export" | "local" | "message" | "enum") => self.type_definition(message),
            Some("extend") => self.extend(message),
            Some("oneof") => self.oneof(message),
            Some("extensions" | "reserved" | "option") => self.skip_statement(),
            _ if self.starts_a_field() => self.field(message),
            _ => self.skip_statement(),
        }
    }

    fn oneof(&mut self, message: &Scope) {
        self.at += 1;
        if self.ident().is_none() || !self.eat(b'{') {
            return self.skip_statement();
        }
        while let Some(token) = self.peek() {
            if token.kind == Kind::Symbol(b'}') {
                self.at += 1;
                return;
            }
            if self.starts_a_field() && self.word() != Some("option") {
                self.field(message);
            } else {
                self.skip_statement();
            }
        }
    }

    // constraint: protoc reads the extended type from the scope of each extension (`descriptor.cc`,
    // `DescriptorBuilder::CrossLinkField`), so the first extension the block declares names it
    fn extend(&mut self, scope: &Scope) {
        self.at += 1;
        let Some(extended) = self.type_name().filter(|_| self.eat(b'{')) else {
            return self.skip_statement();
        };
        let first = self.raw.symbols.len();
        while let Some(token) = self.peek() {
            if token.kind == Kind::Symbol(b'}') {
                self.at += 1;
                break;
            }
            if self.starts_a_field() {
                self.field(scope);
            } else {
                self.skip_statement();
            }
        }
        if let Ok(first) = u32::try_from(first)
            && self.raw.symbols.len() > first as usize
        {
            self.refer(SymbolId(first), extended);
        }
    }

    /// A field, a map field or a group, with the label that may stand before it (`Parser::ParseMessageField`).
    fn field(&mut self, scope: &Scope) {
        let start = self.at;
        if matches!(self.word(), Some("required" | "optional" | "repeated")) {
            self.at += 1;
        }
        if self.word() == Some("group") {
            return self.group(scope, start);
        }
        let typed = if self.word() == Some("map") && self.symbol_at(self.at + 1) == Some(b'<') {
            self.at += 1;
            self.map_value()
        } else {
            self.type_name()
        };
        let Some((typed, name)) = typed.and_then(|typed| Some((typed, self.ident()?))) else {
            return self.skip_statement();
        };
        let id = self.define(scope, (name, SymbolKind::Field), start);
        self.refer(id, typed);
        self.skip_statement();
        self.end(id);
    }

    // constraint: a group declares a message of its name and a field of that name in lower case, both of the
    // group's lines (`Parser::ParseMessageFieldNoLabel`)
    fn group(&mut self, scope: &Scope, start: usize) {
        self.at += 1;
        let line = self.peek().map(|token| token.line);
        let Some((name, line)) = self.ident().zip(line) else {
            return self.skip_statement();
        };
        let field = name.to_ascii_lowercase();
        let field = self.define(scope, (&field, SymbolKind::Field), start);
        let message = self.define(scope, (name, SymbolKind::Struct), start);
        self.refer(field, (name.to_owned(), line));
        while self
            .peek()
            .is_some_and(|token| !matches!(token.kind, Kind::Symbol(b'{' | b';' | b'}')))
        {
            self.at += 1;
        }
        let inside = Scope::within(&self.raw.symbols[message.0 as usize]);
        self.message_body(&inside);
        self.end(field);
        self.end(message);
    }

    fn enumeration(&mut self, scope: &Scope, start: usize, exported: bool) {
        self.at += 1;
        let Some(name) = self.ident() else {
            return self.skip_statement();
        };
        let id = self.define(scope, (name, SymbolKind::Enum), start);
        self.raw.symbols[id.0 as usize].exported = exported;
        if !self.eat(b'{') {
            return self.skip_statement();
        }
        // constraint: an enum value is a sibling of its enum, not a child of it (`descriptor.cc`, `AddSymbol`
        // of an enum value), so it takes the enum's scope and the enum as its owner alone
        let values = Scope {
            qualified: scope.qualified.clone(),
            owner: Some(name.to_owned()),
            exported,
            nested: true,
        };
        while let Some(token) = self.peek() {
            if token.kind == Kind::Symbol(b'}') {
                self.at += 1;
                break;
            }
            match self.word() {
                Some("option" | "reserved") | None => self.skip_statement(),
                Some(value) => {
                    let at = self.at;
                    let variant = self.define(&values, (value, SymbolKind::EnumVariant), at);
                    self.skip_statement();
                    self.end(variant);
                }
            }
        }
        self.end(id);
    }

    fn service(&mut self, scope: &Scope) {
        let start = self.at;
        self.at += 1;
        let Some(name) = self.ident() else {
            return self.skip_statement();
        };
        let id = self.define(scope, (name, SymbolKind::Interface), start);
        if !self.eat(b'{') {
            return self.skip_statement();
        }
        let inside = Scope::within(&self.raw.symbols[id.0 as usize]);
        while let Some(token) = self.peek() {
            if token.kind == Kind::Symbol(b'}') {
                self.at += 1;
                break;
            }
            match self.word() {
                Some("rpc") => self.rpc(&inside),
                _ => self.skip_statement(),
            }
        }
        self.end(id);
    }

    // constraint: an RPC runs when a client calls it over the wire, which no `.proto` file spells, so it is an
    // entry point
    fn rpc(&mut self, service: &Scope) {
        let start = self.at;
        self.at += 1;
        let Some(name) = self.ident() else {
            return self.skip_statement();
        };
        let id = self.define(service, (name, SymbolKind::Method), start);
        let symbol = &mut self.raw.symbols[id.0 as usize];
        symbol.flags = symbol.flags.with_entry(true);
        let input = self.rpc_type();
        let output = if input.is_some() && self.word() == Some("returns") {
            self.at += 1;
            self.rpc_type()
        } else {
            None
        };
        for typed in [input, output].into_iter().flatten() {
            self.refer(id, typed);
        }
        self.skip_statement();
        self.end(id);
    }

    /// Adds the definition whose declaration starts at the token `start`, exported as what declares it is, its
    /// signature the tokens from there up to its body, its options or its end.
    fn define(
        &mut self,
        scope: &Scope,
        (name, kind): (&str, SymbolKind),
        start: usize,
    ) -> SymbolId {
        let line = self.tokens[start].line;
        let mut symbol = Symbol::new(name, kind, line, line);
        symbol.qualified_name = scope.qualify(name);
        symbol.owner.clone_from(&scope.owner);
        symbol.exported = scope.exported;
        symbol.flags = self.flags;
        symbol.signature = Some(self.signature(start));
        self.raw.push_symbol(symbol)
    }

    /// The tokens from `start` up to the first `{`, `[`, `;` or `}`, as written, with one space where the source
    /// holds blanks or comments between two of them.
    fn signature(&self, start: usize) -> String {
        let mut signature = String::new();
        let mut previous: Option<&Token> = None;
        for token in &self.tokens[start..] {
            if matches!(token.kind, Kind::Symbol(b'{' | b'[' | b';' | b'}')) {
                break;
            }
            if previous.is_some_and(|previous| previous.end < token.start) {
                signature.push(' ');
            }
            signature.push_str(&String::from_utf8_lossy(
                &self.source[token.start..token.end],
            ));
            previous = Some(token);
        }
        signature
    }

    /// Sets the end line of `id` to the line of the last token the walk took.
    fn end(&mut self, id: SymbolId) {
        if let Some(last) = self.at.checked_sub(1).and_then(|at| self.tokens.get(at)) {
            let symbol = &mut self.raw.symbols[id.0 as usize];
            symbol.end_line = last.line.max(symbol.line);
        }
    }

    /// A type as a field, an extend or an RPC writes it, `.a.B.C`, and the line it is on.
    fn type_name(&mut self) -> Option<(String, u32)> {
        let line = self.peek()?.line;
        let (name, taken) = full_ident(self.source, &self.tokens[self.at..]);
        if name.is_empty() || name.ends_with('.') {
            return None;
        }
        self.at += taken;
        Some((name, line))
    }

    /// The value type of a map's `<key, value>`, the walk at its `<`.
    fn map_value(&mut self) -> Option<(String, u32)> {
        if !self.eat(b'<') || self.ident().is_none() || !self.eat(b',') {
            return None;
        }
        self.type_name().filter(|_| self.eat(b'>'))
    }

    /// An RPC's `(stream T)` or `(T)` (`Parser::ParseServiceMethod`).
    fn rpc_type(&mut self) -> Option<(String, u32)> {
        if !self.eat(b'(') {
            return None;
        }
        if self.word() == Some("stream") {
            self.at += 1;
        }
        self.type_name().filter(|_| self.eat(b')'))
    }

    /// Records that the definition `site` names the type `written` on `line`, unless it is a scalar type.
    fn refer(&mut self, site: SymbolId, (written, line): (String, u32)) {
        if !uses::SCALARS.contains(&written.as_str()) {
            self.references.push(Reference {
                site,
                written,
                line,
            });
        }
    }

    /// Steps past the statement the walk is in: up to its `;`, or past a block it opens, or up to the `}` that
    /// closes the body around it (`Parser::SkipStatement`).
    fn skip_statement(&mut self) {
        while let Some(token) = self.peek() {
            match token.kind {
                Kind::Symbol(b';') => {
                    self.at += 1;
                    return;
                }
                Kind::Symbol(b'{') => {
                    self.at += 1;
                    return self.skip_block();
                }
                Kind::Symbol(b'}') => return,
                _ => self.at += 1,
            }
        }
    }

    /// Steps past the rest of a block whose `{` the walk took (`Parser::SkipRestOfBlock`).
    fn skip_block(&mut self) {
        let mut depth = 1_usize;
        while depth > 0
            && let Some(token) = self.peek()
        {
            self.at += 1;
            match token.kind {
                Kind::Symbol(b'{') => depth += 1,
                Kind::Symbol(b'}') => depth -= 1,
                _ => {}
            }
        }
    }

    fn peek(&self) -> Option<Token> {
        self.tokens.get(self.at).copied()
    }

    /// Whether the walk is at a word or at the `.` that starts a type written from the root, either of which may
    /// start a field.
    fn starts_a_field(&self) -> bool {
        self.word().is_some() || self.symbol_at(self.at) == Some(b'.')
    }

    fn symbol_at(&self, at: usize) -> Option<u8> {
        match self.tokens.get(at)?.kind {
            Kind::Symbol(byte) => Some(byte),
            _ => None,
        }
    }

    /// The identifier at the walk's position, `None` where another token or nothing stands there.
    fn word(&self) -> Option<&'s str> {
        let token = self.peek().filter(|token| token.kind == Kind::Ident)?;
        Some(text(self.source, &token))
    }

    /// Takes the identifier at the walk's position.
    fn ident(&mut self) -> Option<&'s str> {
        let token = self.peek().filter(|token| token.kind == Kind::Ident)?;
        self.at += 1;
        Some(text(self.source, &token))
    }

    fn eat(&mut self, symbol: u8) -> bool {
        let found = self
            .peek()
            .is_some_and(|token| token.kind == Kind::Symbol(symbol));
        if found {
            self.at += 1;
        }
        found
    }
}
