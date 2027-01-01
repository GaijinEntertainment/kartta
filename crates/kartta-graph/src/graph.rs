use std::borrow::Cow;
use std::cmp::{Ordering, Reverse};
use std::hash::Hash;
use std::sync::{Arc, OnceLock};

use foldhash::fast::FixedState;
use hashbrown::{HashMap, HashSet};
use kartta_lang::scalar;
use kartta_lang::{
    Conventions, DeclaredTypes, Extraction, FreeFunctions, ImportBinding, IncludeReach,
    ModuleMembers, NamedMemberCalls, ParentSpelling, Receiver, Receivers, Symbol, SymbolFlags,
    SymbolId, SymbolKind, path,
};

use crate::order::PathOrder;
use crate::resolve::{Cascade, derives, types_of};
use crate::stored::{
    Entry, Folded, Local, Occurrence, Parent, Site, StoredAssertion, StoredBinding, StoredCall,
    StoredCallable, StoredFile, StoredImplSite, StoredLocalCall, StoredReExport,
    StoredRegistration, StoredSymbol, StoredUse, SymbolAt, TypeTexts, UseAt, UseReceiver,
    VALUE_TYPE_SEPARATOR, ValueTypes, of_symbol,
};
use crate::strings::{Str, Strings};
use crate::task::TaskTerms;
use crate::twins::{without_arguments, without_own_arguments};

pub(crate) const QUALIFIER_SEPARATORS: [char; 5] = ['.', ':', '\\', '#', '/'];

/// The definitions and calls of one language family's files, kept a file at a time and found by name.
///
/// A file goes in as its [`Extraction`] and comes out whole: [`Graph::insert`] replaces whatever the graph held for
/// the same path, and [`Graph::remove`] forgets it, so a graph follows a tree that changes a file at a time without
/// being built again. The graph names no language; what differs between languages reaches it as the extractions and
/// the [`Conventions`] it is built with.
#[derive(Debug, Default)]
pub struct Graph {
    pub(crate) conventions: Conventions,
    pub(crate) strings: Strings,
    pub(crate) files: Vec<Option<StoredFile>>,
    vacant: Vec<u32>,
    by_path: HashMap<Str, u32, FixedState>,
    by_name: HashMap<Str, Vec<SymbolAt>, FixedState>,
    order: PathOrder,
    sites: HashMap<Str, Vec<u32>, FixedState>,
    uses: HashMap<Str, Vec<u32>, FixedState>,
    callables: HashMap<Str, Vec<Occurrence>, FixedState>,
    package_files: HashMap<Str, Vec<u32>, FixedState>,
    // constraint: kept past its package's last file, as a package's few bytes of list cost less than tracking its files
    built_with: HashMap<Str, BuiltWith, FixedState>,
    renamed_from: HashMap<Str, Vec<Rename>, FixedState>,
    included_by: HashMap<Str, Vec<u32>, FixedState>,
    test_included_by: HashMap<Str, Vec<u32>, FixedState>,
    // constraint: by the qualified name an import writes, as a Kotlin file takes its package from its header alone, so
    // no path tells which file defines the name
    imported_by: HashMap<Str, Vec<u32>, FixedState>,
    test_modules: OnceLock<HashSet<u32, FixedState>>,
    type_free_headers: OnceLock<HashSet<u32, FixedState>>,
    parented: HashMap<Str, Vec<u32>, FixedState>,
    named_at_file_scope: HashMap<Str, Vec<u32>, FixedState>,
    // constraint: by slot and apart from `StoredFile`, as most files of a language that has any hold none and most
    // languages have none
    build_constraints: HashMap<u32, Str, FixedState>,
    // constraint: by slot and apart from `StoredFile`, as only a language of modules marks a file so
    exports_only: HashSet<u32, FixedState>,
    // constraint: each by slot and apart from `StoredFile`, as only a Rust file holds one, and few of those
    blanket_impls: HashMap<u32, Box<[StoredImplSite]>, FixedState>,
    outside_type_impls: HashMap<u32, Box<[StoredImplSite]>, FixedState>,
    // constraint: by slot and apart from `StoredFile`, as only a Python file that registers a class with an ABC holds
    // one, and few of those
    registrations: HashMap<u32, Box<[StoredRegistration]>, FixedState>,
    // constraint: by slot and apart from `StoredFile`, as only a Python file with an import in a body holds one
    local_bindings: HashMap<u32, Box<[LocalBinding]>, FixedState>,
    // constraint: by slot and apart from `StoredFile`, as only a C++ file that names its library's namespace in a
    // `using` holds one, and few of those
    library_uses: HashMap<u32, Box<[HeldLibraryUse]>, FixedState>,
    // constraint: by slot and apart from `StoredFile`, as only a file whose lines do not place a definition holds one;
    // a definition that only functions or blocks without a name hold is its own holder
    held_symbols: HashMap<u32, Box<[Local]>, FixedState>,
    pub(crate) task_terms: TaskTerms,
    pub(crate) symbols: usize,
}

// constraint: the list as the extraction wrote it, then its manifests sorted
type BuiltWith = (Arc<str>, Box<[Str]>);

/// A spelling a bare name takes through the library namespace, with the line of its `using` and the last line it holds.
pub(crate) type HeldLibraryUse = (Str, u32, u32);

/// A binding an import makes in the body of one definition alone, with that definition's place in its file.
pub(crate) type LocalBinding = (u32, StoredBinding);

#[derive(Debug, Clone, Copy)]
pub(crate) struct Rename {
    pub(crate) file: u32,
    pub(crate) local_name: Str,
}

/// One definition, as a query answers it, borrowed from the graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Definition<'g> {
    /// The identifier as written.
    pub name: &'g str,
    /// The identifier qualified by what encloses it, as the language writes it.
    pub qualified_name: &'g str,
    /// The type or namespace that declares a member.
    pub owner: Option<&'g str>,
    /// What the definition is.
    pub kind: SymbolKind,
    /// The root-relative path of the file that holds it.
    pub file: &'g str,
    /// Its zero-based place among the definitions of its file, in the order the extraction lists them. With `file`, it
    /// tells a definition from every other of the graph.
    pub position: u32,
    /// The one-based line it starts on.
    pub line: u32,
    /// The one-based line it ends on, never before `line`.
    pub end_line: u32,
    /// The declaration up to its body, where the language keeps one.
    pub signature: Option<&'g str>,
    /// Whether the definition is visible outside its module.
    pub exported: bool,
    /// Test code, generated code, vendored code, an entry point.
    pub flags: SymbolFlags,
}

/// How near a definition sits to the file a lookup asks from, nearest first. It ranks the likelier meaning of a name;
/// it proves none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Nearness {
    /// In the directory of the file the lookup asks from.
    SameDirectory,
    /// Anywhere else, and everywhere when the lookup asks from no file.
    Elsewhere,
}

impl Nearness {
    /// The word for the nearness in an answer: `same_directory` or `elsewhere`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::SameDirectory => "same_directory",
            Self::Elsewhere => "elsewhere",
        }
    }
}

/// A definition a name selects, and how near it sits to the file the lookup asks from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Found<'g> {
    /// The definition.
    pub definition: Definition<'g>,
    /// How near it sits.
    pub nearness: Nearness,
}

/// The definitions a name selects, nearest first, cut to a limit: `found` holds at most the limit, and `total`
/// counts them all.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Definitions<'g> {
    /// Every definition the name selects, before the limit.
    pub total: usize,
    /// The nearest of them, ranked.
    pub found: Vec<Found<'g>>,
}

/// A name a query selects a symbol by, and the files and the line it looks for the symbol in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Selector<'s> {
    /// The name, bare or qualified, read as [`Graph::definitions`] reads it.
    pub name: &'s str,
    /// The start of the root-relative path of the file that holds the symbol: one file's path, or a directory's with
    /// its closing `/`. Copies of one symbol that share its qualified name, as a vendored package and the same
    /// package in a second checkout, are told apart by it. `None` looks in every file.
    pub path_prefix: Option<&'s str>,
    /// The one-based line the symbol starts on, as [`Definition::line`] gives it. Definitions of one name in one
    /// file, as C++ overloads or a declaration beside its out-of-line definition, are told apart by it. `None` looks
    /// at every line.
    pub line: Option<u32>,
    /// How many of the other symbols the name selects an answer lists as its `candidates`; `usize::MAX` lists them
    /// all, and 0 counts them alone.
    pub candidate_limit: usize,
    /// Whether the call queries and `references` rank the symbols whose qualified name the name is together with the
    /// other symbols of that name, those first on a tie, where by default they select among those alone, and among the
    /// others only where none is.
    pub ranks_namesakes_together: bool,
}

impl<'s> Selector<'s> {
    /// The symbol `name` selects in the files whose path starts with `path_prefix`, or in any file for `None`, on any
    /// line, listing every other symbol it selects.
    #[must_use]
    pub const fn new(name: &'s str, path_prefix: Option<&'s str>) -> Self {
        Self {
            name,
            path_prefix,
            line: None,
            candidate_limit: usize::MAX,
            ranks_namesakes_together: false,
        }
    }

    /// This selector, looking only at the symbols that start on `line`, or on any line for `None`.
    #[must_use]
    pub const fn with_line(self, line: Option<u32>) -> Self {
        Self { line, ..self }
    }

    /// This selector, listing at most `candidate_limit` of the other symbols the name selects.
    #[must_use]
    pub const fn with_candidate_limit(self, candidate_limit: usize) -> Self {
        Self {
            candidate_limit,
            ..self
        }
    }

    /// This selector, ranking the symbols of its name together by the count a query ranks by, as
    /// [`Selector::ranks_namesakes_together`] describes.
    #[must_use]
    pub const fn ranking_namesakes_together(self) -> Self {
        Self {
            ranks_namesakes_together: true,
            ..self
        }
    }

    /// This selector with `name` in place of its own, looking in the same files and at the same line, listing as
    /// many other symbols and ranking them alike.
    #[must_use]
    pub const fn with_name<'n>(self, name: &'n str) -> Selector<'n>
    where
        's: 'n,
    {
        Selector {
            name,
            path_prefix: self.path_prefix,
            line: self.line,
            candidate_limit: self.candidate_limit,
            ranks_namesakes_together: self.ranks_namesakes_together,
        }
    }

    /// Whether a definition that starts on `line` of the file at the root-relative `path` is one the selector looks at.
    #[must_use]
    pub fn admits(&self, path: &str, line: u32) -> bool {
        self.path_prefix
            .is_none_or(|prefix| path.starts_with(prefix))
            && self.line.is_none_or(|own| own == line)
    }
}

impl<'s> From<&'s str> for Selector<'s> {
    fn from(name: &'s str) -> Self {
        Self::new(name, None)
    }
}

/// A symbol a name selects that a query passed over, and the count the query ranks a name's symbols by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Candidate<'g> {
    /// The symbol.
    pub symbol: Definition<'g>,
    /// Its callers for a walk over calls, its sites for references, the types that name it as a parent for
    /// implementations.
    pub count: usize,
}

impl Graph {
    /// An empty graph for files whose calls resolve under `conventions`.
    #[must_use]
    #[expect(
        clippy::large_types_passed_by_value,
        reason = "the graph keeps the conventions it is built with, so one copy is made once per graph either way"
    )]
    pub fn new(conventions: Conventions) -> Self {
        Self {
            conventions,
            ..Self::default()
        }
    }

    /// The conventions the graph was made with, which its files' calls resolve under and their uses are recorded by.
    #[must_use]
    pub const fn conventions(&self) -> &Conventions {
        &self.conventions
    }

    /// The bytes the graph holds on the heap, summed over its structures when asked: its files, the names it
    /// interned, and the tables that find them, each at the capacity it holds. A block counts at the size the graph
    /// asked for, not at what the allocator rounded it up to. Nothing is kept between calls, so the cost grows with
    /// the files, names and table lists the graph holds.
    #[must_use]
    pub fn allocated_bytes(&self) -> usize {
        // constraint: every field named, so a field added to the graph is counted or named here as holding no heap
        let Self {
            conventions: _,
            strings,
            files,
            vacant,
            by_path,
            by_name,
            order,
            sites,
            uses,
            callables,
            package_files,
            built_with,
            renamed_from,
            included_by,
            test_included_by,
            imported_by,
            test_modules,
            type_free_headers,
            parented,
            named_at_file_scope,
            build_constraints,
            exports_only,
            blanket_impls,
            outside_type_impls,
            registrations,
            local_bindings,
            library_uses,
            held_symbols,
            task_terms,
            symbols: _,
        } = self;
        let held_files: usize = files
            .iter()
            .flatten()
            .map(StoredFile::allocated_bytes)
            .sum();
        let built_with_lists: usize = built_with
            .values()
            .map(|(_, reached)| size_of_val(&**reached))
            .sum::<usize>()
            + arcs_once(built_with.values().map(|(written, _)| written));
        strings.allocated_bytes()
            + files.capacity() * size_of::<Option<StoredFile>>()
            + held_files
            + vacant.capacity() * size_of::<u32>()
            + by_path.allocation_size()
            + lists(by_name)
            + order.allocated_bytes()
            + lists(sites)
            + lists(uses)
            + lists(callables)
            + lists(package_files)
            + built_with.allocation_size()
            + built_with_lists
            + lists(renamed_from)
            + lists(included_by)
            + lists(test_included_by)
            + lists(imported_by)
            + test_modules.get().map_or(0, HashSet::allocation_size)
            + (type_free_headers.get()).map_or(0, HashSet::allocation_size)
            + lists(parented)
            + lists(named_at_file_scope)
            + build_constraints.allocation_size()
            + exports_only.allocation_size()
            + boxes(blanket_impls)
            + boxes(outside_type_impls)
            + boxes(registrations)
            + boxes(local_bindings)
            + boxes(library_uses)
            + boxes(held_symbols)
            + task_terms.allocated_bytes()
    }

    /// Takes in one file's extraction, replacing whatever the graph held for the same path.
    ///
    /// Files can arrive in any order: the graph keeps them in path order, and placing a file among those it holds
    /// renumbers a few hundred of them, and every file once in a run of at least four thousand inserts at one place.
    pub fn insert(&mut self, extraction: &Extraction) {
        self.test_modules.take();
        self.type_free_headers.take();
        let empty = self.strings.intern("");
        debug_assert_eq!(empty, Str::EMPTY);
        let path = self.strings.intern(&extraction.file);
        let slot = if let Some(&held) = self.by_path.get(&path) {
            self.forget(held);
            held
        } else {
            let slot = self.vacant.pop().unwrap_or_else(|| {
                self.files.push(None);
                narrow(self.files.len() - 1)
            });
            self.place_in_path_order(slot, &extraction.file);
            self.by_path.insert(path, slot);
            slot
        };
        self.task_terms.unbuild(slot, self.files.len());
        let file = self.store(path, extraction);
        if let (Some(package), Some(dependencies)) = (file.package, &extraction.dependencies) {
            self.note_built_with(package, dependencies);
        }
        self.symbols += file.symbols.len();
        self.files[slot as usize] = Some(file);
        if let Some(constraint) = &extraction.build_constraint {
            let constraint = self.strings.intern(constraint);
            self.build_constraints.insert(slot, constraint);
        }
        if extraction.exports_only {
            self.exports_only.insert(slot);
        }
        if !extraction.blanket_impls.is_empty() {
            let held = self.store_impl_sites((extraction.blanket_impls.iter()).map(|blanket| {
                (
                    &*blanket.interface,
                    blanket.interface_file.as_deref(),
                    blanket.line,
                )
            }));
            self.blanket_impls.insert(slot, held);
        }
        if !extraction.outside_type_impls.is_empty() {
            let held =
                self.store_impl_sites((extraction.outside_type_impls.iter()).map(|outside| {
                    (
                        &*outside.interface,
                        outside.interface_file.as_deref(),
                        outside.line,
                    )
                }));
            self.outside_type_impls.insert(slot, held);
        }
        if !extraction.registrations.is_empty() {
            let held = self.store_registrations(extraction);
            self.registrations.insert(slot, held);
        }
        self.hold_local_bindings(slot, extraction);
        if !extraction.library_uses.is_empty() {
            let held = (extraction.library_uses.iter())
                .map(|used| {
                    (
                        self.strings.intern(&used.spelling),
                        used.line,
                        used.last_line,
                    )
                })
                .collect();
            self.library_uses.insert(slot, held);
        }
        self.hold_symbols(slot, extraction);
        self.index(slot);
        for target in &extraction.test_includes {
            let Some(target) = self.strings.get(target) else {
                continue;
            };
            if self.file(slot).includes.binary_search(&target).is_ok() {
                self.test_included_by.entry(target).or_default().push(slot);
            }
        }
    }

    /// Forgets the file at `path`, and answers whether the graph held it.
    pub fn remove(&mut self, path: &str) -> bool {
        let Some(slot) = (self.strings.get(path)).and_then(|path| self.by_path.remove(&path))
        else {
            return false;
        };
        self.test_modules.take();
        self.type_free_headers.take();
        self.forget(slot);
        self.task_terms.unbuild(slot, self.files.len());
        self.order.remove(slot);
        self.vacant.push(slot);
        true
    }

    /// The definitions in the file at `path`, ordered by the line each starts on, one that encloses others before
    /// them, or `None` when the graph does not hold the file. A file the graph holds with no definition answers an
    /// empty outline: its language found none, could not parse it, or
    /// [leaves it unread](kartta_lang::Language::leaves_unread).
    #[must_use]
    pub fn outline(&self, path: &str) -> Option<Vec<Definition<'_>>> {
        let slot = self.slot_of(self.strings.get(path)?)?;
        let whole = self.overlapping(slot, &(0..=u32::MAX));
        Some(whole.into_iter().map(|at| self.definition_at(at)).collect())
    }

    /// What holds `definition`, one this graph answered, where the lines of its file do not say it: the qualified name
    /// of the innermost function or method around it, whose first or last line it starts on, or an empty text where
    /// only functions or blocks without a name are around it. `None` where the lines say what holds it, where it has an
    /// owner, where nothing holds it, and where its language records no such holder.
    #[must_use]
    pub fn holder_past_lines(&self, definition: &Definition<'_>) -> Option<&str> {
        let slot = self.slot_of(self.strings.get(definition.file)?)?;
        let held = self.held_symbols.get(&slot)?;
        let held = of_symbol(held, definition.position, |held| held.symbol)?;
        if held.holder == held.symbol {
            return Some("");
        }
        let holder = self.sym(SymbolAt::new(slot, held.holder));
        Some(self.strings.resolve(holder.qualified_name))
    }

    /// Whether the file at `path` is generated code, as the flags of its definitions say. `false` for a file with no
    /// definition, and for one the graph does not hold.
    #[must_use]
    pub fn is_generated(&self, path: &str) -> bool {
        let slot = (self.strings.get(path)).and_then(|path| self.slot_of(path));
        let first = slot.and_then(|slot| self.file(slot).symbols.first());
        first.is_some_and(|symbol| symbol.flags.is_generated())
    }

    /// The definitions `selector`'s name selects in the files and on the line it looks at, nearest to the file `from`
    /// first, then those outside test code, then those outside vendored code, then by path and line, at most `limit` of
    /// them; its candidate limit plays no part. A `&str` selects in every file, on every line.
    ///
    /// A bare name selects the definitions of that name. A qualified one, `Owner.parse` or `ns::Owner::parse`,
    /// selects every definition whose qualified name equals it or ends with it at a separator, and every definition
    /// of its last segment whose own qualified name, of two segments or more, it ends with: `ns::Owner::parse` selects
    /// a member qualified as `Owner::parse`. Its last segment is the part after its last separator; where neither the
    /// name nor that part selects a definition, it is each longer part after a separator, so a name whose own last
    /// part holds a separator, `das::operator/`, `Sprite.operator . frameSize :=` or `Kartta.#handle`, selects the
    /// definition it names. The separators are those the languages qualify with: `.`, `:`, `\`, `#` and `/`.
    #[must_use]
    pub fn definitions<'s>(
        &self,
        selector: impl Into<Selector<'s>>,
        from: Option<&str>,
        limit: usize,
    ) -> Definitions<'_> {
        let selector = selector.into();
        let selected = self
            .selected(selector.name)
            .filter(|&at| self.is_within(at, selector));
        if limit == 0 {
            return Definitions {
                total: selected.count(),
                found: Vec::new(),
            };
        }

        let from_dir = from.map(path::dir);
        let mut found: Vec<(usize, Found<'_>)> = selected
            .map(|at| {
                let definition = self.definition_at(at);
                Found {
                    nearness: match from_dir {
                        Some(dir) if path::dir(definition.file) == dir => Nearness::SameDirectory,
                        _ => Nearness::Elsewhere,
                    },
                    definition,
                }
            })
            .enumerate()
            .collect();
        let total = found.len();
        keep_first(&mut found, limit, |left, right| {
            rank_key(left).cmp(&rank_key(right))
        });
        found.sort_unstable_by_key(rank_key);

        Definitions {
            total,
            found: found.into_iter().map(|(_, found)| found).collect(),
        }
    }

    pub(crate) fn selected<'a>(&'a self, name: &'a str) -> impl Iterator<Item = SymbolAt> + 'a {
        let mut tails = tails(name);
        let ending = tails
            .next()
            .into_iter()
            .flat_map(move |tail| self.ending(name, tail));
        self.selected_with(name, ending, tails)
    }

    /// What [`Graph::selected`] answers for `name`, given `ending`, those of the definitions of its last part it
    /// selects, and `longer`, its parts after its other separators, the shortest first.
    pub(crate) fn selected_with<'a>(
        &'a self,
        name: &'a str,
        ending: impl Iterator<Item = SymbolAt> + 'a,
        longer: impl Iterator<Item = &'a str> + 'a,
    ) -> impl Iterator<Item = SymbolAt> + 'a {
        let last = self.named_as(name).iter().copied().chain(ending);
        or_if_none(last, longer.flat_map(move |tail| self.ending(name, tail)))
    }

    /// The definitions of `tail`, a part of `name` after one of its separators, whose qualified names `name` selects.
    fn ending<'a>(&'a self, name: &'a str, tail: &'a str) -> impl Iterator<Item = SymbolAt> + 'a {
        let at_separator =
            |head: Option<&str>| head.is_some_and(|head| head.ends_with(QUALIFIER_SEPARATORS));
        self.named_as(tail).iter().copied().filter(move |&at| {
            let own = self.strings.resolve(self.sym(at).qualified_name);
            own == name
                || at_separator(own.strip_suffix(name))
                || (own != tail && at_separator(name.strip_suffix(own)))
        })
    }

    pub(crate) fn named_as(&self, text: &str) -> &[SymbolAt] {
        self.strings
            .get(text)
            .map_or(&[][..], |name| self.named(name))
    }

    pub(crate) fn named(&self, name: Str) -> &[SymbolAt] {
        listed(&self.by_name, &name)
    }

    /// Whether the symbol at `at` lies in the files and on the line `selector` looks at.
    pub(crate) fn is_within(&self, at: SymbolAt, selector: Selector<'_>) -> bool {
        selector.line.is_none_or(|line| self.sym(at).line == line)
            && selector.path_prefix.is_none_or(|prefix| {
                self.strings
                    .resolve(self.file(at.file).path)
                    .starts_with(prefix)
            })
    }

    /// The symbols a query passed over, `others` each with its count, ranked by count and then path order, at most
    /// `limit` of them.
    pub(crate) fn candidates(
        &self,
        mut others: Vec<(SymbolAt, usize)>,
        limit: usize,
    ) -> Vec<Candidate<'_>> {
        let rank = |&(at, count): &(SymbolAt, usize)| (Reverse(count), self.order_of(at));
        keep_first(&mut others, limit, |left, right| {
            rank(left).cmp(&rank(right))
        });
        others.sort_unstable_by_key(rank);
        others
            .into_iter()
            .map(|(at, count)| Candidate {
                symbol: self.definition_at(at),
                count,
            })
            .collect()
    }

    pub(crate) fn in_file<'a>(&self, named: &'a [SymbolAt], slot: u32) -> &'a [SymbolAt] {
        let rank = self.path_rank(slot);
        let start = named.partition_point(|at| self.path_rank(at.file) < rank);
        let len = named[start..].partition_point(|at| at.file == slot);
        &named[start..start + len]
    }

    /// The symbols of `named` in the files of the package in `dir`, in path order. A package lists its files in path
    /// order, so they lie between the ranks of its first file and its last, among those of the files that sort between.
    pub(crate) fn in_package<'a>(
        &'a self,
        named: &'a [SymbolAt],
        dir: Str,
    ) -> impl Iterator<Item = SymbolAt> + 'a {
        let files = self.package_files(dir);
        let span = files
            .first()
            .zip(files.last())
            .map_or(&[][..], |(&first, &last)| {
                let (first, last) = (self.path_rank(first), self.path_rank(last));
                let start = named.partition_point(|at| self.path_rank(at.file) < first);
                let len = named[start..].partition_point(|at| self.path_rank(at.file) <= last);
                &named[start..start + len]
            });
        span.iter()
            .copied()
            .filter(move |at| self.file(at.file).dir == dir)
    }

    /// Whether the file at `slot` is the source of `header`: nothing includes it, and it shares the header's directory
    /// and stem.
    fn is_source_of(&self, slot: u32, header: Str) -> bool {
        fn stem(name: &str) -> &str {
            name.rsplit_once('.').map_or(name, |(stem, _)| stem)
        }
        let source = self.strings.resolve(self.file(slot).path);
        let header = self.strings.resolve(header);
        self.includers_of(slot).next().is_none()
            && path::dir(source) == path::dir(header)
            && stem(path::base(source)) == stem(path::base(header))
    }

    /// Whether the file at `slot` directly includes a file that is test code by its own extraction.
    fn pastes_test_file(&self, slot: u32) -> bool {
        self.file(slot).includes.iter().any(|&target| {
            self.slot_of(target).is_some_and(|included| {
                let symbols = &self.file(included).symbols;
                symbols.first().is_some_and(|symbol| symbol.flags.is_test())
            })
        })
    }

    pub(crate) fn sites_into(&self, key: Str, sites: &mut Vec<Site>) {
        for &slot in self.sites.get(&key).into_iter().flatten() {
            self.sites_in(slot, key, sites);
        }
    }

    fn sites_in(&self, slot: u32, key: Str, sites: &mut Vec<Site>) {
        let file = self.file(slot);
        let calls = file.calls.iter().enumerate().filter(|(_, call)| {
            call.callee == key || (call.is_qualified() && self.is_listed_under(call.callee, key))
        });
        sites.extend(calls.map(|(index, _)| Site::new(slot, Entry::Call(narrow(index)))));
        let local_calls =
            file.local_calls.iter().enumerate().filter(|(_, call)| {
                self.is_listed_under(file.symbols[call.local as usize].name, key)
            });
        sites
            .extend(local_calls.map(|(index, _)| Site::new(slot, Entry::LocalCall(narrow(index)))));
    }

    fn is_listed_under(&self, callee: Str, key: Str) -> bool {
        callee == key || self.listing_key(callee) == Some(key)
    }

    pub(crate) fn listing_key(&self, name: Str) -> Option<Str> {
        let written = self.strings.resolve(name);
        match self.listed_name(written) {
            key if key.len() < written.len() => self.strings.get(key),
            _ => Some(name),
        }
    }

    /// The last name `written` spells, without the template arguments it takes.
    fn listed_name<'a>(&self, written: &'a str) -> &'a str {
        let unargued = self.unargued_name(written);
        qualified_tail(unargued).unwrap_or(unargued)
    }

    /// How many files call `name`, and how many use it otherwise, added up and shared out among the definitions of the
    /// name, whichever one each file means.
    #[must_use]
    pub fn files_per_definition(&self, name: &str) -> usize {
        self.strings.get(name).map_or(0, |name| {
            let files = listed(&self.sites, &name).len() + self.files_using(name);
            files / self.named(name).len().max(1)
        })
    }

    /// How many files record a use of `name`.
    pub(crate) fn files_using(&self, name: Str) -> usize {
        self.uses.get(&name).map_or(0, Vec::len)
    }

    pub(crate) fn uses(&self, name: Str) -> impl Iterator<Item = UseAt> + '_ {
        self.uses
            .get(&name)
            .into_iter()
            .flatten()
            .flat_map(move |&slot| {
                let uses = self.file(slot).uses.iter().enumerate();
                uses.filter(move |(_, site)| site.name == name)
                    .map(move |(index, _)| UseAt {
                        file: slot,
                        index: narrow(index),
                    })
            })
    }

    pub(crate) fn occurrences(&self, key: Str) -> &[Occurrence] {
        listed(&self.callables, &key)
    }

    pub(crate) fn package_files(&self, dir: Str) -> &[u32] {
        listed(&self.package_files, &dir)
    }

    pub(crate) fn renamed_from(&self, source_name: Str) -> &[Rename] {
        listed(&self.renamed_from, &source_name)
    }

    /// The renamings that give `name` another name, and those that rename a name they gave, each with the file that
    /// holds it.
    pub(crate) fn renamed_in(&self, name: Str) -> Vec<Rename> {
        let mut renames = Vec::new();
        let mut sources = vec![name];
        let mut seen: HashSet<Str, FixedState> = HashSet::default();
        seen.insert(name);
        let mut next = 0;
        while let Some(&source) = sources.get(next) {
            next += 1;
            for &rename in self.renamed_from(source) {
                renames.push(rename);
                sources.extend(seen.insert(rename.local_name).then_some(rename.local_name));
            }
        }
        renames
    }

    pub(crate) fn slot_of(&self, path: Str) -> Option<u32> {
        self.by_path.get(&path).copied()
    }

    pub(crate) fn parenting_files(&self, name: Str) -> &[u32] {
        listed(&self.parented, &name)
    }

    pub(crate) fn is_spelled(&self, name: Str) -> bool {
        self.uses.contains_key(&name)
            || self.renamed_from.contains_key(&name)
            || self.listing_key(name).is_some_and(|key| {
                self.sites.contains_key(&key) || self.named_at_file_scope.contains_key(&key)
            })
    }

    pub(crate) fn named_at_file_scope(&self, key: Str) -> &[u32] {
        listed(&self.named_at_file_scope, &key)
    }

    /// Whether a file's top level pastes the body named `body` in by `filter`.
    pub(crate) fn pastes(&self, body: Str, filter: &str) -> bool {
        let spelled = format!("{}@{filter}", self.strings.resolve(body));
        (self.strings.get(&spelled)).is_some_and(|key| !self.named_at_file_scope(key).is_empty())
    }

    /// The filters by which file top levels paste the body named `body` in.
    pub(crate) fn filters_pasting(&self, body: Str) -> impl Iterator<Item = &str> {
        let name = self.strings.resolve(body);
        (self.named_at_file_scope(body).iter())
            .flat_map(|&file| self.file(file).file_scope_names.iter())
            .filter_map(move |&(held, _)| {
                (self.strings.resolve(held).strip_prefix(name)?).strip_prefix('@')
            })
    }

    pub(crate) fn file_slots(&self) -> impl Iterator<Item = u32> + '_ {
        self.by_path.values().copied()
    }

    /// The files whose includes name the file at `slot`, and those whose imports name a definition of it, a file once
    /// for each name.
    pub(crate) fn includers_of(&self, slot: u32) -> impl Iterator<Item = u32> + '_ {
        let file = self.file(slot);
        let names = if self.imported_by.is_empty() {
            Vec::new()
        } else {
            distinct(file.symbols.iter().map(|symbol| symbol.qualified_name))
        };
        let importers = names.into_iter().flat_map(move |name| {
            (listed(&self.imported_by, &name).iter().copied()).filter(move |&importer| {
                importer != slot && self.files_defining(name, importer).any(|held| held == slot)
            })
        });
        (listed(&self.included_by, &file.path).iter().copied()).chain(importers)
    }

    /// The files that the file at `slot` includes, and those that define what its imports name, some more than once.
    pub(crate) fn included(&self, slot: u32) -> impl Iterator<Item = u32> + '_ {
        let defining = (self.imported_names(slot))
            .flat_map(move |name| self.files_defining(name, slot))
            .filter(move |&defining| defining != slot);
        (self
            .file(slot)
            .includes
            .iter()
            .filter_map(|&path| self.slot_of(path)))
        .chain(defining)
    }

    /// The qualified names that the imports of the file at `slot` write, a package imported whole among them, under
    /// [`FreeFunctions::Imported`].
    fn imported_names(&self, slot: u32) -> impl Iterator<Item = Str> + '_ {
        let are_written = matches!(self.conventions.free_functions, FreeFunctions::Imported(_));
        (self.file(slot).bindings.iter())
            .filter(move |binding| {
                are_written
                    && binding.target_dir.is_none()
                    && (binding.alias).is_some_and(|alias| self.strings.resolve(alias) == ".")
            })
            .map(|binding| binding.last_segment)
    }

    /// The files that define `name`, a qualified name: of several, those that share the most directories with the file
    /// at `slot`, a file once for each of its definitions.
    fn files_defining(&self, name: Str, slot: u32) -> impl Iterator<Item = u32> + '_ {
        let named = self.named_as(last_segment(self.strings.resolve(name)));
        let defined = (named.iter().copied()).filter(|&at| self.sym(at).qualified_name == name);
        (self.nearest(slot, defined.collect()).into_iter()).map(|at| at.file)
    }

    // constraint: the extraction finds the file of a type by the type's name, and a Kotlin file takes its package from
    // its header alone, Kotlin specification `packages.md`:17-21, so a file of any name may declare the type
    /// The files that define the type that `binding`, an import of the file at `slot`, names where the extraction found
    /// no file for it, as [`Self::files_defining`] gives them; a type that the import renames has none.
    pub(crate) fn files_of_type(&self, slot: u32, binding: StoredBinding) -> Vec<u32> {
        if binding.target_dir.is_some() || binding.alias.is_some() {
            return Vec::new();
        }
        let name = self.strings.resolve(binding.last_segment);
        (self.imported_names(slot))
            .find(|&written| last_segment(self.strings.resolve(written)) == name)
            .map_or_else(Vec::new, |written| {
                distinct(self.files_defining(written, slot))
            })
    }

    /// Of `defined`, the definitions in the files that share the most directories from the root with that at `slot`.
    pub(crate) fn nearest(&self, slot: u32, mut defined: Vec<SymbolAt>) -> Vec<SymbolAt> {
        let dir = |slot: u32| self.strings.resolve(self.file(slot).dir);
        let shared = |at: &SymbolAt| path::shared_segments(dir(slot), dir(at.file));
        let most = defined.iter().map(shared).max();
        defined.retain(|at| Some(shared(at)) == most);
        defined
    }

    /// The files of this graph whose includes name the file at `path`, which the graph need not hold, as a file of
    /// another language, in path order.
    #[must_use]
    pub fn direct_includers(&self, path: &str) -> Vec<&str> {
        let Some(target) = self.strings.get(path) else {
            return Vec::new();
        };
        let mut includers = listed(&self.included_by, &target).to_vec();
        includers.sort_unstable_by_key(|&slot| self.path_rank(slot));
        (includers.into_iter())
            .map(|slot| self.strings.resolve(self.file(slot).path))
            .collect()
    }

    /// The file at `path` and every file of this graph that it reaches through includes, in no order: under
    /// [`NamespaceTypes::Enclosing`](kartta_lang::NamespaceTypes::Enclosing) those it includes itself, as a C# using
    /// directive is not transitive. Empty when the graph does not hold it.
    #[must_use]
    pub fn reached_through_includes(&self, path: &str) -> Vec<&str> {
        let Some(from) = (self.strings.get(path)).and_then(|path| self.slot_of(path)) else {
            return Vec::new();
        };
        (Cascade::new(self).closure(from).iter())
            .map(|&slot| self.strings.resolve(self.file(slot).path))
            .collect()
    }

    #[expect(
        clippy::expect_used,
        reason = "every index names only the files the graph holds, and a slot is vacant only between a removal \
                  and the next insert"
    )]
    pub(crate) fn file(&self, slot: u32) -> &StoredFile {
        self.files[slot as usize]
            .as_ref()
            .expect("an index names a file the graph holds")
    }

    pub(crate) fn sym(&self, at: SymbolAt) -> &StoredSymbol {
        &self.file(at.file).symbols[at.index as usize]
    }

    pub(crate) fn qualifier(&self, at: SymbolAt) -> Option<&str> {
        let symbol = self.sym(at);
        self.strings
            .resolve(symbol.qualified_name)
            .strip_suffix(self.strings.resolve(symbol.name))
    }

    pub(crate) fn enclosing_scope(&self, at: SymbolAt, separator: &str) -> Option<&str> {
        self.qualifier(at)?.strip_suffix(separator)
    }

    pub(crate) fn path_rank(&self, slot: u32) -> u64 {
        self.order.rank(slot)
    }

    pub(crate) fn order_of(&self, at: SymbolAt) -> (u64, u32, u32) {
        (self.path_rank(at.file), self.sym(at).line, at.index)
    }

    pub(crate) fn definition_at(&self, at: SymbolAt) -> Definition<'_> {
        let (slot, symbol) = (at.file, self.sym(at));
        Definition {
            name: self.strings.resolve(symbol.name),
            qualified_name: self.strings.resolve(symbol.qualified_name),
            owner: symbol.owner.map(|owner| self.strings.resolve(owner)),
            kind: symbol.kind,
            file: self.strings.resolve(self.file(slot).path),
            position: at.index,
            line: symbol.line,
            end_line: symbol.end_line.max(symbol.line),
            signature: symbol
                .signature
                .map(|signature| self.strings.resolve(signature)),
            exported: symbol.exported(),
            flags: self.flags(at),
        }
    }

    /// The flags of the symbol at `at`, test code too when its file is a test module.
    pub(crate) fn flags(&self, at: SymbolAt) -> SymbolFlags {
        self.flags_in(at.file, self.sym(at).flags)
    }

    fn flags_in(&self, slot: u32, flags: SymbolFlags) -> SymbolFlags {
        if self.is_test_module(slot) {
            flags.with_test(true)
        } else {
            flags
        }
    }

    fn is_test_module(&self, slot: u32) -> bool {
        !self.test_included_by.is_empty()
            && self
                .test_modules
                .get_or_init(|| self.find_test_modules())
                .contains(&slot)
    }

    // constraint: a file is a test module when every file that includes it pulls it in as one or is a test module
    // itself, since a module that code outside the tests reaches is compiled outside them; where includes paste text,
    // a file must also paste in a test file, since a library's interface that only its tests include in the tree
    // reaches consumers outside it, and the source implementing such a header does not count against it and follows it
    fn find_test_modules(&self) -> HashSet<u32, FixedState> {
        let pasted = self.conventions.include_reach == IncludeReach::Transitive;
        let mut modules = HashSet::default();
        let mut pending: Vec<Str> = self.test_included_by.keys().copied().collect();
        while let Some(path) = pending.pop() {
            let Some(slot) = self.slot_of(path) else {
                continue;
            };
            let Some(includers) = self.included_by.get(&path) else {
                continue;
            };
            let test_includers = listed(&self.test_included_by, &path);
            let is_source = |includer: u32| pasted && self.is_source_of(includer, path);
            let in_tests_only = includers.iter().all(|includer| {
                test_includers.contains(includer)
                    || modules.contains(includer)
                    || is_source(*includer)
            });
            if in_tests_only && (!pasted || self.pastes_test_file(slot)) && modules.insert(slot) {
                pending.extend_from_slice(&self.file(slot).includes);
                modules.extend(
                    includers
                        .iter()
                        .copied()
                        .filter(|&includer| is_source(includer)),
                );
            }
        }
        modules
    }

    // constraint: an include pastes a header's text into the file that includes it (C++ draft
    // `source/preprocessor.tex`:711, [cpp.include]), so a header compiles as the language of each source that reaches
    // it, and one that no source reaches, as a library's interface its tree does not use, shows none
    /// Whether no call of the file at `slot` names a type: the file is a source of
    /// [`Conventions::type_free_sources`](kartta_lang::Conventions), or a file that such sources reach through
    /// includes and no C++ source does.
    pub(crate) fn names_no_type(&self, slot: u32) -> bool {
        let sources = self.conventions.type_free_sources;
        if sources.is_empty() {
            return false;
        }
        let path = self.strings.resolve(self.file(slot).path);
        path::has_extension(path, sources)
            || self
                .type_free_headers
                .get_or_init(|| {
                    let mut headers = self.pasted_from(|path| path::has_extension(path, sources));
                    if !headers.is_empty() {
                        let cpp = self.pasted_from(scalar::names_cpp_source);
                        headers.retain(|slot| !cpp.contains(slot));
                    }
                    headers
                })
                .contains(&slot)
    }

    /// The files whose path `is_source` admits, and every file they reach through includes.
    fn pasted_from(&self, is_source: impl Fn(&str) -> bool) -> HashSet<u32, FixedState> {
        let mut files: HashSet<u32, FixedState> = (self.by_path.iter())
            .filter(|&(&path, _)| is_source(self.strings.resolve(path)))
            .map(|(_, &slot)| slot)
            .collect();
        let mut pending: Vec<u32> = files.iter().copied().collect();
        while let Some(slot) = pending.pop() {
            let includes = self.file(slot).includes.iter();
            pending.extend(
                includes
                    .filter_map(|&target| self.slot_of(target))
                    .filter(|&included| files.insert(included)),
            );
        }
        files
    }

    fn place_in_path_order(&mut self, slot: u32, path: &str) {
        let (files, strings) = (&self.files, &self.strings);
        self.order.insert(slot, |held| {
            files[held as usize]
                .as_ref()
                .is_some_and(|file| tree_order(strings.resolve(file.path), path) == Ordering::Less)
        });
    }

    // constraint: the files of one package arrive with one shared list, so a package's list is split once, and again
    // only when a file brings another
    fn note_built_with(&mut self, package: Str, dependencies: &Arc<str>) {
        if (self.built_with.get(&package))
            .is_some_and(|(read, _)| Arc::ptr_eq(read, dependencies) || read == dependencies)
        {
            return;
        }
        let mut reached: Vec<Str> = (dependencies.lines())
            .map(|manifest| self.strings.intern(manifest))
            .collect();
        reached.sort_unstable();
        (self.built_with).insert(package, (Arc::clone(dependencies), reached.into()));
    }

    /// Whether another file reaches the top-level definitions of the file at `slot` only through what it exports.
    pub(crate) fn exports_only(&self, slot: u32) -> bool {
        self.exports_only.contains(&slot)
    }

    /// The spellings a bare name takes through the language's library namespace in the file at `slot`, each with the
    /// line of its declaration and the last line it holds to, in the order the file writes them.
    pub(crate) fn library_uses(&self, slot: u32) -> &[HeldLibraryUse] {
        self.library_uses.get(&slot).map_or(&[], |held| held)
    }

    pub(crate) fn build_constraint(&self, slot: u32) -> Option<&str> {
        let constraint = self.build_constraints.get(&slot)?;
        Some(self.strings.resolve(*constraint))
    }

    /// The packages the files of `package` are built with, sorted, where their extraction lists them.
    pub(crate) fn built_with(&self, package: Str) -> Option<&[Str]> {
        (self.built_with.get(&package)).map(|(_, reached)| &reached[..])
    }

    fn store(&mut self, path: Str, extraction: &Extraction) -> StoredFile {
        let dir = path::dir(&extraction.file);
        let symbols: Box<[StoredSymbol]> = extraction
            .symbols
            .iter()
            .map(|symbol| self.store_symbol(symbol))
            .collect();
        let (calls, argument_types) = self.store_calls(extraction);
        let parameter_types = (extraction.symbols.iter().enumerate())
            .filter_map(|(at, symbol)| {
                let types = symbol.parameter_types.as_deref()?;
                Some((u32::try_from(at).ok()?, self.strings.intern(types)))
            })
            .collect();

        StoredFile {
            path,
            dir: self.strings.intern(dir),
            parent_dir: self.strings.intern(path::dir(dir)),
            package: extraction
                .package
                .as_deref()
                .map(|package| self.strings.intern(package)),
            parents: self.store_parents(&extraction.symbols),
            value_types: self.store_value_types(&extraction.symbols),
            locals: locals(extraction),
            callables: self.store_callables(extraction),
            folded: folded(extraction),
            calls,
            argument_types,
            parameter_types,
            file_scope_names: self.store_file_scope_names(extraction),
            local_calls: local_calls(extraction),
            uses: self.store_uses(extraction),
            includes: self.store_includes(path, extraction),
            re_exports: self.store_re_exports(extraction),
            bindings: self.store_bindings(extraction),
            assertions: self.store_assertions(extraction),
            symbols,
            words: OnceLock::new(),
        }
    }

    fn store_impl_sites<'e>(
        &mut self,
        sites: impl Iterator<Item = (&'e str, Option<&'e str>, u32)>,
    ) -> Box<[StoredImplSite]> {
        sites
            .map(|(interface, interface_file, line)| StoredImplSite {
                interface: self.strings.intern(interface),
                interface_file: interface_file.map(|file| self.strings.intern(file)),
                line,
            })
            .collect()
    }

    fn store_registrations(&mut self, extraction: &Extraction) -> Box<[StoredRegistration]> {
        (extraction.registrations.iter())
            .map(|registration| StoredRegistration {
                site_of: registration.site_of.0,
                type_name: self.strings.intern(&registration.type_name),
                interface: self.strings.intern(&registration.interface),
                line: registration.line,
            })
            .collect()
    }

    /// Each blanket impl the graph holds, with the slot of its file.
    pub(crate) fn blanket_impls(&self) -> impl Iterator<Item = (u32, &StoredImplSite)> {
        each_site(&self.blanket_impls)
    }

    /// Each impl for a type outside the tree the graph holds, with the slot of its file.
    pub(crate) fn outside_type_impls(&self) -> impl Iterator<Item = (u32, &StoredImplSite)> {
        each_site(&self.outside_type_impls)
    }

    /// Each registration the graph holds, with the slot of its file.
    pub(crate) fn registrations(&self) -> impl Iterator<Item = (u32, &StoredRegistration)> {
        (self.registrations.iter())
            .flat_map(|(&slot, held)| held.iter().map(move |registration| (slot, registration)))
    }

    fn store_assertions(&mut self, extraction: &Extraction) -> Box<[StoredAssertion]> {
        extraction
            .assertions
            .iter()
            .map(|assertion| StoredAssertion {
                type_name: self.strings.intern(&assertion.type_name),
                interface: self.strings.intern(&assertion.interface),
                type_file: (assertion.type_file.as_deref()).map(|file| self.strings.intern(file)),
                interface_file: (assertion.interface_file.as_deref())
                    .map(|file| self.strings.intern(file)),
            })
            .collect()
    }

    fn store_symbol(&mut self, symbol: &Symbol) -> StoredSymbol {
        StoredSymbol {
            name: self.strings.intern(&symbol.name),
            qualified_name: self.strings.intern(&symbol.qualified_name),
            owner: symbol
                .owner
                .as_deref()
                .map(|owner| self.strings.intern(owner)),
            signature: symbol
                .signature
                .as_deref()
                .map(|signature| self.strings.intern(signature)),
            line: symbol.line,
            end_line: symbol.end_line,
            kind: symbol.kind,
            flags: symbol.flags,
            exported_and_fewest_arguments: StoredSymbol::with_export_mark(
                symbol.fewest_arguments,
                symbol.exported,
            ),
            most_arguments: symbol.most_arguments,
        }
    }

    fn written_from_root<'a>(&self, written: &'a str) -> Option<&'a str> {
        let spells_chains_as_cpp = self.conventions.receivers == Receivers::FieldChains;
        let separator =
            (self.conventions.scope_separator).or_else(|| spells_chains_as_cpp.then_some("::"))?;
        self.conventions
            .owner_chain_separator
            .is_none()
            .then(|| written.strip_prefix(separator))
            .flatten()
    }

    /// `written` without the template arguments its last name takes, where the language joins scopes with a separator,
    /// as the qualified name of a definition leaves them out; `written` itself elsewhere.
    fn unargued_name<'a>(&self, written: &'a str) -> &'a str {
        if self.conventions.scope_separator.is_some() {
            without_own_arguments(written)
        } else {
            written
        }
    }

    /// What `callee` names without the template arguments its names take, where one takes some.
    pub(crate) fn unargued_callee(&self, callee: Str) -> Option<Str> {
        let written = self.strings.resolve(callee);
        let name = self.qualified_spelling(written);
        (name.len() < written.len())
            .then(|| self.strings.get(&name))
            .flatten()
    }

    /// `written` without the template arguments its names take, where the language joins scopes with a separator, as
    /// the qualified name of a definition leaves them out; `written` itself elsewhere.
    fn qualified_spelling<'a>(&self, written: &'a str) -> Cow<'a, str> {
        if self.conventions.scope_separator.is_some() {
            without_arguments(written)
        } else {
            Cow::Borrowed(written)
        }
    }

    /// The owner a receiver on a class spells before the text [`NamedMemberCalls::OnWrittenClasses`] names, else before
    /// the language's class member separator, else, under [`Receivers::InheritedFields`] in a language that sets no
    /// such separator, before `::`. Empty where the receiver names no owner, and `None` for a receiver on anything
    /// else.
    pub(crate) fn class_named<'a>(&self, receiver: &'a str) -> Option<&'a str> {
        let ending = match self.conventions.named_member_calls {
            NamedMemberCalls::OnWrittenClasses(ending) => Some(ending),
            _ => (self.conventions.class_member_separator).or_else(|| {
                (self.conventions.receivers == Receivers::InheritedFields).then_some("::")
            }),
        };
        receiver.strip_suffix(ending?)
    }

    fn store_parents(&mut self, symbols: &[Symbol]) -> Box<[Parent]> {
        let all_from_root = self.conventions.parent_spelling == ParentSpelling::FromRoot;
        let mut parents = Vec::new();
        for (index, symbol) in symbols.iter().enumerate() {
            for written in &symbol.parents {
                let rooted = self.written_from_root(written);
                parents.push(Parent {
                    symbol: narrow(index),
                    written: self.strings.intern(rooted.unwrap_or(written)),
                    written_from_root: all_from_root || rooted.is_some(),
                });
            }
        }
        parents.into_boxed_slice()
    }

    fn store_value_types(&mut self, symbols: &[Symbol]) -> Box<[ValueTypes]> {
        symbols
            .iter()
            .enumerate()
            .filter(|(_, symbol)| !symbol.value_types.is_empty())
            .map(|(index, symbol)| {
                let types = symbol.value_types.join(VALUE_TYPE_SEPARATOR);
                self.intern_types_of_a_union(types.trim_start_matches('?'));
                ValueTypes {
                    symbol: narrow(index),
                    types: self.strings.intern(&types),
                }
            })
            .collect()
    }

    /// Interns `spelled` and the name of each type it names where it spells a union under [`Receivers::ReturnPaths`],
    /// as the cascade looks up both.
    fn intern_types_of_a_union(&mut self, spelled: &str) {
        if self.conventions.receivers == Receivers::ReturnPaths && spelled.starts_with('|') {
            self.strings.intern(spelled);
            for name in types_of(spelled) {
                self.strings.intern(name.trim_start_matches('?'));
            }
        }
    }

    /// Interns what the graph looks the owner of a use up by: the path up to the field it ends at, `Holder` of
    /// `Holder::.sure`, and the types of a union.
    fn intern_owner_of_a_use(&mut self, path: &str) {
        let owner = path.rsplit_once("::.").map_or(path, |(owner, _)| {
            self.strings.intern(owner);
            owner
        });
        self.intern_types_of_a_union(owner);
    }

    fn store_callables(&mut self, extraction: &Extraction) -> Box<[StoredCallable]> {
        let mut callables: Vec<StoredCallable> = extraction
            .callables
            .iter()
            .map(|callable| StoredCallable {
                symbol: callable.symbol.0,
                key: self.strings.intern(&callable.key),
                role: callable.role,
            })
            .collect();
        callables.sort_by_key(|callable| callable.symbol);
        callables.into_boxed_slice()
    }

    // constraint: a stored call keeps its caller in the bits its marks leave, so a call inside a definition past the
    // `StoredCall::CALLERS`th of its file is not kept
    fn store_calls(&mut self, extraction: &Extraction) -> (Box<[StoredCall]>, TypeTexts) {
        let fields = self.conventions.receivers == Receivers::InheritedFields;
        let return_paths = fields || self.conventions.receivers == Receivers::ReturnPaths;
        let returned_instances =
            matches!(self.conventions.receivers, Receivers::ReturnedInstances(_));
        let typed = matches!(self.conventions.declared_types, DeclaredTypes::Nominal(_));
        let mut written: Vec<_> = (extraction.calls.iter())
            .filter(|call| holds(extraction, call.site_of) && call.site_of.0 < StoredCall::CALLERS)
            .collect();
        written.sort_by_key(|call| call.site_of.0);
        let calls = (written.iter())
            .map(|call| {
                let rooted = self.written_from_root(&call.callee);
                let callee = rooted.unwrap_or(&call.callee);
                let name = self.qualified_spelling(callee);
                if name.len() < callee.len() {
                    self.strings.intern(&name);
                }
                let receiver = call.receiver.as_deref();
                let class = receiver.and_then(|receiver| self.class_named(receiver));
                if return_paths
                    && let Some((_, value)) = receiver
                        .filter(|receiver| receiver.contains("()") || receiver.contains("::."))
                        .and_then(|path| path.split_once('|'))
                {
                    self.strings.intern(value);
                }
                if fields
                    && let Some((head, _)) = receiver.and_then(|path| path.split_once("()"))
                    && let Some((owner, _)) = head.rsplit_once("::")
                {
                    self.strings.intern(owner);
                }
                if returned_instances
                    && let Some((_, name)) =
                        receiver.and_then(|receiver| receiver.split_once("()|"))
                {
                    self.strings.intern(name);
                }
                self.intern_types_of_a_union(receiver.unwrap_or_default());
                if typed
                    && let Some((head, _)) = receiver.and_then(|receiver| receiver.split_once('<'))
                {
                    self.strings.intern(head);
                }
                let mut stored = StoredCall::new(
                    call.site_of.0,
                    self.strings.intern(callee),
                    class
                        .or(receiver)
                        .map(|receiver| self.strings.intern(receiver)),
                    (call.line, call.arguments),
                );
                if rooted.is_some() {
                    stored = stored.written_from_root();
                }
                if callee.contains(QUALIFIER_SEPARATORS) || name.len() < callee.len() {
                    stored = stored.qualified();
                }
                if class.is_some() {
                    stored = stored.on_a_class();
                }
                with_written_marks(stored, call)
            })
            .collect();
        let argument_types = self.store_argument_types(extraction, &written);
        (calls, argument_types)
    }

    /// The argument types of a file's stored calls, by their index; a call of a file that reads as C keeps none unless
    /// the file's name says it is C++ source.
    fn store_argument_types(
        &mut self,
        extraction: &Extraction,
        written: &[&kartta_lang::CallRef],
    ) -> TypeTexts {
        let cpp_source = scalar::names_cpp_source(&extraction.file);
        (written.iter().enumerate())
            .filter_map(|(at, call)| {
                let text = call.argument_types.as_deref()?;
                let arguments = match text.strip_prefix(scalar::READ_AS_C) {
                    Some(_) if !cpp_source => return None,
                    Some(arguments) => arguments,
                    None => text,
                };
                Some((u32::try_from(at).ok()?, self.strings.intern(arguments)))
            })
            .collect()
    }

    fn store_file_scope_names(&mut self, extraction: &Extraction) -> Box<[(Str, u32)]> {
        let mut keys = Vec::new();
        for call in &extraction.calls {
            if holds(extraction, call.site_of) {
                continue;
            }
            let callee = self.written_from_root(&call.callee).unwrap_or(&call.callee);
            let callee = self.strings.intern(callee);
            keys.push((self.intern_listing_key(callee), call.line));
        }
        for site in &extraction.uses {
            if !holds(extraction, site.site_of) {
                keys.push((self.strings.intern(&site.name), site.line));
            }
        }
        keys.sort_unstable();
        keys.dedup_by_key(|&mut (key, _)| key);
        keys.into_boxed_slice()
    }

    // constraint: a stored use keeps its site in the bits its marks leave, so a use inside a definition past the
    // `StoredUse::SITES`th of its file is not kept
    fn store_uses(&mut self, extraction: &Extraction) -> Box<[StoredUse]> {
        extraction
            .uses
            .iter()
            .filter(|site| holds(extraction, site.site_of) && site.site_of.0 < StoredUse::SITES)
            .map(|site| {
                let receiver = match &site.receiver {
                    Receiver::Bare => UseReceiver::Bare,
                    Receiver::Qualifier(qualifier) => {
                        UseReceiver::Qualifier(self.strings.intern(qualifier))
                    }
                    Receiver::Own => UseReceiver::Own,
                    Receiver::Path(path) => {
                        self.intern_owner_of_a_use(path);
                        UseReceiver::Path((!path.is_empty()).then(|| self.strings.intern(path)))
                    }
                    _ => UseReceiver::Path(None),
                };
                let name = self.strings.intern(&site.name);
                StoredUse::new(
                    site.site_of.0,
                    (name, receiver),
                    site.access,
                    (site.line, site.in_closure),
                )
                .held_by(site.accessor)
            })
            .collect()
    }

    fn store_includes(&mut self, path: Str, extraction: &Extraction) -> Box<[Str]> {
        let includes = extraction
            .includes
            .iter()
            .map(|include| self.strings.intern(&include.target))
            .filter(|&target| target != path);
        distinct(includes).into_boxed_slice()
    }

    fn store_re_exports(&mut self, extraction: &Extraction) -> Box<[StoredReExport]> {
        extraction
            .re_exports
            .iter()
            .map(|re_export| StoredReExport {
                local_name: self.strings.intern(&re_export.local_name),
                source_name: self.strings.intern(&re_export.source_name),
                source_file: re_export
                    .source_file
                    .as_deref()
                    .map(|file| self.strings.intern(file)),
            })
            .collect()
    }

    fn store_bindings(&mut self, extraction: &Extraction) -> Box<[StoredBinding]> {
        (extraction.bindings.iter())
            .filter(|binding| binding.scope.is_none())
            .map(|binding| self.store_binding(binding))
            .collect()
    }

    fn hold_symbols(&mut self, slot: u32, extraction: &Extraction) {
        if extraction.held_symbols.is_empty() {
            return;
        }
        let held = (extraction.held_symbols.iter())
            .map(|held| Local {
                symbol: held.symbol.0,
                holder: held.holder.unwrap_or(held.symbol).0,
            })
            .collect();
        self.held_symbols.insert(slot, held);
    }

    fn hold_local_bindings(&mut self, slot: u32, extraction: &Extraction) {
        let held: Box<[LocalBinding]> = (extraction.bindings.iter())
            .filter_map(|binding| Some((binding.scope?.0, self.store_binding(binding))))
            .collect();
        if !held.is_empty() {
            self.local_bindings.insert(slot, held);
        }
    }

    fn store_binding(&mut self, binding: &ImportBinding) -> StoredBinding {
        StoredBinding {
            alias: binding
                .alias
                .as_deref()
                .map(|alias| self.strings.intern(alias)),
            target_dir: binding
                .target_dir
                .as_deref()
                .map(|dir| self.strings.intern(dir)),
            last_segment: self.strings.intern(&binding.last_segment),
        }
    }

    pub(crate) fn local_bindings(&self, slot: u32) -> &[LocalBinding] {
        self.local_bindings.get(&slot).map_or(&[], |held| &held[..])
    }

    /// Whether an import of the file at `slot` binds a name, in the file or in a body of it.
    pub(crate) fn has_bindings(&self, slot: u32) -> bool {
        !self.file(slot).bindings.is_empty() || self.local_bindings.contains_key(&slot)
    }

    fn index(&mut self, slot: u32) {
        for index in 0..narrow(self.file(slot).symbols.len()) {
            let at = SymbolAt { file: slot, index };
            let name = self.sym(at).name;
            let key = self.order_of(at);
            let position = self.by_name.get(&name).map_or(0, |held| match held.last() {
                Some(&last) if self.order_of(last) > key => {
                    held.partition_point(|&other| self.order_of(other) < key)
                }
                _ => held.len(),
            });
            self.by_name.entry(name).or_default().insert(position, at);
        }
        for at in 0..self.file(slot).callables.len() {
            let callable = self.file(slot).callables[at];
            let at = SymbolAt::new(slot, callable.symbol);
            let occurrence = Occurrence {
                at,
                role: callable.role,
            };
            self.callables
                .entry(callable.key)
                .or_default()
                .push(occurrence);
        }
        for name in distinct(self.file(slot).uses.iter().map(|site| site.name)) {
            self.uses.entry(name).or_default().push(slot);
        }
        for at in 0..self.file(slot).re_exports.len() {
            let re_export = self.file(slot).re_exports[at];
            if re_export.local_name != re_export.source_name {
                let rename = Rename {
                    file: slot,
                    local_name: re_export.local_name,
                };
                let renames = self.renamed_from.entry(re_export.source_name).or_default();
                renames.push(rename);
            }
        }
        let local = self.local_bindings(slot).iter().map(|&(_, held)| held);
        let renamed: Vec<(Str, Str)> = (self.file(slot).bindings.iter().copied().chain(local))
            .filter_map(|binding| Some((binding.last_segment, self.renamed_item(binding)?)))
            .collect();
        for (source_name, local_name) in renamed {
            let rename = Rename {
                file: slot,
                local_name,
            };
            (self.renamed_from.entry(source_name).or_default()).push(rename);
        }
        self.index_sites(slot);
        for key in self.parent_keys_of(slot) {
            self.parented.entry(key).or_default().push(slot);
        }
        for at in 0..self.file(slot).includes.len() {
            let target = self.file(slot).includes[at];
            self.included_by.entry(target).or_default().push(slot);
        }
        for name in distinct(self.imported_names(slot)) {
            self.imported_by.entry(name).or_default().push(slot);
        }
        for at in 0..self.file(slot).file_scope_names.len() {
            let (key, _) = self.file(slot).file_scope_names[at];
            self.named_at_file_scope.entry(key).or_default().push(slot);
        }
        if self.conventions.directory_packages {
            self.index_package(slot);
        }
    }

    // constraint: a binding names an item under a name of its own only where its target is a module's file, as a Rust
    // `use … as` is; a directory package's alias renames a package, `.` binds no name, and `_` one in Python alone
    fn renamed_item(&self, binding: StoredBinding) -> Option<Str> {
        let alias = binding.alias?;
        let binds_a_name = match self.strings.resolve(alias) {
            "." => false,
            "_" => matches!(self.conventions.module_members, ModuleMembers::Reached(_)),
            _ => true,
        };
        (binding.target_dir.is_some()
            && alias != binding.last_segment
            && !self.conventions.directory_packages
            && binds_a_name)
            .then_some(alias)
    }

    fn index_sites(&mut self, slot: u32) {
        for key in self.site_keys_of(slot) {
            self.sites.entry(key).or_default().push(slot);
        }
    }

    fn site_keys_of(&mut self, slot: u32) -> Vec<Str> {
        let file = self.file(slot);
        let callees = distinct(
            file.calls.iter().map(|call| call.callee).chain(
                file.local_calls
                    .iter()
                    .map(|call| file.symbols[call.local as usize].name),
            ),
        );
        distinct(
            callees
                .into_iter()
                .map(|callee| self.intern_listing_key(callee)),
        )
    }

    fn parent_keys_of(&mut self, slot: u32) -> Vec<Str> {
        let mut keys = Vec::new();
        for at in 0..self.file(slot).parents.len() {
            let written = self.file(slot).parents[at].written;
            keys.push(self.intern_listing_key(written));
        }
        for at in 0..self.file(slot).assertions.len() {
            let interface = self.file(slot).assertions[at].interface;
            keys.push(self.intern_listing_key(interface));
        }
        distinct(keys)
    }

    fn intern_listing_key(&mut self, written: Str) -> Str {
        if let Some(key) = self.listing_key(written) {
            return key;
        }
        let last = self.listed_name(self.strings.resolve(written)).to_owned();
        self.strings.intern(&last)
    }

    fn index_package(&mut self, slot: u32) {
        let dir = self.file(slot).dir;
        let rank = self.path_rank(slot);
        let position = self.package_files.get(&dir).map_or(0, |files| {
            files.partition_point(|&held| self.path_rank(held) < rank)
        });
        self.package_files
            .entry(dir)
            .or_default()
            .insert(position, slot);
    }

    fn forget(&mut self, slot: u32) {
        let site_keys = self.site_keys_of(slot);
        let parent_keys = self.parent_keys_of(slot);
        let imported_names = distinct(self.imported_names(slot));
        let Some(file) = self.files[slot as usize].take() else {
            return;
        };
        self.build_constraints.remove(&slot);
        self.exports_only.remove(&slot);
        self.blanket_impls.remove(&slot);
        self.outside_type_impls.remove(&slot);
        self.registrations.remove(&slot);
        let local_bindings = self.local_bindings.remove(&slot).unwrap_or_default();
        self.library_uses.remove(&slot);
        self.held_symbols.remove(&slot);
        for key in parent_keys {
            unlist(&mut self.parented, key, |&held| held != slot);
        }

        for name in distinct(file.symbols.iter().map(|symbol| symbol.name)) {
            unlist(&mut self.by_name, name, |at| at.file != slot);
        }
        for key in site_keys {
            unlist(&mut self.sites, key, |&held| held != slot);
        }
        for name in distinct(file.uses.iter().map(|site| site.name)) {
            unlist(&mut self.uses, name, |&held| held != slot);
        }
        for callable in &file.callables {
            unlist(&mut self.callables, callable.key, |occurrence| {
                occurrence.at.file != slot
            });
        }
        for re_export in &file.re_exports {
            unlist(&mut self.renamed_from, re_export.source_name, |rename| {
                rename.file != slot
            });
        }
        let local = local_bindings.iter().map(|(_, binding)| binding);
        let renamed = (file.bindings.iter().chain(local)).filter(|binding| binding.alias.is_some());
        for name in distinct(renamed.map(|binding| binding.last_segment)) {
            unlist(&mut self.renamed_from, name, |rename| rename.file != slot);
        }
        unlist(&mut self.package_files, file.dir, |&held| held != slot);
        for &target in &file.includes {
            unlist(&mut self.included_by, target, |&held| held != slot);
            unlist(&mut self.test_included_by, target, |&held| held != slot);
        }
        for name in imported_names {
            unlist(&mut self.imported_by, name, |&held| held != slot);
        }
        for &(key, _) in &file.file_scope_names {
            unlist(&mut self.named_at_file_scope, key, |&held| held != slot);
        }
        self.symbols -= file.symbols.len();
    }
}

pub(crate) fn listed<'a, K: Eq + Hash, T>(
    index: &'a HashMap<K, Vec<T>, FixedState>,
    key: &K,
) -> &'a [T] {
    index.get(key).map_or(&[], Vec::as_slice)
}

fn each_site(
    held: &HashMap<u32, Box<[StoredImplSite]>, FixedState>,
) -> impl Iterator<Item = (u32, &StoredImplSite)> {
    (held.iter()).flat_map(|(&slot, held)| held.iter().map(move |site| (slot, site)))
}

pub(crate) fn distinct<T: Ord>(items: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut items: Vec<T> = items.into_iter().collect();
    items.sort_unstable();
    items.dedup();
    items
}

pub(crate) fn agree<K: Eq + Hash, V: PartialEq>(
    held: &mut HashMap<K, Option<V>, FixedState>,
    key: K,
    value: Option<V>,
) {
    held.entry(key)
        .and_modify(|one| {
            if *one != value {
                *one = None;
            }
        })
        .or_insert(value);
}

pub(crate) fn keep_first<T>(
    items: &mut Vec<T>,
    limit: usize,
    mut order: impl FnMut(&T, &T) -> Ordering,
) {
    if limit < items.len() {
        if let Some(last) = limit.checked_sub(1) {
            items.select_nth_unstable_by(last, &mut order);
        }
        items.truncate(limit);
    }
}

pub(crate) fn last_segment(written: &str) -> &str {
    written
        .rsplit(QUALIFIER_SEPARATORS)
        .next()
        .unwrap_or(written)
}

/// The parts of `written` after each of its separators, the shortest first: the names a qualified name can end with.
pub(crate) fn tails(written: &str) -> impl Iterator<Item = &str> {
    written
        .rmatch_indices(QUALIFIER_SEPARATORS)
        .map(move |(at, separator)| &written[at + separator.len()..])
}

/// The items of `first`, or those of `otherwise` where `first` yields none.
pub(crate) fn or_if_none<T>(
    mut first: impl Iterator<Item = T>,
    mut otherwise: impl Iterator<Item = T>,
) -> impl Iterator<Item = T> {
    let mut found = false;
    std::iter::from_fn(move || {
        if let Some(item) = first.next() {
            found = true;
            return Some(item);
        }
        if found { None } else { otherwise.next() }
    })
}

fn qualified_tail(written: &str) -> Option<&str> {
    let last = last_segment(written);
    if !last.is_empty() {
        return (last.len() < written.len()).then_some(last);
    }
    let trimmed = written.trim_end_matches(QUALIFIER_SEPARATORS);
    let last = last_segment(trimmed);
    (!last.is_empty() && last.len() < trimmed.len()).then(|| &written[trimmed.len() - last.len()..])
}

fn boxes<T>(table: &HashMap<u32, Box<[T]>, FixedState>) -> usize {
    table.allocation_size()
        + (table.values())
            .map(|held| size_of_val(&**held))
            .sum::<usize>()
}

fn lists<K: Eq + Hash, T>(table: &HashMap<K, Vec<T>, FixedState>) -> usize {
    table.allocation_size()
        + table
            .values()
            .map(|list| list.capacity() * size_of::<T>())
            .sum::<usize>()
}

// constraint: an `Arc<str>` is one block, its two counts before the text, padded to the counts' alignment, and
// packages can share one, so each block counts once
fn arcs_once<'a>(texts: impl Iterator<Item = &'a Arc<str>>) -> usize {
    let mut blocks: Vec<(usize, usize)> = texts
        .map(|text| {
            let bytes = (2 * size_of::<usize>() + text.len()).next_multiple_of(align_of::<usize>());
            (Arc::as_ptr(text).cast::<u8>().addr(), bytes)
        })
        .collect();
    blocks.sort_unstable();
    blocks.dedup();
    blocks.iter().map(|&(_, bytes)| bytes).sum()
}

fn unlist<T>(index: &mut HashMap<Str, Vec<T>, FixedState>, key: Str, keep: impl FnMut(&T) -> bool) {
    let Some(held) = index.get_mut(&key) else {
        return;
    };
    held.retain(keep);
    if held.is_empty() {
        index.remove(&key);
    }
}

fn locals(extraction: &Extraction) -> Box<[Local]> {
    let mut is_local = vec![false; extraction.symbols.len()];
    for local in &extraction.local_symbols {
        if let Some(slot) = is_local.get_mut(local.0 as usize) {
            *slot = true;
        }
    }
    let mut holder = None;
    let mut locals = Vec::new();
    for (index, &local) in is_local.iter().enumerate() {
        let index = narrow(index);
        if local {
            locals.push(Local {
                symbol: index,
                holder: holder.unwrap_or(index),
            });
        } else {
            holder = Some(index);
        }
    }
    locals.into_boxed_slice()
}

fn folded(extraction: &Extraction) -> Box<[Folded]> {
    let mut folded: Vec<Folded> = extraction
        .folded_declarations
        .iter()
        .map(|folded| Folded {
            definition: folded.definition.0,
            line: folded.line,
        })
        .collect();
    folded.sort_by_key(|folded| folded.definition);
    folded.into_boxed_slice()
}

/// `stored` with the marks of how `call` is written that the call's own record carries.
fn with_written_marks(mut stored: StoredCall, call: &kartta_lang::CallRef) -> StoredCall {
    type Mark = fn(StoredCall) -> StoredCall;
    let marks: [(bool, Mark); 8] = [
        (call.binds_apart, StoredCall::binding_apart),
        (call.calls_a_method, StoredCall::calling_a_method),
        (call.calls_a_value, StoredCall::calling_a_value),
        (call.sends_a_message, StoredCall::sending_a_message),
        (
            call.initializes_by_default,
            StoredCall::initializing_by_default,
        ),
        (call.made_by_a_container, StoredCall::by_a_container),
        (call.in_closure, StoredCall::in_a_closure),
        (call.on_an_unseen_value, StoredCall::on_an_unseen_value),
    ];
    for (set, mark) in marks {
        if set {
            stored = mark(stored);
        }
    }
    stored.held_by(call.accessor)
}

fn local_calls(extraction: &Extraction) -> Box<[StoredLocalCall]> {
    let mut local_calls: Vec<StoredLocalCall> = extraction
        .local_calls
        .iter()
        .filter(|call| holds(extraction, call.site_of) && holds(extraction, call.local))
        .map(|call| {
            StoredLocalCall::new(call.site_of.0, call.local.0, (call.line, call.in_closure))
        })
        .collect();
    local_calls.sort_by_key(|call| call.caller);
    local_calls.into_boxed_slice()
}

// constraint: `FILE_SCOPE`, the `site_of` of a site at file scope, lies past every extraction's symbols
const fn holds(extraction: &Extraction, id: SymbolId) -> bool {
    (id.0 as usize) < extraction.symbols.len()
}

pub(crate) const fn is_call_target_symbol(symbol: &StoredSymbol) -> bool {
    !matches!(symbol.kind, SymbolKind::Field | SymbolKind::EnumVariant) && !symbol.flags.is_label()
}

pub(crate) const fn is_data_kind(kind: SymbolKind) -> bool {
    matches!(
        kind,
        SymbolKind::Field | SymbolKind::Variable | SymbolKind::Constant
    )
}

/// Whether [`Graph::references`] selects a symbol of `kind`: every kind a use names, which is all but an enum's
/// variants.
#[must_use]
pub const fn is_referent(kind: SymbolKind) -> bool {
    !matches!(kind, SymbolKind::EnumVariant)
}

/// Whether [`Graph::implementations`] selects a symbol of `kind`: a class, a struct, an interface, a trait, an enum, a
/// namespace or a type alias.
#[must_use]
pub const fn is_parent(kind: SymbolKind) -> bool {
    names_as_parent(kind) || matches!(kind, SymbolKind::Enum)
}

/// Whether a parent can name a symbol of `kind`: every kind [`is_parent`] admits but an enum.
pub(crate) const fn names_as_parent(kind: SymbolKind) -> bool {
    derives(kind) || matches!(kind, SymbolKind::Namespace | SymbolKind::TypeAlias)
}

// constraint: the order of the file index, whose `/` ranks below every other byte, so the engine inserts files in this
// order and path order ties break the same way in the graph and in the index
pub(crate) fn tree_order(left: &str, right: &str) -> Ordering {
    let rank = |byte: u8| if byte == b'/' { 0 } else { u16::from(byte) + 1 };
    left.bytes().map(rank).cmp(right.bytes().map(rank))
}

const fn rank_key<'g>(
    &(at, found): &(usize, Found<'g>),
) -> (Nearness, bool, bool, &'g str, u32, usize) {
    (
        found.nearness,
        found.definition.flags.is_test(),
        found.definition.flags.is_vendored(),
        found.definition.file,
        found.definition.line,
        at,
    )
}

#[expect(
    clippy::expect_used,
    reason = "a graph holds fewer than two billion files and a file fewer than two billion definitions or calls"
)]
pub(crate) fn narrow(len: usize) -> u32 {
    u32::try_from(len)
        .ok()
        .filter(|&narrow| narrow < 1 << 31)
        .expect("fewer than two billion")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_comes_before_a_sibling_its_name_prefixes() {
        let mut paths = ["a-b/x.go", "a/z.go", "a/b/y.go", "a.go"];

        paths.sort_by(|left, right| tree_order(left, right));

        assert_eq!(paths, ["a/b/y.go", "a/z.go", "a-b/x.go", "a.go"]);
    }
}
