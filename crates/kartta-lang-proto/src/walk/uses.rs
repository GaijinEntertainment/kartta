//! The types a file's fields, extends and RPCs name, read as protoc looks a type's name up, and recorded as uses of
//! what they name.

use std::collections::HashMap;

use kartta_lang::{Access, RawExtraction, Receiver, Symbol, SymbolId, SymbolKind, UseRef};

/// The types a field names that are no message or enum (`Parser::ParseType`).
pub(super) const SCALARS: [&str; 15] = [
    "double", "float", "int32", "int64", "uint32", "uint64", "sint32", "sint64", "fixed32",
    "fixed64", "sfixed32", "sfixed64", "bool", "string", "bytes",
];

/// A type a definition names: the definition, the name as written, `.a.B` or `B.C`, and its line.
pub(super) struct Reference {
    pub(super) site: SymbolId,
    pub(super) written: String,
    pub(super) line: u32,
}

/// Records each of `references` as a use of the type it names in a file whose package is `package`, the empty name
/// for none.
///
/// A type the file declares is named as protoc finds it, and the use binds that definition: by its name where it is
/// top-level, through its owner where it is nested. A type of another file is named as written, its last name
/// written on the rest, which the graph reads from the files the import statements name.
pub(super) fn record(raw: &mut RawExtraction, references: Vec<Reference>, package: &str) {
    if references.is_empty() {
        return;
    }
    let symbols = &raw.symbols;
    let declared = Declared::new(symbols, package);
    let uses = references
        .into_iter()
        .map(|reference| {
            let relative_to = &symbols[reference.site.0 as usize].qualified_name;
            let (name, receiver) = match declared.lookup(&reference.written, relative_to) {
                Found::Here(id) => {
                    let symbol = &symbols[id.0 as usize];
                    let receiver = symbol.owner.clone().map_or(Receiver::Bare, Receiver::Path);
                    (symbol.name.clone(), receiver)
                }
                Found::Elsewhere(full) => match full.rsplit_once('.') {
                    Some((scope, name)) => (name.to_owned(), Receiver::Path(scope.to_owned())),
                    None => (full, Receiver::Bare),
                },
            };
            let mut used = UseRef::new(reference.site, name, receiver, reference.line);
            used.access = Access::Type;
            used
        })
        .collect();
    raw.uses = uses;
}

enum Found {
    /// A message or an enum of the file.
    Here(SymbolId),
    /// A type no definition of the file is, by the name protoc would look it up under.
    Elsewhere(String),
}

/// The messages, enums and services a file declares, by their full names, and the file's package.
struct Declared<'s> {
    types: HashMap<&'s str, (SymbolId, SymbolKind)>,
    package: &'s str,
}

impl<'s> Declared<'s> {
    fn new(symbols: &'s [Symbol], package: &'s str) -> Self {
        let mut types = HashMap::new();
        for (at, symbol) in symbols.iter().enumerate() {
            let aggregate = matches!(
                symbol.kind,
                SymbolKind::Struct | SymbolKind::Enum | SymbolKind::Interface
            );
            if let Ok(at) = u32::try_from(at)
                && aggregate
            {
                types
                    .entry(symbol.qualified_name.as_str())
                    .or_insert((SymbolId(at), symbol.kind));
            }
        }
        Self { types, package }
    }

    // constraint: protoc reads a name from the scope of what names it outward, the first scope that holds its first
    // part deciding where the rest is read, and a name that starts with `.` from the root (`descriptor.cc`,
    // `DescriptorBuilder::LookupSymbolNoPlaceholder`); a package and a message, an enum or a service hold names
    fn lookup(&self, written: &str, relative_to: &str) -> Found {
        if let Some(full) = written.strip_prefix('.') {
            return self.named(full);
        }
        let first = written.split('.').next().unwrap_or(written);
        let compound = first.len() < written.len();
        let mut scope = relative_to;
        while let Some(dot) = scope.rfind('.') {
            scope = &scope[..dot];
            let candidate = format!("{scope}.{first}");
            if compound && self.holds_names(&candidate) {
                return self.named(&format!("{scope}.{written}"));
            }
            if !compound && let Found::Here(id) = self.named(&candidate) {
                return Found::Here(id);
            }
        }
        self.named(written)
    }

    fn holds_names(&self, full: &str) -> bool {
        self.types.contains_key(full)
            || self
                .package
                .strip_prefix(full)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    }

    fn named(&self, full: &str) -> Found {
        match self.types.get(full) {
            Some(&(id, SymbolKind::Struct | SymbolKind::Enum)) => Found::Here(id),
            _ => Found::Elsewhere(full.to_owned()),
        }
    }
}
