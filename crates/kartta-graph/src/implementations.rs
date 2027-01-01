use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;

use foldhash::fast::FixedState;
use hashbrown::{HashMap, HashSet};

use kartta_lang::{SymbolKind, ValueUses};

use crate::dispatch::method_set_implementors;
use crate::graph::{
    Candidate, Definition, Graph, QUALIFIER_SEPARATORS, Selector, distinct, is_parent,
    last_segment, names_as_parent, narrow,
};
use crate::resolution::Miss;
use crate::resolve::{Bound, Cascade, Derived, derived};
use crate::stored::{Parent, StoredAssertion, StoredImplSite, SymbolAt};
use crate::strings::Str;

/// A type that names another as its parent, or names one of that type's implementors, or that implements it by its
/// method set, or that a registration makes its subclass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Implementor<'g> {
    /// The implementing, extending or including definition.
    pub symbol: Definition<'g>,
    /// How many parents away from the type asked about it is: 1 names that type as a parent.
    pub depth: u32,
    /// Whether it implements the type asked about by its method set alone, naming it nowhere, as
    /// [`Graph::implementations`] finds such a type.
    pub by_method_set: bool,
    /// Whether a registration with the type it is listed under makes it a subclass of that type, its declaration naming
    /// it nowhere, as Python's `Sized.register(Cls)` does: it inherits none of that type's members.
    pub by_registration: bool,
}

/// A registration with the type asked about, or with one of its implementors, whose class binds to no one type of the
/// graph.
///
/// Its class is a builtin, as Python's `Sequence.register(tuple)` registers one, a class an import binds outside the
/// repository, a name several types share, or a name the registering place does not reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct OutsideRegistration<'g> {
    /// The root-relative path of the file that holds it.
    pub file: &'g str,
    /// The one-based line it is on.
    pub line: u32,
}

/// An impl that gives the type asked about to every type its bounds admit, as Rust's `impl<T: Display> Tr for T`
/// does, naming no type that implements it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct BlanketImpl<'g> {
    /// The root-relative path of the file that holds it.
    pub file: &'g str,
    /// The one-based line it starts on.
    pub line: u32,
}

/// An impl that gives the type asked about to a type the graph holds no definition of, as Rust's `impl Tr for u32`
/// does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct OutsideTypeImpl<'g> {
    /// The root-relative path of the file that holds it.
    pub file: &'g str,
    /// The one-based line the impl starts on, or for an impl a macro makes, the line of the name the invocation binds.
    pub line: u32,
}

/// The types that implement, extend or include one type, transitively, and what the query left out.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Implementations<'g> {
    /// The type the name selects.
    pub root: Definition<'g>,
    /// The parents that type writes, as written, in the order it writes them.
    pub root_parents: Vec<&'g str>,
    /// For each of `root_parents`, the module outside the repository that an import of that type's file binds the
    /// parent's first name to, as the import's binding names it: `typing` for `t.Protocol` after
    /// `import typing as t`, and for `Protocol` after `from typing import Protocol`. `None` where no such import
    /// binds it, as for a name imported from a module of the repository. The file's imports carry no scope, so the
    /// file's last import of the name answers, wherever it stands and whatever the file declares under that name.
    pub root_parent_modules: Vec<Option<&'g str>>,
    /// The definitions within that type's lines whose owner is its qualified name, in the order they start: the
    /// members it declares, where its language names a member's owner as the type's qualified name, as TypeScript does.
    pub root_members: Vec<Definition<'g>>,
    /// The other types [`Graph::definitions`] lists for the name, whose implementors these are not.
    pub passed_over: usize,
    /// The most implemented of those, the most direct implementors first, then in path order, at most the selector's
    /// [`candidate_limit`](crate::Selector::candidate_limit).
    pub candidates: Vec<Candidate<'g>>,
    /// The implementors, each once, nearest first, then in path order, at most the query's limit.
    pub found: Vec<Implementor<'g>>,
    /// The implementors within the depth bound, before the limit.
    pub total: usize,
    /// The implementors at the depth bound whose own implementors the query did not look for, and the type asked
    /// about itself at a depth of 0.
    pub unexpanded: usize,
    /// The blanket impls of the type asked about, in path order, each trait read as an assertion's interface is: the
    /// types they give it are none of `found`.
    pub blanket_impls: Vec<BlanketImpl<'g>>,
    /// The impls of the type asked about for a type the graph holds no definition of, in path order, each trait read
    /// as an assertion's interface is: the types they give it are none of `found`.
    pub outside_type_impls: Vec<OutsideTypeImpl<'g>>,
    /// The registrations with the type asked about, or with one of the implementors the query looked for implementors
    /// of, whose class binds to no one type of the graph, in path order: the classes they register are none of `found`.
    pub outside_registrations: Vec<OutsideRegistration<'g>>,
}

impl Graph {
    /// The types that name the type `name` selects as a parent, transitively up to `depth` parents away, at most
    /// `limit` of them, or `None` when the name selects no type.
    ///
    /// A parent is what a language records a type to implement, extend, embed or include: a base class, an
    /// interface, a trait, a mixed-in module; only a type, an enum or a namespace that records one, or that a
    /// registration names, is an implementor.
    /// A compile-time assertion that a type implements an interface, as Go's `var _ I = T{}` or Rust's `impl I for T`
    /// in a file that does not declare `T`, makes the interface a parent of the type it names, read from the asserting
    /// file, or from the file a Rust path reaches, and each name adds nothing where it reaches no one type.
    /// A name selects among the kinds [`is_parent`] admits as [`Graph::definitions`]
    /// does: the type whose qualified name it is, else the type of that bare name, and where several share it, the one
    /// the most distinct types name as a direct parent, the first in path order on a tie; else, for a name with a
    /// separator, the type whose qualified name ends with it, and none where several do; a path prefix and a line
    /// narrow them as [`Graph::callers`] describes.
    ///
    /// A parent written in one file names a type the way the language's scopes reach it, a type alias among them: a
    /// parent that reaches an alias names the alias, whose implementors are not the aliased type's. Where a package is
    /// a directory, as in Go, a bare parent names a type of its own directory and a qualified one a type of the
    /// directory its import binds. Where a language joins an owner chain, as Ruby, Python, Rust, TypeScript and
    /// JavaScript do, the parent is looked up from the scope that encloses the type that names it, inside out, and a
    /// bare one that lookup does not reach names nothing; where a module also imports a name from the module that
    /// exports it, as TypeScript and Python do, the lookup reaches only the types of the naming file and of the files
    /// it imports, however deep. In Python, a bare parent, or the first name of a qualified one, names what the
    /// innermost scope that binds the name binds it to last: a type the scope declares, or what its import of the name
    /// leads to, the first definition where the arms of a `try` or an `if` lead to several. It names nothing where that
    /// is code outside the graph or no type, or where a function or a class body around the type binds a name the file
    /// imports to a value, such as a parameter. Where the graph follows no import of the name, as in TypeScript, a
    /// parent that no enclosing scope declares names the module-level type of its name that the file's imports reach,
    /// those it imports itself before those they import in turn, and nothing where two types of different qualified
    /// names tie. A type local to a function body, as a Python
    /// class defined in a function is, counts only for a parent written inside the function around it, and there it, or
    /// a function local to that body, hides every namesake of an outer scope; where several functions around the parent
    /// hold one, the innermost decides. Where a language nests scopes, as C++ namespaces do, the same lookup runs out
    /// to the root, and the innermost scope that holds a type of the parent's spelling decides. A parent written from
    /// the root, as every parent is under [`ParentSpelling::FromRoot`](kartta_lang::ParentSpelling::FromRoot), names
    /// the type of exactly that qualified name. A C# parent names the type that the innermost namespace or type around
    /// its own type declares, or that a using directive brings there. Elsewhere, and for a parent those lookups do
    /// not reach, it names the type of that name nearest the file: in it, then in the files it includes, then in its
    /// directory, then anywhere, whose qualified name ends with what a qualified parent spells; types of the name
    /// tied at the nearest of those each count the parent. Where a language implements an interface by method sets, as
    /// Go does, a type that
    /// implements the interface asked about by its methods alone, read as [`Graph::callers`] reads such a type, is one
    /// parent away from it too, marked [`Implementor::by_method_set`]; a method an embedded field promotes counts for
    /// none. Where a language registers a class as a subclass of a type
    /// that neither declaration names, as Python's `Sized.register(Cls)` does, a class registered with the type asked
    /// about, or with an implementor the query looks for implementors of, read where the registration is written, is
    /// one parent further away where the query finds it no other way, marked [`Implementor::by_registration`]; a type
    /// that declares a member named `register`, or inherits one from a type of the graph, takes no registration. Every
    /// implementor within `depth` is found before `limit` applies, so the limit bounds the answer, not the work, and
    /// `total` counts them all.
    #[must_use]
    pub fn implementations<'s>(
        &self,
        name: impl Into<Selector<'s>>,
        depth: u32,
        limit: usize,
    ) -> Option<Implementations<'_>> {
        let selector = name.into();
        let types = Types::new(self);
        let Selected {
            root,
            mut direct,
            implementor_counts,
        } = types.select(selector)?;
        let (passed_over, candidates) = types.passed_over(selector, root, &implementor_counts);
        let mut visited: HashSet<SymbolAt, FixedState> = HashSet::default();
        visited.insert(root);
        let mut level = vec![root];
        let mut found: Vec<Implementor<'_>> = Vec::new();
        let mut total = 0;
        let mut by_method_set: Vec<SymbolAt> = Vec::new();
        let mut outside_registrations: Vec<(u32, u32)> = Vec::new();

        for at_depth in 1..=depth {
            if level.is_empty() {
                break;
            }
            let mut next = direct.take().unwrap_or_else(|| {
                level
                    .iter()
                    .flat_map(|&ty| types.implementors_of(ty))
                    .collect()
            });
            next.retain(|&at| visited.insert(at));
            if at_depth == 1 {
                by_method_set = method_set_implementors(&types, &types.cascade, root);
                by_method_set.retain(|&at| visited.insert(at));
                next.extend_from_slice(&by_method_set);
                by_method_set.sort_unstable();
            }
            let mut registered = types.registered_with(&level, &mut outside_registrations);
            registered.retain(|&at| visited.insert(at));
            next.extend_from_slice(&registered);
            registered.sort_unstable();
            next.sort_unstable_by_key(|&at| self.order_of(at));
            total += next.len();
            let unlisted = limit.saturating_sub(found.len());
            found.extend(next.iter().take(unlisted).map(|&at| Implementor {
                symbol: self.definition_at(at),
                depth: at_depth,
                by_method_set: at_depth == 1 && by_method_set.binary_search(&at).is_ok(),
                by_registration: registered.binary_search(&at).is_ok(),
            }));
            level = next;
        }

        let root_parents: Vec<&str> = (self.file(root.file).parents_of(root.index).iter())
            .map(|parent| self.strings.resolve(parent.written))
            .collect();
        Some(Implementations {
            root: self.definition_at(root),
            root_parent_modules: (root_parents.iter())
                .map(|parent| {
                    let first = parent.trim_start_matches(QUALIFIER_SEPARATORS);
                    self.outside_module(root.file, first.split(QUALIFIER_SEPARATORS).next()?)
                })
                .collect(),
            root_parents,
            root_members: self.members_of(root),
            passed_over,
            candidates,
            found,
            total,
            unexpanded: level.len(),
            blanket_impls: (types.impls_of(self.blanket_impls(), root))
                .map(|(file, line)| BlanketImpl { file, line })
                .collect(),
            outside_type_impls: (types.impls_of(self.outside_type_impls(), root))
                .map(|(file, line)| OutsideTypeImpl { file, line })
                .collect(),
            outside_registrations: self.outside_registrations(outside_registrations),
        })
    }

    /// The types and namespaces that write a parent spelled as `name` is where that parent names no type the graph
    /// holds, as a trait, an interface or a base class of a library outside the tree does: at most `limit` of them, in
    /// path order.
    ///
    /// A written parent spells `name` when its last segments are those of `name`, whatever separators each writes:
    /// `fmt::Display` spells `Display`, and a bare `Error` does not spell `std::error::Error`, as the bare name may
    /// stand for another library's type of that name, as a JavaScript class's `Error` does. A parent, an assertion's
    /// interface among them, is read as [`Graph::implementations`] reads one, and one that names a type the graph
    /// holds, a Go defined type or an enum among them, is left out. Only the types that write the parent are found:
    /// the graph holds nothing of what the parent itself implements, and each found type's own implementors are a
    /// query of its name.
    #[must_use]
    pub fn implementations_outside(&self, name: &str, limit: usize) -> OutsideImplementations<'_> {
        let asked = name.trim_start_matches(QUALIFIER_SEPARATORS);
        let Some(key) = self.strings.get(last_segment(asked)) else {
            return OutsideImplementations {
                found: Vec::new(),
                total: 0,
                namesakes: 0,
            };
        };
        let types = Types::new(self);
        let namesakes: Vec<SymbolAt> = (self.named(key).iter().copied())
            .filter(|&at| is_implementor_kind(self.sym(at).kind))
            .collect();
        let asked = Outside {
            spelled: asked,
            namesakes: Namesakes {
                name: key,
                types: &namesakes,
            },
        };
        let mut found: Vec<SymbolAt> = Vec::new();
        for &slot in self.parenting_files(key) {
            types.declared_outside(slot, asked, &mut found);
            types.asserted_outside(slot, asked, &mut found);
        }
        found.sort_unstable_by_key(|&at| self.order_of(at));
        found.dedup();
        let total = found.len();
        let namesakes = (namesakes.iter()).filter(|at| !found.contains(at)).count();
        found.truncate(limit);
        OutsideImplementations {
            found: found.into_iter().map(|at| self.definition_at(at)).collect(),
            total,
            namesakes,
        }
    }

    fn outside_registrations(&self, mut sites: Vec<(u32, u32)>) -> Vec<OutsideRegistration<'_>> {
        sites.sort_unstable_by_key(|&(slot, line)| (self.path_rank(slot), line));
        sites.dedup();
        (sites.into_iter())
            .map(|(slot, line)| OutsideRegistration {
                file: self.strings.resolve(self.file(slot).path),
                line,
            })
            .collect()
    }

    /// The module outside the repository that the last import of the file at `slot` to bind `name` imports, as its
    /// binding names it, or `None` where that import names a module of the repository, or none binds `name`.
    fn outside_module(&self, slot: u32, name: &str) -> Option<&str> {
        let name = self.strings.get(name)?;
        let binding = (self.file(slot).bindings.iter())
            .rev()
            .find(|binding| binding.alias.unwrap_or(binding.last_segment) == name)
            .filter(|binding| binding.target_dir.is_none())?;
        (self.strings.resolve(binding.last_segment).rsplitn(2, '/')).last()
    }

    fn members_of(&self, ty: SymbolAt) -> Vec<Definition<'_>> {
        let symbol = self.sym(ty);
        let lines = symbol.line..=symbol.end_line.max(symbol.line);
        let mut members: Vec<SymbolAt> = (0..narrow(self.file(ty.file).symbols.len()))
            .map(|index| SymbolAt::new(ty.file, index))
            .filter(|&at| {
                let member = self.sym(at);
                at != ty
                    && member.owner == Some(symbol.qualified_name)
                    && lines.contains(&member.line)
            })
            .collect();
        members.sort_by_key(|&at| (self.sym(at).line, at.index));
        members
            .into_iter()
            .map(|at| self.definition_at(at))
            .collect()
    }
}

/// The types and namespaces that name, as a parent, a type the graph does not hold, and how many there are.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct OutsideImplementations<'g> {
    /// The implementors, each once, in path order, at most the query's limit.
    pub found: Vec<Definition<'g>>,
    /// The implementors before the limit.
    pub total: usize,
    /// The types and namespaces of the name's last segment the graph holds, the implementors aside, none of which the
    /// parents named:
    /// one may still be the parent, reached through what the lookup does not follow, as a C++ namespace alias, a
    /// namespace a macro opens, or a member type a base declares.
    pub namesakes: usize,
}

pub(crate) struct Types<'g> {
    pub(crate) graph: &'g Graph,
    pub(crate) cascade: Cascade<'g>,
    ancestors: Derived<(SymbolAt, u32), Rc<[SymbolAt]>>,
    /// The ancestors of a type that only a parent an import's name reads reaches, held only for a type that has some.
    imported_only: Derived<(SymbolAt, u32), Rc<[SymbolAt]>>,
}

impl<'g> Types<'g> {
    pub(crate) fn new(graph: &'g Graph) -> Self {
        Self {
            graph,
            cascade: Cascade::new(graph),
            ancestors: RefCell::default(),
            imported_only: RefCell::default(),
        }
    }

    pub(crate) fn is_a_parent(&self, ty: SymbolAt) -> bool {
        !self.implementors_of(ty).is_empty()
    }

    fn passed_over(
        &self,
        selector: Selector<'_>,
        chosen: SymbolAt,
        implementor_counts: &ImplementorCounts,
    ) -> (usize, Vec<Candidate<'g>>) {
        let others = distinct(
            self.graph
                .selected(selector.name)
                .filter(|&at| at != chosen && self.is_selectable(at, selector)),
        );
        let count = others.len();
        let uncounted: Vec<SymbolAt> = others
            .iter()
            .copied()
            .filter(|at| !implementor_counts.contains_key(at))
            .collect();
        let counted = self.implementors_of_each(&uncounted);
        let ranked = others
            .into_iter()
            .map(|at| {
                let count = implementor_counts
                    .get(&at)
                    .copied()
                    .or_else(|| counted.get(&at).map(Vec::len))
                    .unwrap_or_default();
                (at, count)
            })
            .collect();
        (
            count,
            self.graph.candidates(ranked, selector.candidate_limit),
        )
    }

    /// The classes a registration makes subclasses of one of `level`, read where the registration is written, in slot
    /// order, and into `outside` the file and line of each registration with one of them whose class binds to no one
    /// type of the graph. A type that declares a member named `register`, or inherits one from a type of the graph,
    /// takes no registration.
    fn registered_with(&self, level: &[SymbolAt], outside: &mut Vec<(u32, u32)>) -> Vec<SymbolAt> {
        let mut registered = Vec::new();
        let mut registrations = self.graph.registrations().peekable();
        if registrations.peek().is_none() {
            return registered;
        }
        let names: HashSet<Str, FixedState> =
            (level.iter()).map(|&ty| self.graph.sym(ty).name).collect();
        for (slot, registration) in registrations {
            let site = SymbolAt::new(slot, registration.site_of);
            let found = (self.cascade).reached_through_imports(site, registration.interface);
            let key = self.key_of(found, registration.interface);
            if !key.is_some_and(|key| names.contains(&key)) {
                continue;
            }
            let read = |written| self.registered_name(slot, registration.site_of, written);
            let Some(interface) = read(registration.interface) else {
                continue;
            };
            if !level.contains(&interface) || self.declares_register(interface) {
                continue;
            }
            match read(registration.type_name) {
                Some(class) => registered.push(class),
                None => outside.push((slot, registration.line)),
            }
        }
        registered
    }

    /// The type `written` names in the body of the symbol at `site_of` of the file at `slot`, or at file scope where
    /// the file holds no such symbol: the type of the name local to the innermost function among that symbol and those
    /// around it that holds one; else, for a bare name, where that symbol is a class, the type of the name its body
    /// declares, else the type of the name the file declares at its top level; else none where an import of the file
    /// binds its first name to a module outside the repository; else the one type outside every function, and for a
    /// bare name outside every class, that the name reaches from the file, as an assertion's name does.
    fn registered_name(&self, slot: u32, site_of: u32, written: Str) -> Option<SymbolAt> {
        let (name, types) = self.of_last_segment(written)?;
        let outside_bodies = |at: &SymbolAt| self.cascade.holder(*at).is_none();
        let site = (site_of < narrow(self.graph.file(slot).symbols.len()))
            .then(|| SymbolAt::new(slot, site_of));
        let spelled = self.graph.strings.resolve(written);
        let in_file = || {
            (types.iter().copied()).filter(|at| {
                at.file == slot
                    && is_owner_chain_of(
                        spelled,
                        self.graph
                            .strings
                            .resolve(self.graph.sym(*at).qualified_name),
                    )
            })
        };
        let is_imported_here =
            site.is_some_and(|site| self.cascade.imports_in_its_body(site, written));
        if !is_imported_here
            && let Some(innermost) = self.cascade.innermost_local_scope_from(site, in_file())
        {
            return in_file().find(|&at| self.cascade.in_local_scope(Some(innermost), at));
        }
        if name == written {
            let class = (site.filter(|&site| is_parent(self.graph.sym(site).kind))).map(|class| {
                self.graph
                    .strings
                    .resolve(self.graph.sym(class).qualified_name)
            });
            let in_class = |at: &SymbolAt| {
                let qualifier = self.graph.qualifier(*at);
                class.is_some()
                    && qualifier.map(|scope| scope.trim_end_matches(QUALIFIER_SEPARATORS)) == class
            };
            if !is_imported_here && let Some(own) = in_file().find(in_class) {
                return Some(own);
            }
            let site = SymbolAt::new(slot, site_of);
            if let Some(found) = self.cascade.reached_through_imports(site, written) {
                let at = found.ok().map(|(at, _)| at);
                return at.filter(|&at| self.is_type_at(at));
            }
            let outermost = |at: &SymbolAt| outside_bodies(at) && self.outside_types(*at);
            if let Some(own) = in_file().find(outermost) {
                return Some(own);
            }
        }
        if self.imported_from_outside(slot, written) {
            return None;
        }
        let types: Vec<SymbolAt> = (types.into_iter())
            .filter(|at| {
                self.graph.sym(*at).owner.is_none()
                    && outside_bodies(at)
                    && (name != written || self.outside_types(*at))
            })
            .collect();
        match self.file_named_by(
            slot,
            written,
            Namesakes {
                name,
                types: &types,
            },
        )[..]
        {
            [found] => Some(found),
            _ => None,
        }
    }

    /// Whether the symbol at `at` stands outside every type of its file: no type there is named by its qualifier.
    fn outside_types(&self, at: SymbolAt) -> bool {
        let Some(scope) =
            (self.graph.qualifier(at)).map(|scope| scope.trim_end_matches(QUALIFIER_SEPARATORS))
        else {
            return true;
        };
        !(0..narrow(self.graph.file(at.file).symbols.len())).any(|index| {
            let symbol = self.graph.sym(SymbolAt::new(at.file, index));
            is_parent(symbol.kind) && self.graph.strings.resolve(symbol.qualified_name) == scope
        })
    }

    fn imported_from_outside(&self, slot: u32, written: Str) -> bool {
        let written = self.graph.strings.resolve(written);
        (written.split(QUALIFIER_SEPARATORS).next())
            .is_some_and(|first| self.graph.outside_module(slot, first).is_some())
    }

    // constraint: `register` reaches the metaclass's method only where the class and the classes it derives from hold
    // no attribute of the name, as a class's own attribute outranks a metaclass's that is no data descriptor
    // (`Objects/typeobject.c:6667-6700` of cpython, `_Py_type_getattro_impl`)
    /// Whether `ty`, or a type it derives from, declares a member named `register`.
    fn declares_register(&self, ty: SymbolAt) -> bool {
        let Some(register) = self.graph.strings.get("register") else {
            return false;
        };
        let named = self.graph.named(register);
        let declares = |class: SymbolAt| {
            let symbol = self.graph.sym(class);
            let qualified = self.graph.strings.resolve(symbol.qualified_name);
            named.iter().any(|&at| {
                let member = self.graph.sym(at);
                let owned = (member.owner.map(|owner| self.graph.strings.resolve(owner)))
                    .is_some_and(|owner| is_owner_chain_of(owner, qualified));
                at.file == class.file
                    && (symbol.line..=symbol.end_line).contains(&member.line)
                    && owned
            })
        };
        declares(ty) || self.ancestors(ty, ty.file).iter().copied().any(declares)
    }

    fn impls_of<'s>(
        &self,
        sites: impl Iterator<Item = (u32, &'s StoredImplSite)>,
        ty: SymbolAt,
    ) -> impl Iterator<Item = (&'g str, u32)> {
        let name = Some(self.graph.sym(ty).name);
        let mut found: Vec<(u32, u32)> = sites
            .filter(|(_, site)| self.graph.listing_key(site.interface) == name)
            .filter(|&(slot, site)| {
                self.asserted_name(slot, (site.interface, site.interface_file)) == Some(ty)
            })
            .map(|(slot, site)| (slot, site.line))
            .collect();
        found.sort_unstable_by_key(|&(slot, line)| (self.graph.path_rank(slot), line));
        let graph = self.graph;
        (found.into_iter())
            .map(move |(slot, line)| (graph.strings.resolve(graph.file(slot).path), line))
    }
}

impl Types<'_> {
    fn is_type_at(&self, at: SymbolAt) -> bool {
        names_as_parent(self.graph.sym(at).kind)
    }

    fn is_selectable(&self, at: SymbolAt, selector: Selector<'_>) -> bool {
        is_parent(self.graph.sym(at).kind) && self.graph.is_within(at, selector)
    }

    fn select(&self, selector: Selector<'_>) -> Option<Selected> {
        let key = self.graph.strings.get(selector.name);
        if let Some(key) = key {
            let qualified: Vec<SymbolAt> = self
                .cascade
                .qualified_as(key)
                .filter(|&at| self.is_selectable(at, selector))
                .collect();
            if !qualified.is_empty() {
                return self.most_implemented(qualified);
            }
            let named: Vec<SymbolAt> = self
                .graph
                .named(key)
                .iter()
                .copied()
                .filter(|&at| self.is_selectable(at, selector))
                .collect();
            if !named.is_empty() {
                return self.most_implemented(named);
            }
        }
        if !selector.name.contains(QUALIFIER_SEPARATORS) {
            return None;
        }
        let mut suffixed = self
            .graph
            .selected(selector.name)
            .filter(|&at| self.is_selectable(at, selector));
        let first = suffixed.next()?;
        suffixed.all(|at| at == first).then(|| Selected {
            root: first,
            direct: None,
            implementor_counts: ImplementorCounts::default(),
        })
    }

    fn most_implemented(&self, mut candidates: Vec<SymbolAt>) -> Option<Selected> {
        candidates.sort_unstable_by_key(|&at| self.graph.order_of(at));
        candidates.dedup();
        let (&first, others) = candidates.split_first()?;
        if others.is_empty() {
            return Some(Selected {
                root: first,
                direct: None,
                implementor_counts: ImplementorCounts::default(),
            });
        }
        let mut implementors = self.implementors_of_each(&candidates);
        let count = |at: SymbolAt| implementors.get(&at).map_or(0, Vec::len);
        let mut best = first;
        for &at in others {
            if count(at) > count(best) {
                best = at;
            }
        }
        let implementor_counts = implementors
            .iter()
            .map(|(&at, found)| (at, found.len()))
            .collect();
        Some(Selected {
            root: best,
            direct: implementors.remove(&best),
            implementor_counts,
        })
    }

    /// The types that name `ty`, or another part of its type as [`TypeParts::OneType`](kartta_lang::TypeParts::OneType)
    /// makes one, as a parent: one that names several parts is listed once for each.
    pub(crate) fn implementors_of(&self, ty: SymbolAt) -> Vec<SymbolAt> {
        let mut parts: Vec<SymbolAt> = self.cascade.parts(ty).skip(1).collect();
        if !parts.is_empty() {
            parts.push(ty);
        }
        let mut implementors = Vec::new();
        let asked = Namesakes {
            name: self.graph.sym(ty).name,
            types: if parts.is_empty() {
                std::slice::from_ref(&ty)
            } else {
                &parts
            },
        };
        self.implementors_among(asked, &mut |_, implementor| implementors.push(implementor));
        implementors
    }

    fn implementors_of_each(&self, types: &[SymbolAt]) -> ImplementorsOfEach {
        let mut types = types.to_vec();
        types.sort_unstable_by_key(|&at| (self.graph.sym(at).name, at));
        types.dedup();
        let mut found: Vec<(SymbolAt, SymbolAt)> = Vec::new();
        for namesakes in types.chunk_by(|&a, &b| self.graph.sym(a).name == self.graph.sym(b).name) {
            let asked = Namesakes {
                name: self.graph.sym(namesakes[0]).name,
                types: namesakes,
            };
            self.implementors_among(asked, &mut |ty, implementor| found.push((ty, implementor)));
        }
        found.sort_unstable();
        found.dedup();
        let mut each: ImplementorsOfEach = types.iter().map(|&ty| (ty, Vec::new())).collect();
        for (ty, implementor) in found {
            each.entry(ty).or_default().push(implementor);
        }
        each
    }

    fn implementors_among(&self, asked: Namesakes<'_>, found: &mut impl FnMut(SymbolAt, SymbolAt)) {
        for &slot in self.files_naming(asked.name).iter() {
            self.declared_in(slot, asked, found);
            self.asserted_in(slot, asked, found);
        }
    }

    /// The files that write a parent or an assertion's interface under `name`, or, where an import can take it from a
    /// module, under a name an import gives it, each once.
    fn files_naming(&self, name: Str) -> Cow<'_, [u32]> {
        let named = self.graph.parenting_files(name);
        if !self.cascade.modules_are_namespaces() {
            return Cow::Borrowed(named);
        }
        let renames = self.graph.renamed_in(name);
        if renames.is_empty() {
            return Cow::Borrowed(named);
        }
        let mut files = named.to_vec();
        for rename in renames {
            files.extend_from_slice(self.graph.parenting_files(rename.local_name));
        }
        files.sort_unstable();
        files.dedup();
        Cow::Owned(files)
    }

    fn declared_in(
        &self,
        slot: u32,
        asked: Namesakes<'_>,
        found: &mut impl FnMut(SymbolAt, SymbolAt),
    ) {
        for parent in &self.graph.file(slot).parents {
            let child = SymbolAt::new(slot, parent.symbol);
            if !is_implementor_kind(self.graph.sym(child).kind)
                || (self.graph.listing_key(parent.written) != Some(asked.name)
                    && self.parent_key(child, parent) != Some(asked.name))
            {
                continue;
            }
            self.named_by(child, parent, asked)
                .into_iter()
                .filter(|&ty| ty != child)
                .for_each(|ty| found(ty, child));
        }
    }

    fn asserted_in(
        &self,
        slot: u32,
        asked: Namesakes<'_>,
        found: &mut impl FnMut(SymbolAt, SymbolAt),
    ) {
        for assertion in &self.graph.file(slot).assertions {
            if self.graph.listing_key(assertion.interface) != Some(asked.name) {
                continue;
            }
            let named = self.asserted_interface(slot, assertion, asked);
            if named.is_empty() {
                continue;
            }
            let written = (assertion.type_name, assertion.type_file);
            let Some(implementor) = self.asserted_name(slot, written) else {
                continue;
            };
            named
                .into_iter()
                .filter(|&ty| ty != implementor)
                .for_each(|ty| found(ty, implementor));
        }
    }

    fn declared_outside(&self, slot: u32, asked: Outside<'_>, found: &mut Vec<SymbolAt>) {
        for parent in &self.graph.file(slot).parents {
            let child = SymbolAt::new(slot, parent.symbol);
            if !is_implementor_kind(self.graph.sym(child).kind)
                || !asked.is_spelled_by(self.graph, parent.written)
                || self.parent_key(child, parent) != Some(asked.namesakes.name)
            {
                continue;
            }
            let others: Vec<SymbolAt> = (asked.namesakes.types.iter().copied())
                .filter(|&at| at != child)
                .collect();
            let namesakes = Namesakes {
                name: asked.namesakes.name,
                types: &others,
            };
            if self.named_by(child, parent, namesakes).is_empty() {
                found.push(child);
            }
        }
    }

    fn asserted_outside(&self, slot: u32, asked: Outside<'_>, found: &mut Vec<SymbolAt>) {
        for assertion in &self.graph.file(slot).assertions {
            if !asked.is_spelled_by(self.graph, assertion.interface)
                || !self
                    .asserted_interface(slot, assertion, asked.namesakes)
                    .is_empty()
            {
                continue;
            }
            let written = (assertion.type_name, assertion.type_file);
            found.extend(self.asserted_name(slot, written));
        }
    }

    // constraint: where a package is not a directory, a file's scope reaches one type of the name
    fn asserted_interface(
        &self,
        slot: u32,
        assertion: &StoredAssertion,
        asked: Namesakes<'_>,
    ) -> Vec<SymbolAt> {
        let interface = assertion.interface;
        if self.cascade.conventions.directory_packages {
            return self.file_named_by(slot, interface, asked);
        }
        (self
            .asserted_name(slot, (interface, assertion.interface_file))
            .into_iter())
        .filter(|at| asked.types.contains(at))
        .collect()
    }

    // constraint: a name its file does not declare comes in through the one glob whose module's file declares it, as a
    // file's own item shadows a glob's and two globs' names cannot be told apart
    fn read_from(&self, slot: u32, file: Option<Str>, types: &[SymbolAt]) -> u32 {
        if let Some(file) = file {
            return self.graph.slot_of(file).unwrap_or(slot);
        }
        let declared_in = |slot: &u32| types.iter().any(|at| at.file == *slot);
        if declared_in(&slot) {
            return slot;
        }
        let mut globbed = (self.cascade.dot_imported_dirs(slot).into_iter())
            .filter_map(|target| self.graph.slot_of(target))
            .filter(declared_in);
        match (globbed.next(), globbed.next()) {
            (Some(module), None) => module,
            _ => slot,
        }
    }

    fn parent_key(&self, child: SymbolAt, parent: &Parent) -> Option<Str> {
        let found = self.cascade.imported_parent(child, parent.written);
        self.key_of(found, parent.written)
    }

    /// The name of the types that `written` can name: that of the definition an import binds it to, which is `found`,
    /// else its last name.
    fn key_of(&self, found: Option<Result<Bound, Miss>>, written: Str) -> Option<Str> {
        found
            .and_then(Result::ok)
            .map(|(at, _)| self.graph.sym(at).name)
            .or_else(|| self.graph.listing_key(written))
    }

    fn named_by(&self, child: SymbolAt, parent: &Parent, asked: Namesakes<'_>) -> Vec<SymbolAt> {
        self.named_by_read(child, parent, asked).0
    }

    /// What [`Self::named_by`] reads, and whether only the names the file's imports reach name it, as
    /// [`Cascade::base_read`] says.
    fn named_by_read(
        &self,
        child: SymbolAt,
        parent: &Parent,
        asked: Namesakes<'_>,
    ) -> (Vec<SymbolAt>, bool) {
        let as_written = self.graph.strings.resolve(parent.written);
        let written = as_written.trim_start_matches(QUALIFIER_SEPARATORS);
        let conventions = self.cascade.conventions;
        if conventions.directory_packages {
            return (self.in_packages(child.file, written, asked), false);
        }
        if self.cascade.reads_types_through_imports() && written.contains(QUALIFIER_SEPARATORS) {
            let named = self
                .cascade
                .types_of_a_parent(child, parent, names_as_parent);
            let asked = asked.types.iter().copied();
            return (asked.filter(|ty| named.contains(ty)).collect(), false);
        }
        if conventions.owner_chain_separator.is_some() {
            if let Some((owner, imported)) =
                self.cascade.base_read(child, as_written, names_as_parent)
            {
                return (self.owners_reached(child, owner, asked), imported);
            }
            if !written.contains(QUALIFIER_SEPARATORS) {
                return (Vec::new(), false);
            }
        }
        let (named, written_from_root) = self.cascade.parent_from_root(child, parent);
        if written_from_root {
            let named = self.graph.strings.resolve(named);
            let named = named.trim_start_matches(QUALIFIER_SEPARATORS);
            let types = self.nearest_of_its_name(child.file, Spelling::FromRoot(named), asked);
            return (types, false);
        }
        (self.named_from_scopes(child, written, asked), false)
    }

    fn owners_reached(&self, child: SymbolAt, owner: Str, asked: Namesakes<'_>) -> Vec<SymbolAt> {
        let imported = matches!(
            self.cascade.conventions.value_uses,
            ValueUses::Imported | ValueUses::Expanded
        )
        .then(|| self.cascade.closure(child.file));
        let of_owner = |ty: SymbolAt| self.graph.sym(ty).qualified_name == owner;
        let named = self.graph.named(asked.name).iter().copied();
        let innermost = self
            .cascade
            .innermost_local_scope(child, named.filter(|&ty| of_owner(ty)));
        asked
            .types
            .iter()
            .copied()
            .filter(|&ty| {
                of_owner(ty)
                    && imported
                        .as_ref()
                        .is_none_or(|reached| reached.binary_search(&ty.file).is_ok())
                    && self.cascade.in_local_scope(innermost, ty)
            })
            .collect()
    }

    fn named_from_scopes(
        &self,
        child: SymbolAt,
        written: &str,
        asked: Namesakes<'_>,
    ) -> Vec<SymbolAt> {
        let Some(separator) = self.cascade.conventions.scope_separator else {
            return self.nearest_of_its_name(child.file, Spelling::Written(written), asked);
        };
        let enclosing = self
            .graph
            .enclosing_scope(child, separator)
            .unwrap_or_default();
        let qualified = |at: SymbolAt| {
            self.graph
                .strings
                .resolve(self.graph.sym(at).qualified_name)
        };
        let depth = |at: SymbolAt| lookup_depth(qualified(at), enclosing, written, separator);
        let reached = self
            .graph
            .named(asked.name)
            .iter()
            .copied()
            .filter(|&at| self.is_type_at(at))
            .filter_map(depth)
            .max();
        let Some(innermost) = reached else {
            return self.nearest_of_its_name(child.file, Spelling::Written(written), asked);
        };
        let mut reached: Vec<SymbolAt> = asked
            .types
            .iter()
            .copied()
            .filter(|&at| depth(at) == Some(innermost))
            .collect();
        reached.sort_unstable_by_key(|&at| self.graph.sym(at).qualified_name);
        reached
            .chunk_by(|&a, &b| self.graph.sym(a).qualified_name == self.graph.sym(b).qualified_name)
            .flat_map(|copies| {
                let copies = Namesakes {
                    name: asked.name,
                    types: copies,
                };
                self.nearest_of_its_name(
                    child.file,
                    Spelling::FromRoot(qualified(copies.types[0])),
                    copies,
                )
            })
            .collect()
    }

    fn file_named_by(&self, file: u32, written: Str, asked: Namesakes<'_>) -> Vec<SymbolAt> {
        let written = self
            .graph
            .strings
            .resolve(written)
            .trim_start_matches(QUALIFIER_SEPARATORS);
        if self.cascade.conventions.directory_packages {
            self.in_packages(file, written, asked)
        } else {
            self.nearest_of_its_name(file, Spelling::Asserted(written), asked)
        }
    }

    // constraint: an assertion names its implementing type as the file writes it: a type the file declares is the one
    // a bare name means, and any other name that selects several types, as an external test package shadowing its own
    // package's type does, names none; a member, as an associated type, is no such name, and a type a name alone
    // reaches lies within what the file's package is built with
    fn asserted_name(&self, slot: u32, (written, file): (Str, Option<Str>)) -> Option<SymbolAt> {
        let (name, mut types) = self.of_last_segment(written)?;
        let gate = self.cascade.gate(slot);
        types.retain(|&at| {
            self.graph.sym(at).owner.is_none()
                && (gate.as_ref()).is_none_or(|gate| gate.admits_at(self.graph, at))
        });
        let file = self.read_from(slot, file, &types);
        if name == written
            && let Some(&own) = types.iter().find(|at| at.file == file)
        {
            return Some(own);
        }
        match self.file_named_by(
            file,
            written,
            Namesakes {
                name,
                types: &types,
            },
        )[..]
        {
            [found] => Some(found),
            _ => None,
        }
    }

    /// The types `ty` implements, extends or includes, transitively, each once and `ty` not among them, nearest first:
    /// those its written parents name, read as [`Graph::implementations`] reads a parent, and those an assertion in the
    /// file at `asserting` names for it, as a Rust impl apart from its type does. Under
    /// [`TypeParts::OneType`](kartta_lang::TypeParts::OneType) the parents of a type are those every part of it
    /// writes, each type found stands with every part of it, and no part of `ty` is among them.
    pub(crate) fn ancestors(&self, ty: SymbolAt, asserting: u32) -> Rc<[SymbolAt]> {
        derived(&self.ancestors, (ty, asserting), || {
            let (walked, read_an_import) = self.walk_ancestors(ty, asserting, false);
            if read_an_import {
                self.keep_imported_only(ty, asserting, &walked);
            }
            walked.into()
        })
    }

    /// Keeps those of `walked`, the ancestors of `ty`, that a walk through no parent only an import's name reads
    /// misses.
    fn keep_imported_only(&self, ty: SymbolAt, asserting: u32, walked: &[SymbolAt]) {
        let (scoped, _) = self.walk_ancestors(ty, asserting, true);
        let only: Rc<[SymbolAt]> = (walked.iter().copied())
            .filter(|at| !scoped.contains(at))
            .collect();
        if !only.is_empty() {
            self.imported_only
                .borrow_mut()
                .insert((ty, asserting), only);
        }
    }

    // constraint: a parent only the names a file's imports reach name may be another class than the one the
    // import binds, so a call reaching a method through it is weaker than one through a parent a scope declares
    /// The types among [`Self::ancestors`] that `ty` reaches only through a parent no scope around its writer declares,
    /// which only the names its file's imports reach name, as [`Cascade::base_read`] reads it; `None` where it reaches
    /// none so.
    pub(crate) fn imported_only(&self, ty: SymbolAt, asserting: u32) -> Option<Rc<[SymbolAt]>> {
        self.ancestors(ty, asserting);
        self.imported_only.borrow().get(&(ty, asserting)).cloned()
    }

    /// The ancestors `ty` reaches, nearest first, and whether a parent among them is one only an import's name reads;
    /// with `scoped`, through no such parent.
    fn walk_ancestors(&self, ty: SymbolAt, asserting: u32, scoped: bool) -> (Vec<SymbolAt>, bool) {
        let mut read_an_import = false;
        let mut parents_of = |at: SymbolAt| {
            let links = self.parent_links(at);
            read_an_import |= links.iter().any(|&(_, imported)| imported);
            (links.into_iter())
                .filter(|&(_, imported)| !(scoped && imported))
                .flat_map(|(named, _)| named)
                .flat_map(|parent| self.cascade.parts(parent))
                .collect::<Vec<SymbolAt>>()
        };
        let mut walked: Vec<SymbolAt> = self.cascade.parts(ty).collect();
        let own = walked.len();
        let mut level: Vec<SymbolAt> = walked.iter().flat_map(|&part| parents_of(part)).collect();
        level.extend(self.asserted_for(asserting, ty));
        while !level.is_empty() {
            level.retain(|at| !walked.contains(at));
            level.sort_unstable();
            level.dedup();
            walked.extend_from_slice(&level);
            level = level.iter().flat_map(|&at| parents_of(at)).collect();
        }
        walked.drain(..own);
        (walked, read_an_import)
    }

    /// The types each parent `child` writes names, in the order it writes them, each read from `child`'s file as a
    /// parent of it: empty for a parent that names no type the graph holds.
    pub(crate) fn named_by_parents(&self, child: SymbolAt) -> Vec<Vec<SymbolAt>> {
        (self.parent_links(child).into_iter())
            .map(|(named, _)| named)
            .collect()
    }

    /// [`Self::named_by_parents`], each with whether only the names the file's imports reach name it.
    fn parent_links(&self, child: SymbolAt) -> Vec<(Vec<SymbolAt>, bool)> {
        let parents = self.graph.file(child.file).parents_of(child.index);
        parents
            .iter()
            .map(|parent| {
                let Some(name) = self.parent_key(child, parent) else {
                    return (Vec::new(), false);
                };
                let types: Vec<SymbolAt> = (self.graph.named(name).iter().copied())
                    .filter(|&at| at != child && self.is_type_at(at))
                    .collect();
                let (mut named, imported) = self.named_by_read(
                    child,
                    parent,
                    Namesakes {
                        name,
                        types: &types,
                    },
                );
                named.retain(|&at| at != child);
                (named, imported)
            })
            .collect()
    }

    /// The interfaces the assertions of the file at `slot` name for `ty`.
    fn asserted_for(&self, slot: u32, ty: SymbolAt) -> Vec<SymbolAt> {
        let assertions = self.graph.file(slot).assertions.iter();
        assertions
            .filter(|assertion| {
                self.asserted_name(slot, (assertion.type_name, assertion.type_file)) == Some(ty)
            })
            .filter_map(|assertion| {
                self.asserted_name(slot, (assertion.interface, assertion.interface_file))
            })
            .collect()
    }

    /// The types `written` names from `file`, read as a parent that file writes.
    pub(crate) fn named_in_file(&self, file: u32, written: Str) -> Vec<SymbolAt> {
        self.of_last_segment(written)
            .map_or_else(Vec::new, |(name, types)| {
                self.file_named_by(
                    file,
                    written,
                    Namesakes {
                        name,
                        types: &types,
                    },
                )
            })
    }

    fn of_last_segment(&self, written: Str) -> Option<(Str, Vec<SymbolAt>)> {
        let written = self
            .graph
            .strings
            .resolve(written)
            .trim_start_matches(QUALIFIER_SEPARATORS);
        let name = self.graph.strings.get(last_segment(written))?;
        let types = self
            .graph
            .named(name)
            .iter()
            .copied()
            .filter(|&at| self.graph.sym(at).kind.is_type())
            .collect();
        Some((name, types))
    }

    fn in_packages(&self, file: u32, written: &str, asked: Namesakes<'_>) -> Vec<SymbolAt> {
        let dir = match written.rsplit_once(QUALIFIER_SEPARATORS) {
            Some((qualifier, _)) => self
                .graph
                .strings
                .get(qualifier)
                .and_then(|qualifier| self.cascade.binding(file, qualifier))
                .flatten(),
            None => Some(self.graph.file(file).dir),
        };
        asked
            .types
            .iter()
            .copied()
            .filter(|&ty| Some(self.graph.file(ty.file).dir) == dir)
            .collect()
    }

    fn nearest_of_its_name(
        &self,
        file: u32,
        spelling: Spelling<'_>,
        asked: Namesakes<'_>,
    ) -> Vec<SymbolAt> {
        let spelled =
            |at: SymbolAt| self.is_of_spelled_kind(at, spelling) && self.is_spelled(at, spelling);
        let mut nearest: Vec<SymbolAt> = asked
            .types
            .iter()
            .copied()
            .filter(|&at| spelled(at))
            .collect();
        if nearest.iter().all(|&at| at.file == file) {
            return nearest;
        }
        let distance = self.cascade.distance_from(file);
        let reach = self
            .graph
            .named(asked.name)
            .iter()
            .copied()
            .filter(|&at| spelled(at))
            .map(&distance)
            .min();
        nearest.retain(|&ty| ty.file == file || reach.is_none_or(|reach| distance(ty) <= reach));
        nearest
    }

    fn is_of_spelled_kind(&self, at: SymbolAt, spelling: Spelling<'_>) -> bool {
        match spelling {
            Spelling::Asserted(_) => self.graph.sym(at).kind.is_type(),
            Spelling::FromRoot(_) | Spelling::Written(_) => self.is_type_at(at),
        }
    }

    fn is_spelled(&self, at: SymbolAt, spelling: Spelling<'_>) -> bool {
        let qualified = self
            .graph
            .strings
            .resolve(self.graph.sym(at).qualified_name);
        match spelling {
            Spelling::FromRoot(written) => qualified == written,
            Spelling::Asserted(written) | Spelling::Written(written) => {
                !written.contains(QUALIFIER_SEPARATORS)
                    || qualified == written
                    || qualified
                        .strip_suffix(written)
                        .is_some_and(|head| head.ends_with(QUALIFIER_SEPARATORS))
            }
        }
    }
}

/// The direct implementors each type a name selects has, as its selection counted them.
type ImplementorCounts = HashMap<SymbolAt, usize, FixedState>;

/// The direct implementors of each type asked about, each once, in symbol order.
type ImplementorsOfEach = HashMap<SymbolAt, Vec<SymbolAt>, FixedState>;

/// The types of one name whose implementors one read of the parents written for that name looks for.
#[derive(Debug, Clone, Copy)]
struct Namesakes<'a> {
    name: Str,
    types: &'a [SymbolAt],
}

/// A parent name the graph may hold no type of, as a query spells it, and the types it would name in the graph.
#[derive(Debug, Clone, Copy)]
struct Outside<'a> {
    spelled: &'a str,
    namesakes: Namesakes<'a>,
}

impl Outside<'_> {
    /// Whether `written` is a parent of the asked name: of its listing key, its last segments those of the name.
    fn is_spelled_by(&self, graph: &Graph, written: Str) -> bool {
        let mut written_back = segments_back(graph.strings.resolve(written));
        graph.listing_key(written) == Some(self.namesakes.name)
            && segments_back(self.spelled).all(|spelled| written_back.next() == Some(spelled))
    }
}

/// The segments of a qualified name, the last first, whatever separators it writes.
fn segments_back(name: &str) -> impl Iterator<Item = &str> {
    name.rsplit(QUALIFIER_SEPARATORS)
        .filter(|segment| !segment.is_empty())
}

struct Selected {
    root: SymbolAt,
    direct: Option<Vec<SymbolAt>>,
    implementor_counts: ImplementorCounts,
}

#[derive(Debug, Clone, Copy)]
enum Spelling<'w> {
    FromRoot(&'w str),
    Written(&'w str),
    // constraint: an assertion's implementing type can be an enum, which no parent names
    Asserted(&'w str),
}

fn lookup_depth(qualified: &str, enclosing: &str, written: &str, separator: &str) -> Option<usize> {
    let head = qualified.strip_suffix(written)?;
    if head.is_empty() {
        return Some(0);
    }
    let scope = head.strip_suffix(separator)?;
    let encloses = enclosing == scope
        || enclosing
            .strip_prefix(scope)
            .is_some_and(|rest| rest.starts_with(separator));
    encloses.then(|| scope.split(separator).count())
}

const fn is_implementor_kind(kind: SymbolKind) -> bool {
    kind.is_type() || matches!(kind, SymbolKind::Namespace)
}

/// Whether `owner`, a member's chain of enclosing types, ends `qualified`, a type's qualified name, at a separator.
fn is_owner_chain_of(owner: &str, qualified: &str) -> bool {
    (qualified.strip_suffix(owner))
        .is_some_and(|scope| scope.is_empty() || scope.ends_with(QUALIFIER_SEPARATORS))
}
