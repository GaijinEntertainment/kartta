use std::collections::HashMap;

use crate::arguments;

/// The names a Java file gives types and their fields, which its calls and uses are read through once the walk has
/// seen the whole file.
#[derive(Default)]
pub(crate) struct Names {
    /// The type each single-type import names, by the simple name it imports.
    imports: HashMap<String, String>,
    /// The type each single-static import takes a member from, by the member's name, or an empty name where imports
    /// take members of that name from more than one type.
    statics: HashMap<String, String>,
    /// Whether the file imports a package on demand, `import a.b.*;`, so a type name it neither declares nor imports
    /// may be one of that package's.
    on_demand: bool,
    /// The types the file declares, by their simple names: the first of each name.
    types: HashMap<String, String>,
    /// Every type of a simple name the file declares more than once, by that name.
    repeated: HashMap<String, Vec<String>>,
    /// The type each field is declared as, as written, by its own name, by the qualified name of its type.
    fields: HashMap<String, HashMap<String, String>>,
}

impl Names {
    pub(crate) fn import(&mut self, qualified: &str) {
        let simple = qualified.rsplit('.').next().unwrap_or(qualified);
        self.import_as(simple, qualified);
    }

    /// Binds the simple name `simple` to the type `qualified`, as an import that renames the type binds it.
    pub(crate) fn import_as(&mut self, simple: &str, qualified: &str) {
        self.imports.insert(simple.to_owned(), qualified.to_owned());
    }

    pub(crate) fn import_static(&mut self, member: &str) {
        if let Some((ty, name)) = member.rsplit_once('.') {
            let owner = self
                .statics
                .entry(name.to_owned())
                .or_insert_with(|| ty.to_owned());
            if owner != ty {
                owner.clear();
            }
        }
    }

    pub(crate) const fn import_on_demand(&mut self) {
        self.on_demand = true;
    }

    pub(crate) fn declare_type(&mut self, name: &str, qualified: &str) {
        let Some(first) = self.types.get(name) else {
            self.types.insert(name.to_owned(), qualified.to_owned());
            return;
        };
        if first != qualified {
            let first = first.clone();
            self.repeated
                .entry(name.to_owned())
                .or_insert_with(|| vec![first])
                .push(qualified.to_owned());
        }
    }

    pub(crate) fn declare_field(&mut self, owner: &str, name: &str, written: &str) {
        self.fields
            .entry(owner.to_owned())
            .or_default()
            .insert(name.to_owned(), written.to_owned());
    }

    // constraint: two single-static imports may name one method name of two types, and a call of it picks a method of
    // either by its argument types, JLS 7.5.3 and 15.12.1, which the extraction does not read, so it records no call
    /// The type that the single-static import of `member` takes it from, empty where imports take it from more than
    /// one type.
    pub(crate) fn static_owner(&self, member: &str) -> Option<&str> {
        self.statics.get(member).map(String::as_str)
    }

    /// The type a single-type import of the file names by `simple`.
    pub(crate) fn imported(&self, simple: &str) -> Option<&str> {
        self.imports.get(simple).map(String::as_str)
    }

    /// The type the type `owner` declares its field `name` as.
    pub(crate) fn declared_field(&self, owner: &str, name: &str) -> Option<&str> {
        self.fields.get(owner)?.get(name).map(String::as_str)
    }

    /// The type `written` names, by its name from the root, `fx.model.User`, as a parent is written: of the file's
    /// package where a package imported on demand may hold it too.
    pub(crate) fn parent(&self, written: &str, package: Option<&str>, scope: &str) -> String {
        let receiver = self.receiver_in(written, package, scope);
        if let Some(rooted) = receiver.strip_prefix('.') {
            return rooted.to_owned();
        }
        match package {
            Some(package) => format!("{package}.{receiver}"),
            None => receiver,
        }
    }

    /// The type `written` names where it is written in `scope`, as [`type_in`](Self::type_in) reads it, followed by the
    /// type arguments `written` ends in, as [`arguments::written`] spells them.
    pub(crate) fn receiver_in(&self, written: &str, package: Option<&str>, scope: &str) -> String {
        let (written, arguments) = written.split_at(arguments::start(written));
        self.type_in(written, package, scope) + arguments
    }

    // constraint: a type the file declares is in scope where it is top level or a member of a type around the name,
    // and the innermost such type of a name shadows the others, JLS 6.3, 6.4.1 and 8.5
    /// The type `written` names where it is written in `scope`, the qualified name of a declaration: the nearest type
    /// of its first name the file declares in scope there, else as [`receiver`](Self::receiver) reads it.
    fn type_in(&self, written: &str, package: Option<&str>, scope: &str) -> String {
        let (first, rest) = written
            .split_once('.')
            .map_or((written, ""), |(first, rest)| (first, rest));
        let in_scope = |qualified: &&String| {
            let outer = qualified.rsplit_once('.').map_or("", |(outer, _)| outer);
            outer == package.unwrap_or_default()
                || scope
                    .strip_prefix(outer)
                    .is_some_and(|inner| inner.is_empty() || inner.starts_with('.'))
        };
        let declared = self.repeated.get(first).map_or_else(
            || self.types.get(first).filter(in_scope),
            |all| {
                all.iter()
                    .filter(in_scope)
                    .max_by_key(|qualified| qualified.len())
            },
        );
        match declared {
            Some(qualified) if rest.is_empty() => format!(".{qualified}"),
            Some(qualified) => format!(".{qualified}.{rest}"),
            None => self.receiver(written, package),
        }
    }

    // constraint: a simple type name is the type the compilation unit declares or a single-type import names, else
    // one of the file's package or of `java.lang`, else one of a package imported on demand, JLS 6.4.1 and 7.5; a
    // name whose first segment starts in lower case and is not a type the file names is a package's, JLS 6.5.5.2
    /// The type `written` names where no type the file declares is in scope by its first name, from the root,
    /// `.fx.model.User`, or as written where a package imported on demand may hold it. `written` holds no type
    /// arguments.
    fn receiver(&self, written: &str, package: Option<&str>) -> String {
        let (first, rest) = written
            .split_once('.')
            .map_or((written, ""), |(first, rest)| (first, rest));
        let joined = |qualified: &str| {
            if rest.is_empty() {
                format!(".{qualified}")
            } else {
                format!(".{qualified}.{rest}")
            }
        };
        if let Some(qualified) = self.imports.get(first) {
            return joined(qualified);
        }
        if !rest.is_empty() && first.starts_with(|first: char| first.is_lowercase()) {
            return format!(".{written}");
        }
        if self.on_demand && rest.is_empty() {
            return written.to_owned();
        }
        package.map_or_else(
            || format!(".{written}"),
            |package| format!(".{package}.{written}"),
        )
    }
}
