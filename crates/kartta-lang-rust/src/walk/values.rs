use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::{Range, RangeInclusive};

use kartta_lang::tree::{line, text};
use kartta_lang::{FILE_SCOPE, RawDirective, Receiver, Symbol, SymbolId, SymbolKind, UseRef};
use tree_sitter::Node;

use super::imports::{WrittenPath, last, names_a_type};
use super::syntax::type_base;
use super::{Emitter, USE_FORM};

// constraint: a read waits for the end of the walk, because a name binds only what its own file declares or its `use`s
// import, which a definition or a `use` below the read can still add; `scope` indexes the interned chain of the
// inline module a bare read is in, or the type a read through `Self` is in; `through_path` indexes the place a read
// through a path holds for the module or the type its last segment names, should no type of the file answer it, and
// `through_a_name` marks a read through a path of one segment; `out_of_use_scope` marks a read whose bare name, or
// whose type's, no `use` in scope brings
pub(super) struct ValueRead {
    name: Range<usize>,
    receiver: Receiver,
    scope: usize,
    site_of: SymbolId,
    line: u32,
    through_path: Option<usize>,
    through_a_name: bool,
    module: Option<usize>,
    out_of_use_scope: bool,
    reader: Reader,
    pub(super) in_closure: bool,
}

/// What a name is read from: an expression, or the tokens of a macro's arguments.
#[derive(PartialEq, Eq)]
pub(super) enum Reader {
    Expression,
    Macro,
}

impl Emitter<'_> {
    pub(super) fn name(&mut self, node: Node<'_>, parent: Option<(&str, Option<&str>)>) {
        if parent.is_some_and(|(parent, field)| reads_value(parent, field))
            && !self.is_bound(&self.source[node.byte_range()])
        {
            self.bare_read(node, Reader::Expression);
        }
    }

    pub(super) fn bare_read(&mut self, node: Node<'_>, reader: Reader) {
        let chain = self.modules.last().map(|module| module.chain.as_str());
        let scope = intern(&mut self.read_scopes, chain.unwrap_or_default());
        self.defer_read(node, (Receiver::Bare, None, false), scope);
        if let Some(read) = self.value_reads.last_mut() {
            read.reader = reader;
        }
    }

    pub(super) fn scoped_read(&mut self, node: Node<'_>, parent: Option<(&str, Option<&str>)>) {
        if !parent.is_some_and(|(parent, field)| reads_value(parent, field)) {
            return;
        }
        let (Some(path), Some(name)) = (
            node.child_by_field_name("path"),
            node.child_by_field_name("name")
                .filter(|name| name.kind() == "identifier"),
        ) else {
            return;
        };
        self.path_read(text(type_base(path), self.source), name);
    }

    // constraint: `Self::f` read as a value names a member of the type around it, and `T::f` one of `T` as a call
    // through `T` names it
    pub(super) fn path_read(&mut self, written: String, name: Node<'_>) {
        if written != "Self" {
            let at = (name.start_byte(), line(name.start_position().row));
            let reads_a_variant =
                names_a_type(last(&written)) && names_a_variant(&self.source[name.byte_range()]);
            let through_path = (!reads_a_variant)
                .then(|| self.record_read_path(&written, at))
                .flatten();
            let through_a_name = !written.contains("::");
            let path = Receiver::Path(self.module_path(&written).unwrap_or(written));
            self.defer_read(name, (path, through_path, through_a_name), 0);
        } else if let Some(own) = self.types.last() {
            let scope = intern(&mut self.read_scopes, &own.name);
            self.defer_read(name, (Receiver::Own, None, false), scope);
        }
    }

    fn defer_read(
        &mut self,
        name: Node<'_>,
        (receiver, through_path, through_a_name): (Receiver, Option<usize>, bool),
        scope: usize,
    ) {
        let in_closure = self.in_closure(name);
        self.value_reads.push(ValueRead {
            name: name.byte_range(),
            receiver,
            scope,
            site_of: self.functions.last().map_or(FILE_SCOPE, |scope| scope.id),
            line: line(name.start_position().row),
            through_path,
            through_a_name,
            module: self.modules.last().map(|module| module.end),
            out_of_use_scope: false,
            reader: Reader::Expression,
            in_closure,
        });
    }

    // constraint: a `use` inside a function body or an inline module binds its name in that block alone, as a bare call
    // of the name is read, so a bare read, or one through a type's bare name, outside every block whose `use` binds the
    // name, with no `use` of it outside them, takes no binding from it; in a file that holds a glob, a type's name no
    // `use` in scope brings may be the glob's
    pub(super) fn scope_reads(&mut self) {
        if self.value_reads.is_empty()
            || (self.globs.is_empty() && self.imports.iter().all(|import| !import.in_block))
        {
            return;
        }
        let mut reads = std::mem::take(&mut self.value_reads);
        let at_file_level = self.file_level_names();
        for read in &mut reads {
            let name = match &read.receiver {
                Receiver::Bare => String::from_utf8_lossy(&self.source[read.name.clone()]),
                Receiver::Own => self.read_scopes[read.scope].as_str().into(),
                Receiver::Path(type_name) if read.through_a_name => last(type_name).into(),
                _ => continue,
            };
            read.out_of_use_scope = !at_file_level.contains(name.as_ref())
                && !self.in_use_scope(&name, read.name.start, read.module);
        }
        self.value_reads = reads;
    }

    // constraint: a read is kept only where something of the file can bind it, and any other is dropped before it
    // costs a use
    pub(super) fn bind_value_reads(&mut self) {
        if self.value_reads.is_empty() {
            return;
        }
        let nameable = Nameable::new(
            (&self.raw.symbols, &self.raw.local_symbols),
            &self.raw.directives,
            &self.written_paths,
            !self.globs.is_empty(),
        );
        let (source, scopes) = (self.source, &self.read_scopes);
        self.raw
            .uses
            .extend(self.value_reads.drain(..).filter_map(|read| {
                let name = String::from_utf8_lossy(&source[read.name.clone()]);
                nameable.used(read, name, scopes)
            }));
    }
}

/// What a file's reads can bind: its own free items and types, by module, the lines of its free functions, the members
/// it writes, by owner, and the names its kept `use`s and paths bind.
struct Nameable<'a> {
    free: HashSet<(&'a str, &'a str)>,
    functions: HashMap<(&'a str, &'a str), RangeInclusive<u32>>,
    types: HashSet<&'a str>,
    members: HashSet<(&'a str, &'a str)>,
    imported: HashSet<&'a str>,
    written: &'a [WrittenPath],
    globbed: bool,
}

impl<'a> Nameable<'a> {
    fn new(
        (symbols, local_symbols): (&'a [Symbol], &[SymbolId]),
        directives: &'a [RawDirective],
        written: &'a [WrittenPath],
        globbed: bool,
    ) -> Self {
        let local: HashSet<u32> = local_symbols.iter().map(|id| id.0).collect();
        let (mut free, mut types) = (HashSet::new(), HashSet::new());
        let mut functions = HashMap::new();
        for (at, symbol) in (0..).zip(symbols) {
            if symbol.owner.is_some() || symbol.kind == SymbolKind::Macro || local.contains(&at) {
                continue;
            }
            let name = symbol.qualified_name.as_str();
            let in_module = name.rsplit_once("::").unwrap_or(("", name));
            free.insert(in_module);
            if symbol.kind.is_type() {
                types.insert(name);
            }
            if symbol.kind == SymbolKind::Function {
                functions.insert(in_module, symbol.line..=symbol.end_line);
            }
        }
        let member = |symbol: &'a Symbol| Some((symbol.owner.as_deref()?, symbol.name.as_str()));
        let uses = directives.iter().filter(|kept| kept.form == USE_FORM);
        Self {
            free,
            functions,
            types,
            members: symbols.iter().filter_map(member).collect(),
            imported: uses
                .filter_map(|kept| Some(kept.names.first()?.as_str()))
                .collect(),
            written,
            globbed,
        }
    }

    fn binds(&self, name: &str) -> bool {
        self.imported.contains(name)
    }

    // constraint: a macro takes a lowercase word for a name as often as for a value, so one in its arguments is read
    // only where it names a function of the file, or what a `use` in scope brings, and no glob's; a function whose
    // lines hold a word outside every function is one the invocation declares by it, `make!(run)`
    fn binds_bare(&self, read: &ValueRead, scope: &str, name: &str) -> bool {
        let imported = || !read.out_of_use_scope && self.binds(name);
        if read.reader == Reader::Macro && !name.starts_with(char::is_uppercase) {
            let lines = self.functions.get(&(scope, name));
            let declares = |lines: &RangeInclusive<u32>| {
                read.site_of == FILE_SCOPE && lines.contains(&read.line)
            };
            return lines.is_some_and(|lines| !declares(lines)) || imported();
        }
        self.free.contains(&(scope, name)) || self.globbed || imported()
    }

    // constraint: a bare read binds an item its own file declares outside every owner and body, or one a `use` or a
    // glob of the file imports, as a bare call of the name does, so one is kept only where its own inline module
    // declares the item, a kept `use` in scope of it binds its name or the file holds a glob, and a read through a path
    // only where the file keeps the path of its last segment
    fn used(&self, read: ValueRead, name: Cow<'_, str>, scopes: &[String]) -> Option<UseRef> {
        let scope = scopes[read.scope].as_str();
        let through = |owner: &str| Receiver::Path(owner.to_owned());
        let receiver = match read.receiver {
            Receiver::Bare => self
                .binds_bare(&read, scope, &name)
                .then_some(Receiver::Bare),
            Receiver::Own if self.members.contains(&(scope, name.as_ref())) => Some(Receiver::Own),
            Receiver::Own => self
                .may_hold(scope, &name, read.out_of_use_scope)
                .then(|| through(scope)),
            Receiver::Path(owner) if self.members.contains(&(&owner, name.as_ref())) => {
                Some(Receiver::Path(owner))
            }
            Receiver::Path(owner) => {
                let named = last(&owner);
                match read.through_path {
                    Some(at) if self.written[at].refused || !self.binds(named) => None,
                    Some(_) if names_a_type(named) => Some(through(named)),
                    Some(_) => Some(Receiver::Qualifier(named.to_owned())),
                    None if !read.through_a_name => None,
                    None if named != owner && self.types.contains(owner.as_str()) => None,
                    None => self
                        .may_hold(named, &name, read.out_of_use_scope)
                        .then(|| through(named)),
                }
            }
            _ => None,
        }?;
        let mut used = UseRef::new(read.site_of, name.into_owned(), receiver, read.line);
        used.in_closure = read.in_closure;
        Some(used)
    }

    // constraint: another file may hold the `impl` of a type this file declares, takes from a `use` in scope or, where
    // it binds the name to no path, from a glob; a variant of another file's enum is left out, since no answer lists
    // the uses of one
    /// Whether a file other than this one may declare `name` under the type written `type_name`.
    fn may_hold(&self, type_name: &str, name: &str, out_of_use_scope: bool) -> bool {
        !names_a_variant(name.as_bytes())
            && (self.types.contains(type_name)
                || if out_of_use_scope {
                    self.globbed && !self.binds(type_name)
                } else {
                    self.binds(type_name)
                })
    }
}

// constraint: a variant is written in camel case, and a constant or a function a type holds is not, as the compiler's
// `non_camel_case_types`, `non_upper_case_globals` and `non_snake_case` lints hold
// (`compiler/rustc_lint/src/nonstandard_style.rs:43`, `:229`, `:476`)
fn names_a_variant(name: &[u8]) -> bool {
    name.first().is_some_and(u8::is_ascii_uppercase) && name.iter().any(u8::is_ascii_lowercase)
}

// constraint: the reads of one module or type come in a run, so one copy of its name serves the run; the root module
// is the scope at 0
fn intern(scopes: &mut Vec<String>, scope: &str) -> usize {
    if scope.is_empty() {
        return 0;
    }
    if scopes.last().is_none_or(|last| last != scope) {
        scopes.push(scope.to_owned());
    }
    scopes.len() - 1
}

// constraint: a name is read as a value as an argument, an element, an operand, a range's bound, a condition, an
// indexed value or an index, a returned, a broken-out, a block's or a closure's last value, the value a `let`, a `let`
// condition, an assignment, a `const`, a `static`, a field, a reference, a cast, a `match`, a match arm or a `for`
// takes, either side of `+=` and its kin, the base of a field access or a method call, an awaited or a `?` operand,
// and a field written shorthand
fn reads_value(parent: &str, field: Option<&str>) -> bool {
    match parent {
        "arguments"
        | "array_expression"
        | "tuple_expression"
        | "binary_expression"
        | "unary_expression"
        | "range_expression"
        | "parenthesized_expression"
        | "return_expression"
        | "break_expression"
        | "index_expression"
        | "compound_assignment_expr"
        | "await_expression"
        | "try_expression"
        | "block"
        | "let_chain"
        | "shorthand_field_initializer" => true,
        "let_declaration"
        | "let_condition"
        | "const_item"
        | "static_item"
        | "field_initializer"
        | "field_expression"
        | "reference_expression"
        | "type_cast_expression"
        | "match_expression"
        | "match_arm"
        | "for_expression" => field == Some("value"),
        "if_expression" | "while_expression" => field == Some("condition"),
        "closure_expression" => field == Some("body"),
        "assignment_expression" => field == Some("right"),
        _ => false,
    }
}
