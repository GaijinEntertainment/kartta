use kartta_lang::{RawDirective, RawExtraction, Receiver, SymbolId, SymbolKind};

use super::names::Names;
use super::{PACKAGE_IMPORT, STATIC_MEMBERS_IMPORT};
use crate::{IMPORTED_BY_DEFAULT, arguments};

/// What the receiver of a call ends in where the source writes the name of a class, as [`Spelled::Class`] says.
const CLASS_ENDING: &str = "::";

/// What the expression a call or a field access is written on spells of its type, before the walk has seen the
/// whole file.
#[derive(Clone)]
pub(crate) enum Spelled {
    This,
    Super,
    /// A type, as written.
    Type(String),
    /// The name of a type the source writes for the class itself or its companion object, and not for a value of it.
    Class(String),
    /// A field of the site's type or of a type around it, by its name.
    Field(String),
    /// A field of the site's type's base, by its name, written on `super`.
    SuperField(String),
    /// A simple name in upper case no local declares: a field of the site's type or of a type around it where one
    /// declares it, else what the function reads it as.
    Named(String, fn(String) -> Self),
    /// A constant the type written first declares, by its name.
    Constant(String, String),
    /// The names before the function a call names, of a package or of a property and its members.
    Path(String),
    /// A value of a type the walk cannot name.
    Value,
}

/// A call or a use whose receiver waits for the whole file: its index among the calls, or among the uses where the
/// flag is set, the symbols of the types around its site, innermost first, and what it is written on.
pub(crate) type Pending = (usize, bool, Vec<SymbolId>, Spelled);

/// What a file declares, read once the walk has seen all of it.
struct Declared<'w> {
    raw: &'w RawExtraction,
    names: &'w Names,
}

impl Declared<'_> {
    // constraint: the first name of a path is a property in scope where one has it, else a package,
    // `FirCallResolver.kt`:459-468 and `QualifiedNameResolution.kt`:166-181 of Kotlin 2.4.21, and an import brings in
    // no package, Kotlin specification packages.md:32-34
    /// Whether `path` is read as a package's: the file's package, one of its imports or the standard library is `path`
    /// or directly under it, or starts with its first name where it has several, and no import brings that name in and
    /// no property of the file's top level or of `owners` has it.
    fn is_a_package(&self, path: &str, owners: &[SymbolId]) -> bool {
        let first = |path: &str| path.find('.').unwrap_or(path.len());
        let name = &path[..first(path)];
        let mut known = (self.raw.directives.iter())
            .map(|directive| directive.spec.as_str())
            .chain(self.raw.package.as_deref())
            .chain(IMPORTED_BY_DEFAULT.first().copied());
        let brings_in = |directive: &RawDirective| {
            !matches!(directive.form, PACKAGE_IMPORT | STATIC_MEMBERS_IMPORT)
                && (directive.names.first()).map_or_else(
                    || directive.spec.rsplit('.').next() == Some(name),
                    |alias| alias == name,
                )
        };
        let is_in_scope = |property: &str| {
            let scope = property.rsplit_once('.').map(|(scope, _)| scope);
            scope == self.raw.package.as_deref()
                || (owners.iter()).any(|&SymbolId(owner)| {
                    scope == Some(self.raw.symbols[owner as usize].qualified_name.as_str())
                })
        };
        let opens = |known: &str| {
            known == path
                || (known.rsplit_once('.')).is_some_and(|(package, _)| package == path)
                || (name != path && &known[..first(known)] == name)
        };
        known.any(opens)
            && !self.raw.directives.iter().any(brings_in)
            && !(self.raw.symbols.iter()).any(|symbol| {
                symbol.name == name
                    && matches!(
                        symbol.kind,
                        SymbolKind::Field | SymbolKind::Variable | SymbolKind::Constant
                    )
                    && is_in_scope(&symbol.qualified_name)
            })
    }

    /// The type the type `owner` declares its field `name` as, as written.
    fn declared_field(&self, SymbolId(owner): SymbolId, name: &str) -> Option<&str> {
        self.names
            .declared_field(&self.raw.symbols[owner as usize].qualified_name, name)
    }

    /// The class, from the root, of the field `name` as the innermost of `owners` that declares one declares it.
    fn field_class(&self, owners: &[SymbolId], name: &str) -> Option<String> {
        let package = self.raw.package.as_deref();
        owners.iter().find_map(|&owner| {
            let written = self.declared_field(owner, name)?;
            let scope = &self.raw.symbols[owner.0 as usize].qualified_name;
            Some(self.names.receiver_in(written, package, scope))
        })
    }

    /// The class, from the root, of the constant `name` as the type `owner` names where it is written in `scope`
    /// declares it, where the file declares that type.
    fn constant_class(&self, owner: &str, name: &str, scope: &str) -> Option<String> {
        let package = self.raw.package.as_deref();
        let owner = self.names.receiver_in(owner, package, scope);
        let owner = owner.strip_prefix('.')?;
        let written = self.names.declared_field(owner, name)?;
        Some(self.names.receiver_in(written, package, owner))
    }

    /// The receiver, from the root, of the call or the use at `at` that `spelled` spells, with `owners` the types
    /// around its site.
    fn receiver(&self, (at, is_use, owners, spelled): Pending) -> Option<String> {
        let package = self.raw.package.as_deref();
        let SymbolId(site) = if is_use {
            self.raw.uses[at].site_of
        } else {
            self.raw.calls[at].site_of
        };
        let scope = self
            .raw
            .symbols
            .get(site as usize)
            .map_or("", |site| site.qualified_name.as_str());
        match spelled {
            Spelled::Type(written) => Some(self.names.receiver_in(&written, package, scope)),
            Spelled::Class(written) => {
                let class = self.names.receiver_in(&written, package, scope);
                Some(if is_use { class } else { class + CLASS_ENDING })
            }
            Spelled::Field(name) => self
                .field_class(&owners, &name)
                .or_else(|| (!is_use).then(|| format!("->{name}"))),
            // constraint: a constant no type around the site declares is one it inherits, as a lower case field is
            Spelled::Named(name, read_as) => match self.field_class(&owners, &name) {
                Some(class) => Some(class),
                None if names_a_constant(&name) => (!is_use).then(|| format!("->{name}")),
                None => self.receiver((at, is_use, owners, read_as(name))),
            },
            // constraint: `super.f` is the field `f` of the superclass, JLS 15.11.2, which the graph reaches
            // through the fields the site's type inherits unless that type declares a field `f` that hides it
            Spelled::SuperField(name) => {
                let hidden = owners
                    .first()
                    .is_some_and(|&owner| self.declared_field(owner, &name).is_some());
                (!hidden && !is_use).then(|| format!("->{name}"))
            }
            Spelled::Constant(owner, name) => self.constant_class(&owner, &name, scope),
            Spelled::Path(path) if self.is_a_package(&path, &owners) => Some(format!(".{path}.")),
            Spelled::Path(path) if !path.contains('.') => {
                self.receiver((at, is_use, owners, Spelled::Field(path)))
            }
            Spelled::This | Spelled::Super | Spelled::Path(_) | Spelled::Value => None,
        }
    }
}

/// The extraction `raw`, each parent, field class and receiver the walk held back read now that every type and field
/// of the file is known: `parents` the types each type declaration extends or implements, as written, and `pending`
/// the calls and uses whose receiver waits.
pub(crate) fn finish(
    mut raw: RawExtraction,
    names: &Names,
    parents: Vec<(SymbolId, Vec<String>)>,
    pending: Vec<Pending>,
) -> RawExtraction {
    let package = raw.package.as_deref();
    for (SymbolId(at), written) in parents {
        let child = &raw.symbols[at as usize].qualified_name;
        let parents = written
            .iter()
            .map(|written| names.parent(written, package, child))
            .collect();
        raw.symbols[at as usize].parents = parents;
    }
    for symbol in &mut raw.symbols {
        if symbol.kind == SymbolKind::TypeAlias {
            for written in &mut symbol.value_types {
                *written = names.receiver_in(written, package, &symbol.qualified_name);
            }
        }
        if symbol.kind != SymbolKind::Field {
            continue;
        }
        let Some((owner, name)) = symbol.qualified_name.rsplit_once('.') else {
            continue;
        };
        let class = names
            .declared_field(owner, name)
            .map(|written| names.receiver_in(&written[..arguments::start(written)], package, owner))
            .filter(|class| class.starts_with('.'));
        if let Some(class) = class {
            symbol.value_types = vec![class];
        }
    }
    for pending in pending {
        let (at, is_use) = (pending.0, pending.1);
        let receiver = Declared { raw: &raw, names }.receiver(pending);
        if is_use {
            let owner = receiver
                .as_deref()
                .and_then(|receiver| receiver[..arguments::start(receiver)].rsplit('.').next());
            raw.uses[at].receiver = Receiver::Path(owner.unwrap_or_default().to_owned());
        } else {
            let receiver = receiver.unwrap_or_default();
            // constraint: a package is no object, so the call passes the arguments it writes alone
            if receiver.ends_with('.') {
                raw.calls[at].arguments = raw.calls[at].arguments.saturating_sub(1);
            }
            raw.calls[at].receiver = Some(receiver);
        }
    }
    raw
}

// constraint: a constant's name is upper case words joined by underscores, and a type's mixes cases, by the naming
// conventions of JLS 6.1, so a name of two or more characters with no lower case letter is taken for a constant
pub(crate) fn names_a_constant(name: &str) -> bool {
    name.len() > 1 && name.chars().any(char::is_uppercase) && !name.chars().any(char::is_lowercase)
}
