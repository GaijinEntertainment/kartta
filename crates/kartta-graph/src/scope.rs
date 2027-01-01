use std::borrow::Cow;
use std::cell::LazyCell;
use std::rc::Rc;

use foldhash::fast::FixedState;
use hashbrown::{HashMap, HashSet};
use kartta_lang::{
    BareReceivers, CallableRole, CallsOnValues, FILE_SCOPE, FreeFunctions, Implements,
    InheritedMembers, MemberCalls, NamedMemberCalls, NamespaceTypes, NestedFunctions,
    ParentSpelling, ReceiverMembers, Receivers, SymbolKind, TypeParts, UnlistedReceivers,
    UntypedOwners, ValueUses, path,
};

use crate::aliases::split_scope;
use crate::candidates::Candidates;
use crate::confidence;
use crate::dispatch::signatures;
use crate::graph::{QUALIFIER_SEPARATORS, agree, distinct, last_segment, tails};
use crate::resolution::Miss;
use crate::resolve::{Bound, Call, Cascade, LocalTypes, Meaning, derived, derives};
use crate::stored::{Parent, StoredSymbol, SymbolAt, VALUE_TYPE_SEPARATOR};
use crate::strings::Str;
use crate::twins::{Twin, holder_depth, kept, names_one_scope, unargued};

/// The distance [`Cascade::distance_from`] gives a definition in a file that the file it measures from neither is,
/// includes nor shares a directory with.
const FAR: u8 = 3;

/// The distance [`Cascade::distance_from`] gives a definition in a file that the file it measures from includes.
const IMPORTED: u8 = 1;

/// What a set of candidates offers a call: no target its shape admits, one, or several on different owners.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scoped {
    Nothing,
    One(SymbolAt),
    Several,
}

/// What the class a member call's operand is declared as gives the call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OwnerMember {
    /// The member of a class of that name the caller's file reaches, or of the base of that class that declares it.
    Member(SymbolAt),
    /// Classes of that name in several scopes hold the member nearest the caller's file, and the receiver's spelling
    /// names none of them, or bases of the class that neither derives from declare it.
    Ambiguous,
    /// No class of that name that the caller's file reaches holds the member, nor a base the graph locates: the name is
    /// a type alias of no class the graph holds, a class of another project, or a class whose base lies outside the
    /// graph, so the call resolves as one on an operand of no declared class.
    Elsewhere,
    /// The language has no nested scopes, or the call names no receiver.
    NotDeclared,
    /// The receiver spells its class through the language's library namespace, and no class there that the call can
    /// mean holds the member: the callee lies outside the graph.
    Outside,
}

#[derive(Debug, Clone)]
pub(crate) enum Shape {
    Free,
    FreeFunction,
    Global,
    Member,
    Own(Reach),
    Inherited(Reach),
    FreeOrInherited(Reach),
    FreeOrEnclosing(Str),
}

#[derive(Debug, Clone)]
pub(crate) struct Reach {
    caller: SymbolAt,
    own: Str,
    own_type_body: Option<Home>,
    out_of_line_home: Option<Home>,
    ancestors: Option<Rc<Ancestors>>,
    may_own_name: bool,
    passes_interfaces: bool,
    nearest_base: Option<Str>,
}

#[derive(Debug, Default)]
pub(crate) struct Ancestors {
    owners: HashSet<Str, FixedState>,
    homes: HashSet<(Str, Home), FixedState>,
    qualified_per_base: HashMap<Str, Option<Str>, FixedState>,
    bases_of: HashMap<Str, HashSet<Str, FixedState>, FixedState>,
}

impl Ancestors {
    pub(crate) fn owners(&self) -> impl Iterator<Item = Str> {
        self.owners.iter().copied()
    }

    fn derives_from(&self, owner: Str, base: Str) -> bool {
        let mut walked: HashSet<Str, FixedState> = HashSet::default();
        walked.insert(owner);
        let mut pending = vec![owner];
        while let Some(next) = pending.pop() {
            let ups = self.bases_of.get(&next).into_iter().flatten().copied();
            if ups.clone().any(|up| up == base) {
                return true;
            }
            pending.extend(ups.filter(|&up| walked.insert(up)));
        }
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Home {
    file: u32,
    start: u32,
    end: u32,
    alone_in_file: bool,
    qualified: Option<Str>,
}

impl Home {
    const fn contains(self, file: u32, line: u32) -> bool {
        file == self.file && self.start <= line && line <= self.end
    }

    const fn whole_file(file: u32) -> Self {
        Self {
            file,
            start: 1,
            end: 0,
            alone_in_file: true,
            qualified: None,
        }
    }
}

#[derive(Debug)]
struct TypeWalk {
    ty: SymbolAt,
    own: Str,
    found: Ancestors,
    walked: HashSet<SymbolAt, FixedState>,
    pending: Vec<SymbolAt>,
}

#[derive(Debug, Clone, Copy)]
struct DeclaredBase {
    owner: Str,
    written: Str,
    written_from_root: bool,
}

impl Cascade<'_> {
    fn position(&self, at: SymbolAt) -> (u32, u32) {
        (at.file, self.graph.sym(at).line)
    }

    pub(crate) fn owner(&self, at: SymbolAt) -> Option<Str> {
        self.graph.sym(at).owner
    }

    fn folded_lines(&self, at: SymbolAt) -> impl Iterator<Item = u32> + Clone + '_ {
        self.graph.file(at.file).folded_lines(at.index)
    }

    fn body(&self, ty: SymbolAt) -> Home {
        let symbol = self.graph.sym(ty);
        Home {
            file: ty.file,
            start: symbol.line,
            end: symbol.end_line,
            alone_in_file: false,
            qualified: Some(symbol.qualified_name),
        }
    }

    fn home(&self, ty: SymbolAt) -> Home {
        let name = self.graph.sym(ty).name;
        let alone_in_file = !self
            .graph
            .in_file(self.named(name), ty.file)
            .iter()
            .any(|&other| other != ty && derives(self.graph.sym(other).kind));
        Home {
            alone_in_file,
            ..self.body(ty)
        }
    }

    fn in_body(&self, home: Home, at: SymbolAt) -> bool {
        let (file, line) = self.position(at);
        home.contains(file, line)
    }

    fn holds_declaration(&self, home: Home, at: SymbolAt, declarations: &[SymbolAt]) -> bool {
        declarations
            .iter()
            .any(|&declaration| self.in_body(home, declaration))
            || self
                .folded_lines(at)
                .any(|line| home.contains(at.file, line))
    }

    fn certifies(&self, home: Home, at: SymbolAt, declarations: &[SymbolAt]) -> bool {
        self.in_body(home, at)
            || self.holds_declaration(home, at, declarations)
            || (home.alone_in_file
                && at.file == home.file
                && declarations
                    .iter()
                    .all(|declaration| declaration.file == home.file))
    }

    pub(crate) fn reach(&self, call: &Call, candidates: &Candidates<'_>) -> Option<Reach> {
        if call.receiver.is_some() || call.written_from_root {
            return None;
        }
        let named = candidates.named;
        let caller = call.caller_at();
        let own = self
            .graph
            .file(call.file)
            .symbols
            .get(call.caller as usize)?
            .owner?;
        let mut reach = Reach {
            caller,
            own,
            own_type_body: None,
            out_of_line_home: None,
            ancestors: None,
            may_own_name: false,
            passes_interfaces: false,
            nearest_base: None,
        };
        if !self.bare_call_reaches_members() {
            return Some(reach);
        }

        let own_members = candidates.with_owner(self.graph, own);
        let (caller_type, declared_in_caller_file) =
            if self.conventions.owner_chain_separator.is_none()
                && (self.conventions.inherited_members != InheritedMembers::Unreached
                    || !own_members.is_empty())
            {
                self.caller_type(caller, own)
            } else {
                (None, true)
            };
        reach.own_type_body = caller_type.map(|ty| self.home(ty));
        reach.out_of_line_home = (!declared_in_caller_file).then(|| Home::whole_file(call.file));

        let mut members_of_own = own_members
            .iter()
            .copied()
            .filter(|&at| self.is_own_member(&reach, at))
            .peekable();
        let has_own_name = members_of_own.peek().is_some();
        let own_data_member = self.conventions.inherited_members == InheritedMembers::Found
            && named.iter().any(|&at| {
                self.graph.sym(at).kind == SymbolKind::Field
                    && self.is_own_member(&reach, at)
                    && self.declares_own(&reach, at)
            });
        let certainly_own = members_of_own.any(|at| self.declares_own(&reach, at));
        if !own_data_member && !certainly_own {
            reach.may_own_name = has_own_name;
            reach.ancestors = self.ancestors_of(own, caller_type);
            reach.passes_interfaces = self.passes_interfaces(&reach, caller_type, named);
            reach.nearest_base = caller_type
                .and(reach.ancestors.as_deref())
                .and_then(|up| self.nearest_base(named, own, up));
        }
        Some(reach)
    }

    // constraint: a simple name in a class is looked up in the class and its base classes, and in no interface, C#
    // standard `expressions.md`:434; the graph reads that only where one of them implements the name's member
    // explicitly, as elsewhere an interface's member may stand for one of a class outside the graph
    /// Whether a bare name written in the class `ty` finds no member of an interface above it, as one of `named`, a
    /// member of that class or of a type above it, is an explicit implementation.
    fn passes_interfaces(&self, reach: &Reach, ty: Option<SymbolAt>, named: &[SymbolAt]) -> bool {
        let is_at_or_above = |owner: Str| {
            owner == reach.own
                || (reach.ancestors.as_deref()).is_some_and(|up| up.owners.contains(&owner))
        };
        matches!(
            self.conventions.implements,
            Implements::ClassOrInterface { .. }
        ) && ty.is_none_or(|ty| self.graph.sym(ty).kind != SymbolKind::Interface)
            && named
                .iter()
                .any(|&at| self.owner(at).is_some_and(is_at_or_above) && self.is_explicit(at))
    }

    fn nearest_base(&self, named: &[SymbolAt], own: Str, up: &Ancestors) -> Option<Str> {
        let mut reached: HashSet<Str, FixedState> = HashSet::default();
        if self.conventions.inherited_members != InheritedMembers::Found
            || up.owners.len() < 2
            || up.owners.contains(&own)
            || up.homes.iter().any(|&(owner, _)| !reached.insert(owner))
        {
            return None;
        }
        let declaring = distinct(
            named
                .iter()
                .filter(|&&at| self.declares_inherited(up, at))
                .filter_map(|&at| self.owner(at)),
        );
        let mut nearest = declaring.iter().copied().filter(|&owner| {
            declaring
                .iter()
                .all(|&other| other == owner || up.derives_from(owner, other))
        });
        match (nearest.next(), nearest.next()) {
            (Some(owner), None) if declaring.len() > 1 => Some(owner),
            _ => None,
        }
    }

    fn caller_type(&self, caller: SymbolAt, own: Str) -> (Option<SymbolAt>, bool) {
        let file = caller.file;
        let located = self.located_types(own, file, |_| true);
        let first = located.first().copied();
        let declared_in_file = first.is_some_and(|ty| ty.file == file);
        let caller_type = self
            .body_holding(own, self.position(caller))
            .or_else(|| {
                self.declarations(caller)
                    .iter()
                    .map(|&declaration| self.position(declaration))
                    .chain(self.folded_lines(caller).map(|line| (file, line)))
                    .filter_map(|at| self.body_holding(own, at))
                    .min_by_key(|&ty| (self.graph.path_rank(ty.file), ty.index))
            })
            .or_else(|| (located.len() == 1).then_some(first).flatten());
        (caller_type, declared_in_file)
    }

    fn body_holding(&self, own: Str, position: (u32, u32)) -> Option<SymbolAt> {
        self.body_of_a_type_holding(own, position, derives)
    }

    // constraint: an owner's chain names a class alone, since a method's name alone binds a call to an interface or a
    // trait in a namespace, as `items.map()` of an array, which its type's body would hand to each type implementing it
    fn body_of_a_type_holding(
        &self,
        own: Str,
        (file, line): (u32, u32),
        is_one: impl Fn(SymbolKind) -> bool,
    ) -> Option<SymbolAt> {
        self.graph
            .in_file(self.last_named(own), file)
            .iter()
            .copied()
            .find(|&ty| {
                let symbol = self.graph.sym(ty);
                is_one(symbol.kind)
                    && self.body(ty).contains(file, line)
                    && (symbol.name == own
                        || symbol.kind == SymbolKind::Class && self.spells_chain(ty, own))
            })
    }

    /// The type, an enum among them, whose body in its own file holds `at`.
    pub(crate) fn type_around(&self, at: SymbolAt) -> Option<SymbolAt> {
        self.body_of_a_type_holding(self.owner(at)?, self.position(at), has_values)
    }

    /// The class whose body declares `at`, a member, read through a declaration where the member is defined outside
    /// its class, else the one class of its owner's name nearest its file; `None` where several tie.
    pub(crate) fn class_of(&self, at: SymbolAt) -> Option<SymbolAt> {
        derived(&self.classes, at, || self.find_class_of(at))
    }

    // constraint: a name a function block binds is in scope in the blocks contained in it, so a Python function nested
    // in a method reads the method's `self` (`Doc/reference/executionmodel.rst:105-109` of cpython)
    /// The class whose value the caller's own receiver names in the code of `at`: its own class, else, under
    /// [`NestedFunctions::InTheMethod`], that of the innermost method whose body holds it.
    fn class_in_scope(&self, at: SymbolAt) -> Option<SymbolAt> {
        self.class_of(at).or_else(|| {
            if self.conventions.nested_functions != NestedFunctions::InTheMethod {
                return None;
            }
            let (file, line) = self.position(at);
            (0..at.index)
                .rev()
                .map(|index| SymbolAt { file, index })
                .filter(|&outer| self.body(outer).contains(file, line))
                .find_map(|outer| self.class_of(outer))
        })
    }

    fn find_class_of(&self, at: SymbolAt) -> Option<SymbolAt> {
        let owner = self.owner(at)?;
        self.body_holding(owner, self.position(at))
            .or_else(|| {
                self.declarations(at)
                    .iter()
                    .find_map(|&declaration| self.body_holding(owner, self.position(declaration)))
            })
            .or_else(|| {
                self.folded_lines(at)
                    .find_map(|line| self.body_holding(owner, (at.file, line)))
            })
            .or_else(|| match self.located_types(owner, at.file, |_| true)[..] {
                [one] => Some(one),
                _ => None,
            })
    }

    pub(crate) fn is_own_member(&self, reach: &Reach, at: SymbolAt) -> bool {
        self.owner(at) == Some(reach.own)
            && !self.is_explicit(at)
            && (self.conventions.owner_chain_separator.is_none()
                || self.member_separator(at) == self.member_separator(reach.caller))
            && !self.in_another_body(reach, at)
    }

    // constraint: a simple name finds no explicit interface member implementation, which an access through its
    // interface alone reaches, C# standard `interfaces.md`:870
    /// Whether the member `at` names the interface whose member it implements, so that its bare name does not reach it.
    pub(crate) fn is_explicit(&self, at: SymbolAt) -> bool {
        let Implements::ClassOrInterface { explicit, .. } = self.conventions.implements else {
            return false;
        };
        (self.graph.sym(at).signature)
            .is_some_and(|signature| (explicit.0)(self.graph.strings.resolve(signature)))
    }

    /// Whether `method` and `other` write their parameters' types alike, as [`Implements::ClassOrInterface`] says.
    pub(crate) fn are_written_alike(&self, method: &StoredSymbol, other: &StoredSymbol) -> bool {
        let Implements::ClassOrInterface { alike, .. } = self.conventions.implements else {
            return false;
        };
        signatures(self.graph, method, other)
            .is_some_and(|(method, other)| (alike.0)(method, other))
    }

    fn in_another_body(&self, reach: &Reach, at: SymbolAt) -> bool {
        let Some(home) = reach.own_type_body else {
            return false;
        };
        let definition = self.canonical(at);
        let declarations = self.declarations(definition);
        if self.in_body(home, definition) || self.holds_declaration(home, definition, &declarations)
        {
            return false;
        }
        let another = |position: (u32, u32)| {
            self.body_holding(reach.own, position).is_some_and(|ty| {
                ty.file == home.file || Some(self.graph.sym(ty).qualified_name) != home.qualified
            })
        };

        another(self.position(definition))
            || declarations
                .iter()
                .any(|&declaration| another(self.position(declaration)))
            || self
                .folded_lines(definition)
                .any(|line| another((definition.file, line)))
    }

    fn declares_own(&self, reach: &Reach, at: SymbolAt) -> bool {
        let declarations = self.declarations(at);
        self.is_own_member(reach, at)
            && (self.conventions.owner_chain_separator.is_some()
                || [reach.own_type_body, reach.out_of_line_home]
                    .into_iter()
                    .flatten()
                    .any(|home| self.certifies(home, at, &declarations)))
    }

    fn constructs(&self, constructor: SymbolAt, ty: SymbolAt) -> bool {
        matches!(
            self.graph.sym(ty).kind,
            SymbolKind::Class | SymbolKind::Struct
        ) && self.owner(constructor) == Some(self.member_owner(ty))
            && (self.conventions.owner_chain_separator.is_some()
                || self
                    .constructor_types(constructor)
                    .is_some_and(|types| types.contains(&ty)))
    }

    fn member_separator(&self, at: SymbolAt) -> Option<&str> {
        let owner = self.graph.strings.resolve(self.owner(at)?);
        self.graph.qualifier(at)?.strip_prefix(owner)
    }

    /// Whether `at` is a member of the kind a receiver reaches first: a class's own method for a receiver on the class,
    /// and any other member for any other receiver. Every member is, where the language keeps no class's own methods
    /// apart.
    pub(crate) fn is_of_the_kind(&self, on_a_class: bool, at: SymbolAt) -> bool {
        self.conventions
            .class_member_separator
            .is_none_or(|separator| (self.member_separator(at) == Some(separator)) == on_a_class)
    }

    /// Of `owned`, the first member of the kind a receiver reaches first, else the first.
    pub(crate) fn first_of_the_kind(
        &self,
        on_a_class: bool,
        mut owned: impl Iterator<Item = SymbolAt> + Clone,
    ) -> Option<SymbolAt> {
        owned
            .clone()
            .find(|&at| self.is_of_the_kind(on_a_class, at))
            .or_else(|| owned.next())
    }

    fn declares_inherited(&self, up: &Ancestors, at: SymbolAt) -> bool {
        let Some(owner) = self.owner(at) else {
            return false;
        };
        let declarations = self.declarations(at);
        up.owners.contains(&owner)
            && !self.is_explicit(at)
            && (self.conventions.owner_chain_separator.is_some()
                || (up
                    .qualified_per_base
                    .get(&owner)
                    .is_some_and(Option::is_some)
                    && up.homes.iter().any(|&(base, home)| {
                        base == owner && self.certifies(home, at, &declarations)
                    })))
    }

    pub(crate) fn admits(&self, shape: &Shape, at: SymbolAt) -> bool {
        if self.is_unbound_namespace(at) {
            return false;
        }
        let owner = self.owner(at);
        let free = || owner.is_none() || self.stands_for_its_type(at);
        match shape {
            Shape::Free => free(),
            Shape::FreeFunction => free() && !is_value(self.graph.sym(at).kind),
            Shape::Global => {
                let symbol = self.graph.sym(at);
                free() && (owner.is_some() || symbol.qualified_name == symbol.name)
            }
            Shape::Member => owner.is_some(),
            Shape::Own(reach) => self.is_own_member(reach, at),
            Shape::Inherited(reach) => {
                owner.is_some_and(|owner| self.is_inherited_member(reach, at, owner))
            }
            Shape::FreeOrInherited(reach) => {
                free() || owner.is_some_and(|owner| self.is_inherited_member(reach, at, owner))
            }
            Shape::FreeOrEnclosing(own) => {
                free() || owner.is_some_and(|owner| self.chain_encloses(owner, *own))
            }
        }
    }

    fn is_inherited_member(&self, reach: &Reach, at: SymbolAt, owner: Str) -> bool {
        reach.ancestors.as_deref().is_some_and(|up| {
            up.owners.contains(&owner)
                && reach
                    .nearest_base
                    .is_none_or(|nearest| nearest == owner || !up.derives_from(nearest, owner))
        }) && (self.conventions.owner_chain_separator.is_none()
            || self.member_separator(at) == self.member_separator(reach.caller)
            || self
                .qualified(owner)
                .is_none_or(|ty| self.graph.sym(ty).kind != SymbolKind::Class))
            && self.is_handed_on(at)
            && !self.is_explicit(at)
            && !(reach.passes_interfaces && self.is_on_an_interface(at))
    }

    // constraint: a Kotlin class's scope holds the companion objects of its superclasses and never an interface's,
    // Kotlin specification scoping.md:88-96 and overload-resolution.md:42-44, and the jvm extraction qualifies an
    // interface's companion member through the companion
    /// Whether the type whose body declares the member `at` hands it on to the types that derive from it: every member
    /// but one of an interface that its qualified name places in a scope nested in the interface.
    fn is_handed_on(&self, at: SymbolAt) -> bool {
        let Some(ty) = self.class_of(at) else {
            return true;
        };
        let base = self.graph.sym(ty);
        base.kind != SymbolKind::Interface
            || self
                .graph
                .qualifier(at)
                .and_then(|qualifier| {
                    qualifier.strip_prefix(self.graph.strings.resolve(base.qualified_name))
                })
                .is_none_or(|between| !between.contains(|c: char| c.is_alphanumeric() || c == '_'))
    }

    fn chain_encloses(&self, outer: Str, inner: Str) -> bool {
        let Some(separator) = self.conventions.owner_chain_separator else {
            return false;
        };
        let strings = &self.graph.strings;
        strings
            .resolve(inner)
            .strip_prefix(strings.resolve(outer))
            .is_some_and(|rest| rest.starts_with(separator))
    }

    fn member_owner(&self, ty: SymbolAt) -> Str {
        let symbol = self.graph.sym(ty);
        match self.conventions.owner_chain_separator {
            Some(_) => symbol.qualified_name,
            None => symbol.name,
        }
    }

    /// What a base written in `child`'s scope names: where a language joins an owner chain, the qualified name of the
    /// symbol of a kind `base_kind` admits, `child` apart, that the lookup from that scope outward reaches first;
    /// elsewhere the base's last segment, whatever it names.
    pub(crate) fn base_owner(
        &self,
        child: SymbolAt,
        written: &str,
        base_kind: fn(SymbolKind) -> bool,
    ) -> Option<Str> {
        self.base_read(child, written, base_kind)
            .map(|(owner, _)| owner)
    }

    /// What [`Self::base_owner`] reads, and whether only the names the file's imports reach name it, no scope around
    /// `child` declaring it.
    pub(crate) fn base_read(
        &self,
        child: SymbolAt,
        written: &str,
        base_kind: fn(SymbolKind) -> bool,
    ) -> Option<(Str, bool)> {
        let Some(separator) = self.conventions.owner_chain_separator else {
            return (self.graph.strings.get(last_segment(written))).map(|owner| (owner, false));
        };
        let enclosing = self.graph.enclosing_scope(child, separator);
        let (mut scope, name) = written
            .strip_prefix(separator)
            .map_or((enclosing, written), |rooted| (None, rooted));
        if let Some(imported) = self.imported_base(child, name, base_kind) {
            return imported.ok().map(|owner| (owner, true));
        }

        loop {
            let Some(at) = scope else {
                return (self.base_named(name, base_kind).map(|owner| (owner, false))).or_else(
                    || (self.reached_base(child.file, name, base_kind)).map(|owner| (owner, true)),
                );
            };
            if let Some(owner) = self.base_named(&format!("{at}{separator}{name}"), base_kind)
                && (self.qualified_as(owner))
                    .any(|other| other != child && base_kind(self.graph.sym(other).kind))
            {
                return Some((owner, false));
            }
            scope = at.rsplit_once(separator).map(|(outer, _)| outer);
        }
    }

    /// The innermost function around `child` that holds a definition `named` lists local to it, which a name written in
    /// `child` reaches first; `None` where no function around `child` holds one.
    pub(crate) fn innermost_local_scope(
        &self,
        child: SymbolAt,
        named: impl Iterator<Item = SymbolAt>,
    ) -> Option<SymbolAt> {
        self.innermost_local_scope_from(self.local_scope(child), named)
    }

    /// The innermost function among `scope` and those around it that holds a definition `named` lists local to it,
    /// which a name written in the body of `scope` reaches first; `None` where none holds one.
    pub(crate) fn innermost_local_scope_from(
        &self,
        scope: Option<SymbolAt>,
        named: impl Iterator<Item = SymbolAt>,
    ) -> Option<SymbolAt> {
        let around: Vec<SymbolAt> =
            std::iter::successors(scope, |&scope| self.local_scope(scope)).collect();
        named
            .filter_map(|at| {
                let scope = self.local_scope(at)?;
                let depth = around.iter().position(|&function| function == scope)?;
                Some((depth, scope))
            })
            .min_by_key(|&(depth, _)| depth)
            .map(|(_, scope)| scope)
    }

    // constraint: a definition local to a body is in scope only inside the function around it, where it hides every
    // namesake of an outer scope, as Python and Rust scope a name a function body binds
    /// Whether a name written where `innermost` was taken reaches `at`: a definition local to a body from inside that
    /// function, any other where no function around holds one of the name.
    pub(crate) fn in_local_scope(&self, innermost: Option<SymbolAt>, at: SymbolAt) -> bool {
        self.local_scope(at) == innermost
    }

    /// Whether the parent `child` writes as `written` may name a type: never `child` itself, and of its own file only
    /// the one that a scope around `child` declares, as [`Self::base_read`] reads it, where one does.
    pub(crate) fn parent_in_scope(
        &self,
        child: SymbolAt,
        written: Str,
    ) -> impl Fn(SymbolAt) -> bool + '_ {
        let innermost = self.parent_scope(child, written);
        let named = self.graph.strings.resolve(written);
        let read = self.base_read(child, named, hands_members_on);
        move |at| {
            at != child
                && self.in_local_scope(innermost, at)
                && (at.file != child.file
                    || read
                        .is_none_or(|(owner, imported)| imported || self.member_owner(at) == owner))
        }
    }

    /// The function around a symbol local to a body: the nearest one before it in its file that spans it, else its
    /// holder; `None` for a symbol no body holds.
    pub(crate) fn local_scope(&self, local: SymbolAt) -> Option<SymbolAt> {
        let holder = self.holder(local)?;
        let around = (holder.index..local.index)
            .rev()
            .map(|index| SymbolAt::new(local.file, index))
            .find(|&at| {
                matches!(
                    self.graph.sym(at).kind,
                    SymbolKind::Function | SymbolKind::Method
                ) && self.encloses(at, local)
            });
        Some(around.unwrap_or(holder))
    }

    /// The innermost function whose body declares the type `at`.
    pub(crate) fn function_around(&self, at: SymbolAt) -> Option<SymbolAt> {
        let local_types = derived(&self.local_types, at.file, || self.types_in_bodies(at.file));
        let index = local_types
            .binary_search_by_key(&at.index, |&(ty, _)| ty)
            .ok()?;
        Some(SymbolAt::new(at.file, local_types[index].1))
    }

    fn types_in_bodies(&self, file: u32) -> LocalTypes {
        let mut functions: Vec<SymbolAt> = Vec::new();
        let mut types = Vec::new();
        for (index, symbol) in (0..).zip(&self.graph.file(file).symbols) {
            let at = SymbolAt::new(file, index);
            while functions
                .pop_if(|around| !self.encloses(*around, at))
                .is_some()
            {}
            if matches!(symbol.kind, SymbolKind::Function | SymbolKind::Method) {
                functions.push(at);
            } else if symbol.kind.is_type()
                && let Some(around) = functions.last()
            {
                types.push((index, around.index));
            }
        }
        types.into()
    }

    pub(crate) fn encloses(&self, outer: SymbolAt, inner: SymbolAt) -> bool {
        let (outer_symbol, inner_symbol) = (self.graph.sym(outer), self.graph.sym(inner));
        outer.file == inner.file
            && outer_symbol.line <= inner_symbol.line
            && inner_symbol.end_line <= outer_symbol.end_line
    }

    // constraint: a from-import binds the name it takes to the imported module's attribute of that name, so a base
    // whose first name an import binds starts with the definition that name leads to through the file's imports,
    // and a name that leads outside the repository names none
    /// What `written`, a base `child` writes, names where an import binds its first name around `child`: a definition
    /// of a kind `base_kind` admits, or a miss. `None` where no import the graph can follow does.
    fn imported_base(
        &self,
        child: SymbolAt,
        written: &str,
        base_kind: fn(SymbolKind) -> bool,
    ) -> Option<Result<Str, Miss>> {
        let (head, rest) = self.split_base(written)?;
        let found = self.imported_parent(child, head)?;
        Some(found.and_then(|(at, _)| {
            let definition = self.graph.sym(at);
            let owner = if rest.is_none() {
                base_kind(definition.kind).then_some(definition.qualified_name)
            } else {
                self.base_below(definition.qualified_name, rest, base_kind)
            };
            owner.ok_or(Miss::Undefined)
        }))
    }

    /// What `written`, a base the code of `file` writes, names where its first name is the module-level type of the
    /// name that the imports of `file` reach, under a language whose modules import the names they use.
    fn reached_base(
        &self,
        file: u32,
        written: &str,
        base_kind: fn(SymbolKind) -> bool,
    ) -> Option<Str> {
        if self.conventions.value_uses != ValueUses::Imported {
            return None;
        }
        let (head, rest) = self.split_base(written)?;
        self.base_below(self.nearest_reached(file, head)?, rest, base_kind)
    }

    fn split_base<'w>(&self, written: &'w str) -> Option<(Str, Option<&'w str>)> {
        let (head, rest) = written
            .split_once(self.conventions.owner_chain_separator?)
            .unzip();
        Some((self.graph.strings.get(head.unwrap_or(written))?, rest))
    }

    fn base_below(
        &self,
        owner: Str,
        rest: Option<&str>,
        base_kind: fn(SymbolKind) -> bool,
    ) -> Option<Str> {
        let separator = self.conventions.owner_chain_separator?;
        let owner = self.graph.strings.resolve(owner);
        let Some(rest) = rest else {
            return self.base_named(owner, base_kind);
        };
        self.base_named(&format!("{owner}{separator}{rest}"), base_kind)
    }

    // constraint: a file reaches the types it imports itself before those they import in turn, and of two such types at
    // one depth neither is known to be the one bound
    /// The qualified name of the module-level type `name` that the imports of `file` reach; `None` where one of them
    /// binds the name outside the repository, or where the runtime answers it.
    fn nearest_reached(&self, file: u32, name: Str) -> Option<Str> {
        let separator = self.conventions.owner_chain_separator?;
        if self.binding(file, name) == Some(None) || self.is_native(name) {
            return None;
        }
        let (includes, closure) = (self.includes(file), self.closure(file));
        let nested = |at: SymbolAt| {
            (self.graph.enclosing_scope(at, separator))
                .and_then(|scope| self.graph.strings.get(scope))
                .is_some_and(|scope| self.qualified(scope).is_some())
        };
        let depth = |at: SymbolAt| {
            if nested(at) || self.holder(at).is_some() {
                None
            } else if at.file == file || includes.contains(&at.file) {
                Some(0)
            } else {
                closure.binary_search(&at.file).is_ok().then_some(1)
            }
        };
        let named = self.named(name).iter().copied();
        let nearest = named.clone().filter_map(depth).min()?;
        let mut owners = named
            .filter(|&at| depth(at) == Some(nearest))
            .map(|at| self.graph.sym(at).qualified_name);
        let owner = owners.next()?;
        owners.all(|other| other == owner).then_some(owner)
    }

    // constraint: a class body and a function body bind their names ahead of the module (`Doc/reference/
    // executionmodel.rst` of cpython, Resolution of names), whichever way the module binds them
    /// What the imports bind `written`, a parent `child` writes, to around `child`, as
    /// [`reached_through_imports`](Self::reached_through_imports) states, under [`ModuleMembers::Reached`]; `None` too
    /// where a function or a class around `child` defines the name.
    pub(crate) fn imported_parent(
        &self,
        child: SymbolAt,
        written: Str,
    ) -> Option<Result<Bound, Miss>> {
        if !self.modules_are_namespaces() {
            return None;
        }
        let classes = self.classes_around(child);
        let around = (classes.first().copied())
            .or_else(|| self.local_scope(child))
            .unwrap_or_else(|| SymbolAt::new(child.file, FILE_SCOPE.0));
        let found = self.reached_through_imports(around, written)?;
        let defines = |&class: &SymbolAt| {
            self.members_named(class, written)
                .any(|at| at != child && derives(self.graph.sym(at).kind))
        };
        let is_nearer = !self.imports_in_its_body(around, written)
            && (classes.iter().any(defines) || self.parent_scope(child, written).is_some());
        (!is_nearer).then_some(found)
    }

    /// The classes whose bodies hold the class `child`, the innermost first.
    fn classes_around(&self, child: SymbolAt) -> Vec<SymbolAt> {
        let Some(separator) = self.conventions.owner_chain_separator else {
            return Vec::new();
        };
        std::iter::successors(self.graph.enclosing_scope(child, separator), |scope| {
            scope.rsplit_once(separator).map(|(outer, _)| outer)
        })
        .map_while(|scope| {
            (self.qualified_as(self.graph.strings.get(scope)?))
                .find(|&at| derives(self.graph.sym(at).kind) && self.encloses(at, child))
        })
        .collect()
    }

    /// The definitions of `name` directly in the body of `class`.
    fn members_named(&self, class: SymbolAt, name: Str) -> impl Iterator<Item = SymbolAt> + '_ {
        let around = self.graph.sym(class).qualified_name;
        let separator = self.conventions.owner_chain_separator.unwrap_or(".");
        (self
            .graph
            .in_file(self.named(name), class.file)
            .iter()
            .copied())
        .filter(move |&at| {
            self.graph.enclosing_scope(at, separator) == Some(self.graph.strings.resolve(around))
                && self.encloses(class, at)
        })
    }

    fn base_named(&self, qualified: &str, base_kind: fn(SymbolKind) -> bool) -> Option<Str> {
        let qualified = self.graph.strings.get(qualified)?;
        let at = self.qualified(qualified)?;
        base_kind(self.graph.sym(at).kind).then_some(qualified)
    }

    fn located_types(
        &self,
        name: Str,
        file: u32,
        matches: impl Fn(SymbolAt) -> bool,
    ) -> Vec<SymbolAt> {
        let types: Vec<SymbolAt> = self
            .named(name)
            .iter()
            .copied()
            .filter(|&at| derives(self.graph.sym(at).kind) && matches(at))
            .collect();
        if types.is_empty() {
            return types;
        }
        let distance = self.distance_from(file);
        let nearest = types.iter().map(|&at| distance(at)).min();
        types
            .into_iter()
            .filter(|&at| Some(distance(at)) == nearest)
            .collect()
    }

    pub(crate) fn distance_from(&self, file: u32) -> impl Fn(SymbolAt) -> u8 + '_ {
        let included = self.closure(file);
        let dir = self.graph.file(file).dir;
        move |at| {
            if at.file == file {
                0
            } else if included.binary_search(&at.file).is_ok() {
                1
            } else if self.graph.file(at.file).dir == dir {
                2
            } else {
                FAR
            }
        }
    }

    fn located_base_types(&self, base: DeclaredBase, child: SymbolAt) -> Vec<SymbolAt> {
        let strings = &self.graph.strings;
        let written = strings.resolve(base.written);
        let qualified_as = |qualified: &str| -> Vec<SymbolAt> {
            let Some(qualified) = strings.get(qualified) else {
                return Vec::new();
            };
            self.located_types(base.owner, child.file, |ty| {
                self.graph.sym(ty).qualified_name == qualified
            })
        };
        if base.written_from_root {
            return qualified_as(written);
        }

        let Some(separator) = self.conventions.scope_separator else {
            return self.located_types(base.owner, child.file, |_| true);
        };
        let mut scope = self.graph.enclosing_scope(child, separator);
        while let Some(at) = scope {
            let found = qualified_as(&format!("{at}{separator}{written}"));
            if !found.is_empty() {
                return found;
            }
            scope = at.rsplit_once(separator).map(|(outer, _)| outer);
        }
        if written.contains(separator) {
            qualified_as(written)
        } else {
            self.located_types(base.owner, child.file, |_| true)
        }
    }

    fn declared_bases(&self, child: SymbolAt) -> Vec<DeclaredBase> {
        self.graph
            .file(child.file)
            .parents_of(child.index)
            .iter()
            .filter_map(|parent| {
                let spelled = self.graph.strings.resolve(parent.written);
                let owner = self.base_owner(child, spelled, hands_members_on)?;
                Some(self.declared_base(child, parent, owner))
            })
            .collect()
    }

    fn declared_base(&self, child: SymbolAt, parent: &Parent, owner: Str) -> DeclaredBase {
        let (written, written_from_root) = self.parent_from_root(child, parent);
        DeclaredBase {
            owner,
            written,
            written_from_root,
        }
    }

    fn ancestors_of(&self, own: Str, caller_type: Option<SymbolAt>) -> Option<Rc<Ancestors>> {
        if self.conventions.inherited_members == InheritedMembers::Unreached {
            return None;
        }
        caller_type.map_or_else(|| self.owner_ancestors(own), |ty| self.type_ancestors(ty))
    }

    /// Whether a base the type declares, or a base of one of those, is a class of the owner's name.
    pub(crate) fn has_ancestor(&self, ty: SymbolAt, owner: Str) -> bool {
        self.type_ancestors(ty)
            .is_some_and(|up| up.owners.contains(&owner))
    }

    /// Whether a type above `ty` that the graph holds owns `at`.
    pub(crate) fn has_owner_above(&self, ty: SymbolAt, at: SymbolAt) -> bool {
        let owner = self.owner(at);
        self.type_ancestors(ty).is_some_and(|up| {
            (up.homes.iter()).any(|&(base, home)| owner == Some(base) && home.file == at.file)
        })
    }

    /// Whether a type above `ty` that the graph holds has the qualified name `qualified`.
    pub(crate) fn has_located_ancestor(&self, ty: SymbolAt, qualified: Str) -> bool {
        self.type_ancestors(ty).is_some_and(|up| {
            up.homes
                .iter()
                .any(|&(_, home)| home.qualified == Some(qualified))
        })
    }

    /// The types the graph holds that `written` may name in `file`: those of that qualified name, or of the one that
    /// the type alias it names stands for, else those of its last name; `None` where the last name is also that of a
    /// type alias that `written` may name and no type is read for, which may stand for any type.
    pub(crate) fn types_meant(&self, file: u32, written: Str) -> Option<Vec<SymbolAt>> {
        let strings = &self.graph.strings;
        let types = |at: &SymbolAt| has_values(self.graph.sym(*at).kind);
        let named = strings.resolve(self.unaliased(file, written));
        let rooted = named.strip_prefix('.');
        let path = strings.get(rooted.unwrap_or(named));
        let exact: Vec<SymbolAt> = (path.into_iter())
            .flat_map(|path| self.qualified_as(path))
            .filter(types)
            .collect();
        if rooted.is_some() || !exact.is_empty() {
            return Some(exact);
        }
        let (scope, last) = split_scope(named);
        let named = (strings.get(last)).map_or(&[][..], |last| self.named(last));
        let may_be_included = self.may_be_included(file, scope);
        let is_an_alias = |&at: &SymbolAt| {
            let symbol = self.graph.sym(at);
            symbol.kind == SymbolKind::TypeAlias
                && (may_be_included || Some(symbol.qualified_name) == path)
        };
        (!named.iter().any(is_an_alias)).then(|| named.iter().copied().filter(types).collect())
    }

    /// Whether one of `types` is one of `wanted`, or its bases lead to one, each base read as every type it may name;
    /// `None` where none does and a base may be of any type.
    pub(crate) fn lead_to(&self, types: Vec<SymbolAt>, wanted: &[SymbolAt]) -> Option<bool> {
        let base_types = |base: DeclaredBase, ty: SymbolAt| {
            Some(self.located_base_types(base, ty))
                .filter(|located| !located.is_empty())
                .or_else(|| self.types_meant(ty.file, base.written))
        };
        let mut walked: HashSet<SymbolAt, FixedState> = HashSet::default();
        let mut pending = types;
        let mut known = true;
        while let Some(ty) = pending.pop() {
            if wanted.contains(&ty) {
                return Some(true);
            }
            if !walked.insert(ty) {
                continue;
            }
            for base in self.declared_bases(ty) {
                match base_types(base, ty) {
                    Some(types) => pending.extend(types),
                    None => known = false,
                }
            }
        }
        known.then_some(false)
    }

    fn type_ancestors(&self, ty: SymbolAt) -> Option<Rc<Ancestors>> {
        derived(&self.type_ancestors, ty, || {
            self.walk_type_ancestors(ty).map(Rc::new)
        })
    }

    fn walk_type_ancestors(&self, ty: SymbolAt) -> Option<Ancestors> {
        if self.declared_bases(ty).is_empty() {
            return None;
        }
        let mut walk = TypeWalk {
            ty,
            own: self.member_owner(ty),
            found: Ancestors::default(),
            walked: HashSet::default(),
            pending: vec![ty],
        };
        walk.walked.insert(ty);
        while let Some(next) = walk.pending.pop() {
            for base in self.declared_bases(next) {
                self.walk_base(&mut walk, next, base);
            }
        }
        Some(walk.found)
    }

    fn walk_base(&self, walk: &mut TypeWalk, next: SymbolAt, base: DeclaredBase) {
        let qualified = |at: SymbolAt| self.graph.sym(at).qualified_name;
        let located = self.located_base_types(base, next);
        let names_another_type = located.is_empty()
            && self
                .named(base.owner)
                .iter()
                .any(|&at| derives(self.graph.sym(at).kind));
        let located_others: Vec<SymbolAt> = located
            .iter()
            .copied()
            .filter(|&at| base.owner != walk.own || qualified(at) != qualified(walk.ty))
            .collect();
        if (base.owner != walk.own || !located_others.is_empty()) && !names_another_type {
            walk.found.owners.insert(base.owner);
            walk.found
                .bases_of
                .entry(self.member_owner(next))
                .or_default()
                .insert(base.owner);
            for &at in &located_others {
                walk.found.homes.insert((base.owner, self.home(at)));
                agree(
                    &mut walk.found.qualified_per_base,
                    base.owner,
                    Some(qualified(at)),
                );
            }
        }
        let walked = &mut walk.walked;
        walk.pending
            .extend(located.into_iter().filter(|&at| walked.insert(at)));
    }

    pub(crate) fn owner_derives_from(&self, own: Str, owner: Str) -> bool {
        own == owner
            || self
                .owner_ancestors(own)
                .is_some_and(|up| up.owners.contains(&owner))
    }

    /// Whether a class `own` names derives from a base the graph holds no type of, whose members the graph cannot see.
    pub(crate) fn derives_from_a_type_not_held(&self, own: Str) -> bool {
        self.owner_ancestors(own).is_some_and(|up| {
            (up.owners.iter()).any(|&base| {
                !self
                    .named(base)
                    .iter()
                    .any(|&at| self.graph.sym(at).kind.is_type())
            })
        })
    }

    pub(crate) fn owner_ancestors(&self, own: Str) -> Option<Rc<Ancestors>> {
        derived(&self.owner_ancestors, own, || {
            match self.conventions.owner_chain_separator {
                Some(_) => self.chain_ancestors(own),
                None => self.union_of_type_ancestors(own),
            }
            .map(Rc::new)
        })
    }

    fn union_of_type_ancestors(&self, own: Str) -> Option<Ancestors> {
        let mut union: Option<Ancestors> = None;
        for &ty in self.named(own) {
            let Some(up) = self.type_ancestors(ty) else {
                continue;
            };
            let union = union.get_or_insert_with(Ancestors::default);
            union.owners.extend(&up.owners);
            union.homes.extend(&up.homes);
            for (&base, &qualified) in &up.qualified_per_base {
                agree(&mut union.qualified_per_base, base, qualified);
            }
        }
        union
    }

    fn chain_ancestors(&self, own: Str) -> Option<Ancestors> {
        let first = self.chain_bases(own);
        if first.is_empty() {
            return None;
        }
        let mut found = Ancestors::default();
        let mut pending = first;
        while let Some(next) = pending.pop() {
            if next != own && found.owners.insert(next) {
                pending.extend(self.chain_bases(next));
            }
        }
        Some(found)
    }

    fn chain_bases(&self, owner: Str) -> Vec<Str> {
        let Some(separator) = self.conventions.owner_chain_separator else {
            return Vec::new();
        };
        let written = self.graph.strings.resolve(owner);
        let last = written.rsplit(separator).next().unwrap_or(written);
        let Some(last) = self.graph.strings.get(last) else {
            return Vec::new();
        };
        self.named(last)
            .iter()
            .copied()
            .filter(|&at| self.graph.sym(at).qualified_name == owner)
            .flat_map(|at| self.declared_bases(at))
            .map(|base| base.owner)
            .collect()
    }

    pub(crate) fn shape(
        &self,
        call: &Call,
        candidates: &(impl Iterator<Item = SymbolAt> + Clone),
        reach: Option<&Reach>,
    ) -> Shape {
        let any = |shape: &Shape| candidates.clone().any(|at| self.admits(shape, at));

        if call.receiver.is_some() {
            return if self.takes_a_member_alone(call)
                || call.names_a_runtime_method
                || (!self.through_a_module(call) && any(&Shape::Member))
            {
                Shape::Member
            } else {
                Shape::FreeFunction
            };
        }
        if call.written_from_root {
            return Shape::Global;
        }

        let own = reach.and_then(|reach| {
            let own = Shape::Own(reach.clone());
            if any(&own) {
                return Some(own);
            }
            let inherited = Shape::Inherited(reach.clone());
            let up = reach.ancestors.as_deref().filter(|_| any(&inherited))?;
            let found_first = || {
                !reach.may_own_name
                    && candidates
                        .clone()
                        .filter(|&at| self.admits(&inherited, at))
                        .all(|at| self.declares_inherited(up, at))
            };
            match self.conventions.inherited_members {
                InheritedMembers::Found if found_first() => Some(inherited),
                InheritedMembers::Found | InheritedMembers::Admitted => {
                    Some(Shape::FreeOrInherited(reach.clone()))
                }
                _ => None,
            }
        });
        match (own, reach) {
            (Some(shape), Some(reach))
                if self.implicit_receiver()
                    || (!any(&Shape::Free)
                        && (self.bare_call_reaches_own_type() || self.in_own_namespace(reach))) =>
            {
                shape
            }
            (_, Some(reach)) if self.conventions.bare_call_reaches_enclosing_owners => {
                Shape::FreeOrEnclosing(reach.own)
            }
            _ => Shape::Free,
        }
    }

    // constraint: a type of that name the caller's file neither holds nor includes is a namesake, as a minified
    // bundle's `class $` is of jQuery's `$`, and in generated code a name says nothing of what it holds
    fn receiver_names_a_type(&self, call: &Call) -> bool {
        let strings = &self.graph.strings;
        let written = call
            .receiver
            .map_or("", |receiver| strings.resolve(receiver));
        if written.is_empty() || self.graph.flags(call.caller_at()).is_generated() {
            return false;
        }
        let last = (self.conventions.owner_chain_separator)
            .and_then(|separator| written.rsplit(separator).next())
            .unwrap_or(written);
        strings.get(last).is_some_and(|last| {
            (self.named(last).iter())
                .any(|&at| self.graph.sym(at).kind.is_type() && self.sees(call.file, at))
        })
    }

    fn takes_a_member_alone(&self, call: &Call) -> bool {
        match self.conventions.member_calls {
            MemberCalls::NearbyFreeFunctionsUnlessTyped => self.receiver_names_a_type(call),
            MemberCalls::Members
            | MemberCalls::MembersOrExtensions(_)
            | MemberCalls::MembersOrTypedExtensions(_) => true,
            MemberCalls::ModulePaths => !self.receiver_names_a_module(call),
            _ => false,
        }
    }

    /// The path a call through a module spells, where only a module's path reaches a free function and the language
    /// joins an owner chain.
    pub(crate) fn module_path(&self, call: &Call) -> Option<&str> {
        self.conventions.owner_chain_separator?;
        let receiver = call.receiver.filter(|_| self.through_a_module(call))?;
        Some(self.graph.strings.resolve(receiver))
    }

    // constraint: a path through a module names a member, or an item of the caller's own file, only where the item's
    // qualified name ends with the path, as an inline module's `m::f` does for `m::f()`; another member of the name, or
    // another item of the name in that file, is a namesake the path does not reach
    pub(crate) fn path_names(&self, (call, path): (&Call, Option<&str>), at: SymbolAt) -> bool {
        let (Some(path), Some(separator)) = (path, self.conventions.owner_chain_separator) else {
            return true;
        };
        let symbol = self.graph.sym(at);
        if symbol.owner.is_none() && at.file != call.file {
            return true;
        }
        let strings = &self.graph.strings;
        (strings.resolve(symbol.qualified_name))
            .strip_suffix(strings.resolve(symbol.name))
            .and_then(|scope| scope.strip_suffix(separator))
            .and_then(|scope| scope.strip_suffix(path))
            .is_some_and(|before| before.is_empty() || before.ends_with(separator))
    }

    // constraint: where only a module's path reaches a free function, a call written without a path reaches a free item
    // of an inline module of its own file only from inside that module's body, as Rust's `rng()` outside `mod test`
    // does not reach `test::rng`; a member it reaches through a value of its type wherever the type is in scope, so
    // only a member of a private type of a module the call is outside of is out of its reach, and such a member still
    // leaves the call ambiguous, since the value's type is unknown
    /// What a call binds among the items of its own file, `in_file`: the one its path names and it reaches.
    pub(crate) fn same_file_target(
        &self,
        path: (&Call, Option<&str>),
        in_file: &[SymbolAt],
        reach: Option<&Reach>,
    ) -> Option<SymbolAt> {
        let line = self.line_without_a_path(path);
        let reached = (in_file.iter().copied()).filter(|&at| {
            self.path_names(path, at)
                && line.is_none_or(|line| self.owner(at).is_some() || self.held_around(at, line))
        });
        let at = self.scoped_target(path.0, reached, reach)?;
        line.is_none_or(|line| self.member_in_reach(at, line))
            .then_some(at)
    }

    /// The line a call written without a path stands on where only a module's path reaches a free function, its
    /// caller's for a call with no line of its own.
    fn line_without_a_path(&self, (call, path): (&Call, Option<&str>)) -> Option<u32> {
        if self.conventions.member_calls != MemberCalls::ModulePaths || path.is_some() {
            return None;
        }
        Some(match call.line {
            0 => (self.graph.file(call.file).symbols)
                .get(call.caller as usize)
                .map_or(0, |caller| caller.line),
            line => line,
        })
    }

    /// Whether every inline module around `at` holds `line` of its file.
    pub(crate) fn held_around(&self, at: SymbolAt, line: u32) -> bool {
        let (Some(separator), Some(scope)) = (
            self.conventions.owner_chain_separator,
            self.graph.qualifier(at),
        ) else {
            return true;
        };
        let strings = &self.graph.strings;
        (scope
            .split(separator)
            .filter_map(|segment| strings.get(segment)))
        .flat_map(|segment| self.graph.in_file(self.named(segment), at.file))
        .all(|&module| {
            let home = self.body(module);
            self.graph.sym(module).kind != SymbolKind::Namespace
                || !self.in_body(home, at)
                || home.contains(at.file, line)
        })
    }

    /// Whether a call on `line` reaches the member `at` through a value: not where its owner is a private type of a
    /// module that does not hold the line.
    fn member_in_reach(&self, at: SymbolAt, line: u32) -> bool {
        let (Some(owner), Some(separator)) =
            (self.owner(at), self.conventions.owner_chain_separator)
        else {
            return true;
        };
        let strings = &self.graph.strings;
        let written = strings.resolve(owner);
        let Some(name) = written
            .rsplit(separator)
            .next()
            .and_then(|name| strings.get(name))
        else {
            return true;
        };
        (self.graph.in_file(self.named(name), at.file).iter()).all(|&ty| {
            let symbol = self.graph.sym(ty);
            symbol.exported()
                || !symbol.kind.is_type()
                || symbol.qualified_name != owner
                || self.held_around(ty, line)
        })
    }

    // constraint: where only a module's path reaches a free function, a path through a module reaches a member only
    // through the owner its receiver names, which the receiver's tiers bind, so it is a call of a free function
    fn through_a_module(&self, call: &Call) -> bool {
        self.conventions.member_calls == MemberCalls::ModulePaths
            && self.receiver_names_a_module(call)
    }

    fn receiver_names_a_module(&self, call: &Call) -> bool {
        let Some(receiver) = self.named_receiver(call) else {
            return false;
        };
        let receiver = self.graph.strings.resolve(receiver);
        let last = self
            .conventions
            .owner_chain_separator
            .and_then(|separator| receiver.rsplit(separator).next())
            .unwrap_or(receiver);
        last.starts_with(|first: char| first.is_ascii_lowercase() || first == '_')
            && !self
                .conventions
                .own_type_receivers
                .is_some_and(|own| own.contains(&receiver))
    }

    fn in_own_namespace(&self, reach: &Reach) -> bool {
        let strings = &self.graph.strings;
        let own = strings.resolve(reach.own);
        let separator = self.conventions.owner_chain_separator;
        let chain_ends = std::iter::successors(Some(own), |chain| {
            separator
                .and_then(|separator| chain.split_once(separator))
                .map(|(_, end)| end)
        });
        chain_ends
            .filter_map(|end| strings.get(end))
            .flat_map(|end| self.named(end))
            .any(|&at| {
                let namespace = self.graph.sym(at);
                namespace.kind == SymbolKind::Namespace
                    && namespace.qualified_name == reach.own
                    && self.in_body(self.body(at), reach.caller)
            })
    }

    pub(crate) fn scoped_target(
        &self,
        call: &Call,
        candidates: impl Iterator<Item = SymbolAt> + Clone,
        reach: Option<&Reach>,
    ) -> Option<SymbolAt> {
        match self.scoped(call, candidates, reach) {
            Scoped::One(at) => Some(at),
            Scoped::Nothing | Scoped::Several => None,
        }
    }

    pub(crate) fn scoped(
        &self,
        call: &Call,
        candidates: impl Iterator<Item = SymbolAt> + Clone,
        reach: Option<&Reach>,
    ) -> Scoped {
        let targets = self.call_targets(call, candidates);
        let shape = match self.shape(call, &targets, reach) {
            Shape::FreeOrInherited(_) | Shape::FreeOrEnclosing(_) => Shape::Free,
            shape => shape,
        };
        let mut admitted = targets.filter(|&at| self.admits(&shape, at));
        let Some(first) = admitted.next() else {
            return Scoped::Nothing;
        };
        let owner = self.owner(first);
        if !admitted.clone().all(|at| self.owner(at) == owner) {
            return self.one_owner_reached_by_name(call, std::iter::once(first).chain(admitted));
        }

        let one = match &shape {
            Shape::Own(reach) if reach.own_type_body.is_some_and(|home| !home.alone_in_file) => {
                std::iter::once(first)
                    .chain(admitted)
                    .find(|&at| self.declares_own(reach, at))
                    .unwrap_or(first)
            }
            _ if call.receiver.is_some() => std::iter::once(first)
                .chain(admitted)
                .find(|&at| self.is_of_the_kind(call.on_a_class, at))
                .unwrap_or(first),
            _ => first,
        };
        // constraint: a C++ member call on a value of no class the walk sees, inside a member of its own name, most
        // often forwards to the namesake on another object, which no scope tier offers before the caller; where the
        // caller alone answers the name, the call most often recurses over a value of the caller's class
        if (self.guesses_no_member_near(call) && self.forwards_past_the_caller(call, one))
            || self.own_member_behind_a_field(call, one)
        {
            self.passed_over_the_caller.set(true);
            return Scoped::Nothing;
        }
        Scoped::One(one)
    }

    // constraint: only a tie between owners drops a table's member, since an importer can bind the table under
    // another name, `let sheets = require(...)`, and still reach the member where no other owner offers one
    fn one_owner_reached_by_name(
        &self,
        call: &Call,
        admitted: impl Iterator<Item = SymbolAt>,
    ) -> Scoped {
        let (UntypedOwners::Tables, Some(receiver)) =
            (self.conventions.untyped_owners, call.receiver)
        else {
            return Scoped::Several;
        };
        let own = self
            .graph
            .file(call.file)
            .symbols
            .get(call.caller as usize)
            .and_then(|caller| caller.owner);
        let mut reached = admitted.filter(|&at| {
            self.owner(at).is_some_and(|owner| {
                own == Some(owner)
                    || self.spells(receiver, owner)
                    || self
                        .named(owner)
                        .iter()
                        .any(|&ty| self.graph.sym(ty).kind.is_type())
            })
        });
        let Some(first) = reached.next() else {
            return Scoped::Several;
        };
        let owner = self.owner(first);
        if reached.all(|at| self.owner(at) == owner) {
            Scoped::One(first)
        } else {
            Scoped::Several
        }
    }

    pub(crate) fn one_callable(
        &self,
        shape: &Shape,
        candidates: impl Iterator<Item = SymbolAt> + Clone,
    ) -> Option<SymbolAt> {
        let mut admitted = candidates.clone().filter(|&at| self.admits(shape, at));
        let first = admitted.next()?;
        let lookup_finds_first = self.implicit_receiver()
            && match shape {
                Shape::Own(reach) => admitted
                    .clone()
                    .chain([first])
                    .all(|at| self.declares_own(reach, at)),
                Shape::Inherited(_) => true,
                _ => false,
            };
        let names_a_function = self.conventions.free_functions == FreeFunctions::OwnNamespaceFirst
            && matches!(shape, Shape::Free);

        if lookup_finds_first || names_a_function {
            self.is_one_counted(shape, first, admitted)
        } else {
            self.is_one_counted(shape, first, candidates)
        }
        .then_some(first)
    }

    fn is_one_counted(
        &self,
        shape: &Shape,
        first: SymbolAt,
        counted: impl Iterator<Item = SymbolAt> + Clone,
    ) -> bool {
        let constructs = !matches!(shape, Shape::Member);
        let types = counted.clone();
        let counted_type_of = move |at: SymbolAt| {
            let symbol = self.graph.sym(at);
            (constructs && symbol.kind == SymbolKind::Method && symbol.owner == Some(symbol.name))
                .then(|| types.clone().find(|&ty| self.constructs(at, ty)))
                .flatten()
        };

        self.is_one_callable(
            counted_type_of(first).unwrap_or(first),
            counted.filter(|&at| counted_type_of(at).is_none()),
        )
    }

    pub(crate) fn named_receiver(&self, call: &Call) -> Option<Str> {
        call.receiver
            .filter(|&receiver| !self.graph.strings.resolve(receiver).is_empty())
    }

    // constraint: owners of one name in several directories, a package's own type and a copy of it elsewhere, are told
    // apart by nearness: the caller's file, then its directory, then its package, as two versions of one crate in a
    // cargo registry are, then the first in path order; where packages are directories the directory is the package,
    // and a package of the same declared name elsewhere is another one; one class reopened in several files holds both
    // kinds of member where any of its bodies does, so the kind the receiver reaches first is told apart before
    // nearness
    fn nearest(
        &self,
        call: &Call,
        candidates: &Candidates<'_>,
        owned: impl Iterator<Item = SymbolAt> + Clone,
    ) -> Option<SymbolAt> {
        let of_the_kind = owned
            .clone()
            .filter(|&at| self.is_of_the_kind(call.on_a_class, at));
        self.nearest_of(call, of_the_kind)
            .or_else(|| self.class_method_above(call, candidates, owned.clone().next()?))
            .or_else(|| self.nearest_of(call, owned))
    }

    // constraint: the class of a class derives from its superclass's class (`make_metaclass`, `class.c`:786, Ruby
    // 3.4.12), so a class inherits its superclass's own methods, and none a module it includes declares for itself; a
    // block in a type's body often runs on an instance, as `define_method`'s does, so a call the body makes keeps the
    // instance method
    /// The own method of the name that the nearest class above the one holding `instance` declares, where `call` is on
    /// a class and no type's body makes it on that type.
    fn class_method_above(
        &self,
        call: &Call,
        candidates: &Candidates<'_>,
        instance: SymbolAt,
    ) -> Option<SymbolAt> {
        let caller = self.graph.sym(call.caller_at());
        if !call.on_a_class || Some(caller.qualified_name) == call.receiver {
            return None;
        }
        let mut level: Vec<SymbolAt> = (self.qualified_as(self.owner(instance)?))
            .filter(|&at| derives(self.graph.sym(at).kind))
            .collect();
        let mut walked: HashSet<SymbolAt, FixedState> = level.iter().copied().collect();
        while !level.is_empty() {
            level = self.parents_of(&level, derives);
            level.retain(|&ty| walked.insert(ty));
            let held = level.iter().find_map(|&ty| {
                let owner = self.graph.sym(ty).qualified_name;
                let members = candidates.with_owner(self.graph, owner);
                let own = (members.iter().copied()).filter(|&at| self.is_of_the_kind(true, at));
                self.nearest_of(call, own)
            });
            if held.is_some() {
                return held;
            }
        }
        None
    }

    fn nearest_of(
        &self,
        call: &Call,
        mut owned: impl Iterator<Item = SymbolAt> + Clone,
    ) -> Option<SymbolAt> {
        let caller = self.graph.file(call.file);
        owned
            .clone()
            .find(|at| at.file == call.file)
            .or_else(|| {
                owned
                    .clone()
                    .find(|at| self.graph.file(at.file).dir == caller.dir)
            })
            .or_else(|| {
                let package = caller
                    .package
                    .filter(|_| !self.conventions.directory_packages)?;
                owned
                    .clone()
                    .find(|at| self.graph.file(at.file).package == Some(package))
            })
            .or_else(|| owned.next())
    }

    // constraint: where scopes nest, as C++ namespaces do, the class an operand is declared as is one its file reaches
    // through its includes, the nearest first: its own file, the files it includes, then the files those reach, since a
    // class of that name in another namespace comes in deeper; a class of that name only elsewhere belongs to another
    // project, so its member is not the one called; of namesakes equally near, the one the receiver's spelling names
    // binds, the first of a template and its specializations alike
    pub(crate) fn member_of_a_reached_owner(
        &self,
        call: &Call,
        candidates: &Candidates<'_>,
    ) -> OwnerMember {
        let Some(receiver) = self.named_receiver(call) else {
            return OwnerMember::NotDeclared;
        };
        let written = self.graph.strings.resolve(receiver);
        let separator = self.conventions.scope_separator;
        if (separator.is_some() || self.conventions.receivers == Receivers::FieldChains)
            && let Some(chain) = fields_spelled(written)
        {
            let owned = self.class_of_fields(call, chain).map_or(
                OwnerMember::Elsewhere,
                |(class, spelled)| {
                    self.member_of_a_reached_class(call, candidates, (class, &spelled))
                },
            );
            // constraint: where the language sets no scope separator, a chain the graph cannot follow, as one through a
            // type a C++ header declares, keeps its spelling, since read as a call on a value it binds a namesake past
            // the direct includes, a method of another type
            return if separator.is_none() && owned == OwnerMember::Elsewhere {
                OwnerMember::NotDeclared
            } else {
                owned
            };
        }
        if separator.is_none() {
            return OwnerMember::NotDeclared;
        }
        let Some(class) = self.bare_owner(receiver) else {
            return OwnerMember::Elsewhere;
        };
        self.member_of_a_reached_class(call, candidates, (class, written))
    }

    // constraint: C++ reads `o.value.f()` as a member of the class `value` is declared as, `value` being a field of the
    // class `o` is declared as, so each field of a chain is looked up in the class the one before it reached, and the
    // first in the class the receiver spells, else, where it spells none, in the caller's class, as a name a member's
    // body does not declare is; a class whose bare name holds no field of the name is read through the aliases its
    // spelling names, as a receiver's class is
    /// The class the last field of `chain` is declared as, by its bare name, with the spelling its declaration writes.
    pub(crate) fn class_of_fields<'s>(
        &'s self,
        call: &Call,
        (root, links): (&'s str, &'s str),
    ) -> Option<(Str, Cow<'s, str>)> {
        let mut links = field_links(links);
        let first = links.next()?;
        let mut class = if root.is_empty() {
            let own = self
                .graph
                .file(call.file)
                .symbols
                .get(call.caller as usize)?
                .owner?;
            self.class_of_field(call, own, first)?
        } else {
            let root = unargued(root);
            let bare = match self.conventions.scope_separator {
                Some(separator) => root.rsplit(separator).next()?,
                None => root,
            };
            let owner = self.graph.strings.get(bare)?;
            self.class_of_aliased_field(call, (owner, root), first)?
        };
        for link in links {
            class = self.class_of_aliased_field(call, (class.0, &class.1), link)?;
        }
        Some(class)
    }

    fn class_of_aliased_field<'s>(
        &'s self,
        call: &Call,
        (owner, written): (Str, &str),
        link: (usize, &str),
    ) -> Option<(Str, Cow<'s, str>)> {
        self.class_of_field(call, owner, link).or_else(|| {
            let (aliased, _) = self.through_aliases(call, written)?;
            self.class_of_field(call, aliased, link)
        })
    }

    // constraint: C++ finds a name a member's body does not declare in the member's class before any namespace, then in
    // its bases, so a field of the caller's class, else of a class it derives from, that the caller's file reaches is
    // the operand, and the class its declaration names behind as many pointers as the call goes through holds the
    // member called; reached fields that name different classes leave the call to the tiers that read no class, as a
    // name no field answers does
    /// The class the field `name` of the class `own` or of its nearest base that declares it is declared as, behind
    /// `pointers`.
    fn class_of_field<'s>(
        &'s self,
        call: &Call,
        own: Str,
        (pointers, name): (usize, &str),
    ) -> Option<(Str, Cow<'s, str>)> {
        let strings = &self.graph.strings;
        let name = strings.get(name)?;
        let named = self.named(name);
        let own_fields = kept(named, |&at| self.is_field_of(at, |owner| owner == own));
        let fields = if own_fields.is_empty() {
            self.nearest_base_fields(own, named)?
        } else {
            own_fields
        };
        let tier = self.reached_tier(call.file, &fields);
        let mut declared = tier.iter().map(|at| {
            let types = self.graph.file(at.file).value_types(at.index)?;
            strings
                .resolve(types)
                .split(VALUE_TYPE_SEPARATOR)
                .find_map(|spelled| {
                    let class = spelled.trim_start_matches('*');
                    (spelled.len() - class.len() == pointers).then_some(class)
                })
        });
        let class = declared.next()??;
        if !declared.all(|other| other == Some(class)) {
            return None;
        }
        let bare = self
            .conventions
            .scope_separator
            .and_then(|separator| class.rsplit_once(separator))
            .map_or(class, |(_, bare)| bare);
        Some((strings.get(bare)?, Cow::Borrowed(class)))
    }

    fn is_field_of(&self, at: SymbolAt, owned: impl Fn(Str) -> bool) -> bool {
        let symbol = self.graph.sym(at);
        symbol.kind == SymbolKind::Field && symbol.owner.is_some_and(owned)
    }

    // constraint: a base's field hides a field of the same name further up, and fields of one name in two bases of one
    // distance make the name ambiguous, which C++ rejects rather than picking one
    /// The fields among `named` that the nearest bases of `own` declare, where one base declares them all.
    fn nearest_base_fields<'n>(
        &self,
        own: Str,
        named: &'n [SymbolAt],
    ) -> Option<Cow<'n, [SymbolAt]>> {
        if self.conventions.inherited_members == InheritedMembers::Unreached
            || !named
                .iter()
                .any(|&at| self.graph.sym(at).kind == SymbolKind::Field)
        {
            return None;
        }
        let mut walked: HashSet<Str, FixedState> = HashSet::default();
        walked.insert(own);
        let mut level = vec![own];
        while !level.is_empty() {
            let bases: Vec<Str> = level
                .iter()
                .flat_map(|&owner| self.named(owner).iter().copied())
                .filter(|&ty| derives(self.graph.sym(ty).kind))
                .flat_map(|ty| self.declared_bases(ty))
                .map(|base| base.owner)
                .filter(|&base| walked.insert(base))
                .collect();
            let fields = kept(named, |&at| {
                self.is_field_of(at, |owner| bases.contains(&owner))
            });
            if let Some(&first) = fields.first() {
                let owner = self.owner(first);
                return fields
                    .iter()
                    .all(|&at| self.owner(at) == owner)
                    .then_some(fields);
            }
            level = bases;
        }
        None
    }

    // constraint: a member call's name is looked up in the class of its object expression (C++ draft
    // `source/basic.tex:2458` and :2481, [basic.lookup.qual.general]; clang `lib/Sema/SemaExprMember.cpp:1290` and
    // :653, `LookupMemberExpr` and `LookupMemberExprInRecord`), and a class written through `std` is one of `std`
    // (`lib/Sema/SemaDecl.cpp:332`, `Sema::getTypeName`), so a receiver whose spelling reaches `std` through its
    // aliases binds only a member of a class there that the call can mean, or of its bases, else nothing: the standard
    // library the build compiles against is outside the graph
    /// The member of the class of the bare name `class` that the call's file reaches, of namesakes the one `written`
    /// names, where an alias that `written` names stands for the class it names.
    fn member_of_a_reached_class(
        &self,
        call: &Call,
        candidates: &Candidates<'_>,
        (class, written): (Str, &str),
    ) -> OwnerMember {
        let reached = self.aliased_spelling(call, written);
        let used = (reached.is_none())
            .then(|| self.through_a_library_use(call, written, class))
            .flatten();
        let written = used.as_deref().unwrap_or(written);
        let library = self
            .in_the_library(reached.as_deref().unwrap_or(written))
            .is_some();
        let aliased = reached.and_then(|spelled| self.class_spelled(spelled));
        let (class, spelled) = aliased
            .as_ref()
            .map_or((class, written), |(aliased, spelled)| {
                (*aliased, spelled.as_str())
            });
        let named = candidates.with_owner(self.graph, class);
        let owned = if library {
            kept(&named, |&at| {
                self.class_of(at)
                    .is_some_and(|class| self.the_library_holds(call, class))
            })
        } else {
            Cow::Borrowed(&*named)
        };
        let tier = self.tier_spelled(call, (class, spelled), &owned);
        match self.twin(call.caller_at(), spelled, &tier) {
            Some(Twin::Member(at) | Twin::Namesake(at)) => OwnerMember::Member(at),
            Some(Twin::Unnamed(_)) => OwnerMember::Ambiguous,
            None => match self.member_of_a_base(call, candidates, (class, spelled)) {
                OwnerMember::Elsewhere if library => OwnerMember::Outside,
                found => found,
            },
        }
    }

    // constraint: a using-declaration's name stands for the declaration it names wherever lookup finds it (C++ draft
    // `source/declarations.tex:8941`, [namespace.udecl]), and a using-directive's namespace's names are found as if
    // the global namespace declared them (`:8700`, [namespace.udir]; clang `lib/Sema/SemaLookup.cpp:107`,
    // `UnqualUsingDirectiveSet::visitScopeChain`), so a class of the name that lookup finds in a nearer scope hides
    // them; the graph does not follow that lookup, so a directive reads a name as the library's only where the file
    // reaches no type of the name
    /// The spelling through the language's library namespace that `written`, a receiver's class by a bare name, takes
    /// where the caller's file makes the namespace's names usable before the call: the name a using-declaration of
    /// that name brings in, else, where a using-directive nominates the namespace and the file reaches no type of the
    /// name `class`, the name through the namespace the directive nominates.
    fn through_a_library_use(&self, call: &Call, written: &str, class: Str) -> Option<String> {
        let uses = self.graph.library_uses(call.file);
        let separator = self.conventions.scope_separator?;
        if uses.is_empty() || !names_one_scope(written) {
            return None;
        }
        let head = unargued(written);
        let mut nominated = None;
        for &(spelling, line, last_line) in uses {
            if line >= call.line {
                break;
            }
            if call.line > last_line {
                continue;
            }
            let spelling = self.graph.strings.resolve(spelling);
            match spelling.strip_suffix(separator) {
                Some(_) => nominated = nominated.or(Some(spelling)),
                None if last_segment(spelling) == head => {
                    return Some(format!("{spelling}{}", &written[head.len()..]));
                }
                None => {}
            }
        }
        let nominated = nominated?;
        let types = kept(self.named(class), |&at| self.graph.sym(at).kind.is_type());
        (self.reached_tier(call.file, &types).is_empty()).then(|| format!("{nominated}{written}"))
    }

    // constraint: C++ looks a member the class does not declare up in its bases, as it does for a bare call in a
    // member: a nearer base's member hides a farther one's, and members of two bases neither derives from leave the
    // call ambiguous; a namesake of a base outside the base's body is another class's member, and a base the graph
    // locates only through a guess leaves the call to the tiers that read no class
    /// The member the bases of the class `written` names declare, where the call's file reaches the class.
    fn member_of_a_base(
        &self,
        call: &Call,
        candidates: &Candidates<'_>,
        (class, written): (Str, &str),
    ) -> OwnerMember {
        if self.conventions.inherited_members != InheritedMembers::Found {
            return OwnerMember::Elsewhere;
        }
        let library = self.in_the_library(written).is_some();
        let types = kept(self.named(class), |&at| {
            derives(self.graph.sym(at).kind) && (!library || self.the_library_holds(call, at))
        });
        let tier = self.tier_spelled(call, (class, written), &types);
        let Some(Twin::Member(ty) | Twin::Namesake(ty)) =
            self.twin(call.caller_at(), written, &tier)
        else {
            return OwnerMember::Elsewhere;
        };
        let Some(up) = self.type_ancestors(ty) else {
            return OwnerMember::Elsewhere;
        };
        let nearest = self.nearest_base(candidates.named, class, &up);
        let mut inherited = Vec::new();
        for &owner in &up.owners {
            let owned = candidates.with_owner(self.graph, owner);
            if owned.is_empty()
                || nearest
                    .is_some_and(|nearest| nearest != owner && up.derives_from(nearest, owner))
            {
                continue;
            }
            if !up
                .qualified_per_base
                .get(&owner)
                .is_some_and(Option::is_some)
            {
                return OwnerMember::Elsewhere;
            }
            inherited.extend(
                owned
                    .iter()
                    .copied()
                    .filter(|&at| self.declares_inherited(&up, at)),
            );
        }
        let tier = self.reached_tier(call.file, &inherited);
        let Some(&first) = tier.first() else {
            return OwnerMember::Elsewhere;
        };
        if tier.iter().all(|&at| self.owner(at) == self.owner(first)) {
            OwnerMember::Member(first)
        } else {
            OwnerMember::Ambiguous
        }
    }

    /// The members of `owned`, classes of the bare name `class` or members of such, that the call's file reaches
    /// nearest, where `written` names a class through a scope and none of theirs, those of the class it names.
    pub(crate) fn tier_spelled<'o>(
        &self,
        call: &Call,
        (class, written): (Str, &str),
        owned: &'o [SymbolAt],
    ) -> Cow<'o, [SymbolAt]> {
        let nearest = self.reached_tier(call.file, owned);
        if nearest.is_empty() {
            return nearest;
        }
        let nearest = self.with_specializations(call.file, nearest, owned);
        let Some(named) = self.class_past(call, (class, written), &nearest) else {
            return nearest;
        };
        let of_the_class = kept(owned, |&at| {
            self.class_named(class, at)
                .is_some_and(|class| self.graph.sym(class).qualified_name == named)
        });
        let tier = self.reached_tier(call.file, &of_the_class);
        Cow::Owned(
            self.with_specializations(call.file, tier, &of_the_class)
                .into_owned(),
        )
    }

    /// The members of `owned` in the nearest of the file itself, the files it includes and the files those reach.
    pub(crate) fn reached_tier<'o>(&self, file: u32, owned: &'o [SymbolAt]) -> Cow<'o, [SymbolAt]> {
        let in_file = kept(owned, |at| at.file == file);
        if !in_file.is_empty() || owned.is_empty() {
            return in_file;
        }
        let includes = self.includes(file);
        let through_includes = kept(owned, |at| includes.contains(&at.file));
        if !through_includes.is_empty() {
            return through_includes;
        }
        let closure = self.closure(file);
        kept(owned, |at| closure.binary_search(&at.file).is_ok())
    }

    // constraint: a file that reaches the method's class reaches a declaration of the method, so a type of the owner's
    // name that the file reaches is another one, and a call on it runs no method of this one
    /// Whether `call`, a [`Miss::NotIncluded`] through a receiver, may run the method at `at`: it is on the method's
    /// owner, and no include of its file, or of a file that includes it, reaches a type of the owner's name.
    pub(crate) fn may_run_unincluded(&self, call: &Call, at: SymbolAt) -> bool {
        let Some(owner) = self.owner(at) else {
            return false;
        };
        let reaches_a_namesake =
            |file| (self.named_types(owner)).any(|class| self.reaches(file, class.file));
        !reaches_a_namesake(call.file)
            && !(self.graph.includers_of(call.file)).any(reaches_a_namesake)
            && self.is_on(call, (owner, self.scope_around(at)))
    }

    // constraint: a value of unknown class is most often of another class than the one owner of the name, but not where
    // its file makes a call on that owner
    /// Whether the class of `call`'s operand is `owner`, a class by its bare and its qualified name, or one below it,
    /// or is unknown in a file that makes a call on `owner`. A path names each class whose qualified name it ends.
    fn is_on(&self, call: &Call, (owner, qualified): (Str, &str)) -> bool {
        let strings = &self.graph.strings;
        let names =
            |path: &str, class: &str| holder_depth(class, unargued(path), class, "::").is_some();
        let written = call
            .receiver
            .map_or("", |receiver| strings.resolve(receiver));
        let class = fields_spelled(written).map_or_else(
            || (!written.is_empty()).then_some(Cow::Borrowed(written)),
            |chain| (self.class_of_fields(call, chain)).map(|(_, spelled)| spelled),
        );
        let Some(class) = class else {
            return (self.graph.file(call.file).calls.iter())
                .filter_map(|call| call.receiver)
                .any(|receiver| names(strings.resolve(receiver), qualified));
        };
        let aliased = self.aliased_spelling(call, &class);
        let class = aliased.as_deref().unwrap_or(&class);
        names(class, qualified)
            || (strings.get(last_segment(unargued(class))).into_iter())
                .flat_map(|class| self.named_types(class))
                .filter(|&ty| names(class, self.qualified_name(ty)))
                .filter_map(|ty| self.type_ancestors(ty))
                .filter_map(|up| up.qualified_per_base.get(&owner).copied().flatten())
                .any(|base| strings.resolve(base) == qualified)
    }

    pub(crate) fn member_of_the_receiver_s_owner(
        &self,
        call: &Call,
        candidates: &Candidates<'_>,
    ) -> Option<SymbolAt> {
        let receiver = self.named_receiver(call)?;
        if let Some(class) = self.class_from_the_root(call, receiver) {
            // constraint: a call of a class by its own name on that class is how an extraction writes a construction,
            // which names the class, whatever method of the name it holds
            if self.graph.sym(class).name == call.callee {
                return Some(class);
            }
            // constraint: the name of a class is a value of its own companion object and of none above it, Kotlin
            // specification `overload-resolution.md`:234
            let answers = |&at: &SymbolAt| {
                !call.on_a_class
                    || (self.type_around(at))
                        .is_none_or(|holder| !self.is_of_a_companion(at, holder))
            };
            return (self.held_by(class, candidates))
                .or_else(|| (self.member_above(class, candidates)).filter(answers));
        }
        if let Some(at) = self.member_above_the_receiver_s_class(call, receiver, candidates) {
            return Some(at);
        }
        if let Some(rooted) = self.rooted_constant(receiver) {
            let owner = self.graph.strings.get(rooted)?;
            if self.is_on_the_caller_s_class(call) {
                return self.member_of_the_caller_s_class(call, owner, candidates);
            }
            return self.nearest(
                call,
                candidates,
                candidates.with_owner(self.graph, owner).iter().copied(),
            );
        }
        let members = self.of_the_receiver_s_type(call, receiver, candidates);
        self.member_of_the_named_class(call, receiver, (candidates, &members))
            .or_else(|| self.nearest(call, candidates, members.iter().copied()))
            .or_else(|| self.member_at_a_chain_s_end(call, receiver, candidates))
            .or_else(|| {
                // constraint: the type a call returns or a field holds is read through a binding that may be a
                // namesake's itself, so where its type shows no member, every namesake's stays a candidate
                let spells_a_type = self.conventions.member_calls == MemberCalls::ModulePaths;
                (spells_a_type && call.receiver_site.file != call.file).then(|| {
                    let owned = candidates.with_owner(self.graph, receiver);
                    self.nearest(call, candidates, owned.iter().copied())
                })?
            })
    }

    /// The package the receiver of `call` names, `fx.model` for `.fx.model.`, under [`Receivers::InheritedFields`].
    pub(crate) fn package_named(&self, call: &Call) -> Option<&str> {
        if self.conventions.receivers != Receivers::InheritedFields {
            return None;
        }
        let receiver = self.graph.strings.resolve(call.receiver?);
        receiver.strip_prefix('.')?.strip_suffix('.')
    }

    // constraint: a call that names a package runs a top-level function of that package alone, Kotlin specification
    // `overload-resolution.md`:164-184, and an extension only on a value
    /// The function at the top level of `package` that `call` runs: one of the caller's file or directory where several
    /// files declare it.
    pub(crate) fn function_of(&self, package: &str, call: &Call) -> Result<Bound, Miss> {
        let strings = &self.graph.strings;
        let hides_it = |(first, _)| self.reads_a_property(call, first);
        let Some(package) =
            (strings.get(package)).filter(|_| !package.split_once('.').is_some_and(hides_it))
        else {
            return Err(self.unadmitted(call));
        };
        let test = self.graph.flags(call.caller_at()).is_test();
        let functions = (self.named(call.callee).iter().copied()).filter(|&at| {
            let symbol = self.graph.sym(at);
            let file = self.graph.file(at.file);
            file.package == Some(package)
                && symbol.kind == SymbolKind::Function
                && file.parents_of(at.index).is_empty()
                && (test || !symbol.flags.is_test())
                && (at.file == call.file || !self.is_private(at))
                && (symbol.fewest_arguments()..=symbol.most_arguments).contains(&call.arguments)
        });
        let at = (self.nearest_of(call, functions.clone())).ok_or_else(|| self.unadmitted(call))?;
        if self.graph.file(at.file).dir != self.graph.file(call.file).dir
            && functions.clone().any(|other| other.file != at.file)
        {
            return Err(Miss::Ambiguous);
        }
        Ok((at, confidence::RECEIVER))
    }

    /// Whether the code of `call` reads the name `name` as a property: one that its class declares or inherits, or one
    /// at the top level of its package.
    pub(crate) fn reads_a_property(&self, call: &Call, name: &str) -> bool {
        let package = self.graph.file(call.file).package;
        let test = self.graph.flags(call.caller_at()).is_test();
        self.inherited_field(call, name).is_some()
            || (self.graph.strings.get(name)).is_some_and(|name| {
                self.named(name).iter().any(|&at| {
                    let file = self.graph.file(at.file);
                    let symbol = self.graph.sym(at);
                    file.package == package
                        && matches!(symbol.kind, SymbolKind::Variable | SymbolKind::Constant)
                        && (test || !symbol.flags.is_test())
                        && file.parents_of(at.index).is_empty()
                        && (at.file == call.file || !self.is_private(at))
                })
            })
    }

    fn member_at_a_chain_s_end(
        &self,
        call: &Call,
        receiver: Str,
        candidates: &Candidates<'_>,
    ) -> Option<SymbolAt> {
        let separator = self.conventions.owner_chain_separator?;
        let mut ending = candidates.targets.iter().copied().filter(|&at| {
            self.owner(at)
                .is_some_and(|owner| self.chain_ends_in(owner, receiver, separator))
        });
        let first = ending.next()?;
        let owner = self.owner(first);
        if !ending.clone().all(|at| self.owner(at) == owner) {
            return None;
        }
        self.nearest(call, candidates, std::iter::once(first).chain(ending))
    }

    // constraint: classes of one name in two namespaces share the owner a bare receiver spells, and PHP compiles that
    // name to the class a `use` imports, else to the one of the file's namespace (`zend_resolve_class_name`,
    // `Zend/zend_compile.c`), wherever their files stand; an enum's name compiles as a class's does
    /// The member the class a bare receiver names in the caller's scope holds, where more than one class can hold the
    /// `members` of that owner and the extraction writes a receiver as the source does.
    fn member_of_the_named_class(
        &self,
        call: &Call,
        receiver: Str,
        (candidates, members): (&Candidates<'_>, &[SymbolAt]),
    ) -> Option<SymbolAt> {
        if !self.names_classes_as_the_source_does() || members.len() < 2 {
            return None;
        }
        let class = self.class_in_the_caller_s_scope(call, receiver, |kind| {
            derives(kind) || kind == SymbolKind::Enum
        })?;
        self.held_by(class, candidates)
    }

    const fn names_classes_as_the_source_does(&self) -> bool {
        matches!(
            self.conventions.named_member_calls,
            NamedMemberCalls::OnClasses | NamedMemberCalls::OnWrittenClasses(_)
        )
    }

    // constraint: a `use` maps a class's name to the file PSR-4 names for it, and the graph keeps the file alone
    /// Whether the file at `slot` has `name` for its stem.
    fn is_named_for(&self, slot: u32, name: Str) -> bool {
        let base = path::base(self.graph.strings.resolve(self.graph.file(slot).path));
        base.rsplit_once('.').map_or(base, |(stem, _)| stem) == self.graph.strings.resolve(name)
    }

    // constraint: a Rust path names a type through the module it is written in, so a receiver whose name an import
    // brings reaches the members of that type alone, never a namesake's: those whose own file reads the type's name, or
    // the rename the receiver spells, as the same type, its globs read too, else those whose file does not show which
    // type it means; an alias, whose target owns its members, and a type the caller's own file declares, whose name a
    // path to another may end in too, keep the nearest namesake's; an `impl ast::Config` owns its members under the
    // path it spells, which the end of an owner's chain finds after these
    fn of_the_receiver_s_type<'o>(
        &self,
        call: &Call,
        receiver: Str,
        candidates: &'o Candidates<'_>,
    ) -> Cow<'o, [SymbolAt]> {
        let imported = (self.conventions.member_calls == MemberCalls::ModulePaths)
            .then(|| self.imported_type(call.receiver_site.file, receiver))
            .flatten()
            .filter(|&ty| ty.file != call.file && self.graph.sym(ty).kind != SymbolKind::TypeAlias);
        imported.map_or_else(
            || candidates.with_owner(self.graph, receiver),
            |ty| self.members_of_the_type(ty, receiver, candidates),
        )
    }

    /// The members of `candidates` that the type `ty` owns, where a file spells it `receiver`.
    fn members_of_the_type<'o>(
        &self,
        ty: SymbolAt,
        receiver: Str,
        candidates: &'o Candidates<'_>,
    ) -> Cow<'o, [SymbolAt]> {
        let name = self.graph.sym(ty).name;
        if name != receiver {
            let renamed = candidates.with_owner(self.graph, receiver);
            let of_the_type = kept(&renamed, |at| {
                self.implemented_type(at.file, receiver) == Some(ty)
            });
            if !of_the_type.is_empty() {
                return Cow::Owned(of_the_type.into_owned());
            }
        }
        let owned = candidates.with_owner(self.graph, name);
        let named = |at: &SymbolAt| self.implemented_type(at.file, name);
        let mut held = kept(&owned, |at| named(at) == Some(ty));
        if held.is_empty() {
            held = kept(&owned, |at| named(at).is_none());
        }
        Cow::Owned(held.into_owned())
    }

    // constraint: rustc finds the member a path through a type names by one lookup, whether a call takes the path or
    // not (`compiler/rustc_hir_typeck/src/method/mod.rs:498`), so a read binds the member a path call would; but where
    // the file does not show which type the name means, as through a re-export a macro writes, a call takes the nearest
    // namesake's member and a read only the one member of the tree under that owner, since a `use` of another crate's
    // type leads there too
    /// The member `name` of the type that a read at `site` spells `written`.
    pub(crate) fn member_of_the_type_read(
        &self,
        site: SymbolAt,
        (written, name): (Str, Str),
    ) -> Option<SymbolAt> {
        let call = Call {
            receiver: Some(written),
            ..Call::bare(site, name)
        };
        let candidates = self.candidates(&call);
        let Some(ty) = (self.implemented_type(site.file, written))
            .filter(|&ty| self.graph.sym(ty).kind != SymbolKind::TypeAlias)
        else {
            return match *candidates.with_owner(self.graph, written) {
                [member] => Some(member),
                _ => None,
            };
        };
        let members = self.members_of_the_type(ty, written, &candidates);
        self.nearest(&call, &candidates, members.iter().copied())
            .or_else(|| self.member_at_a_chain_s_end(&call, written, &candidates))
    }

    /// The type of exactly the qualified name a receiver spells from the root, under [`ParentSpelling::FromRoot`]; the
    /// nearest where copies of the tree hold it, and `None` for a class outside the tree and for any other receiver.
    pub(crate) fn class_from_the_root(&self, call: &Call, receiver: Str) -> Option<SymbolAt> {
        if self.conventions.parent_spelling != ParentSpelling::FromRoot {
            return None;
        }
        let strings = &self.graph.strings;
        let written = strings.resolve(receiver);
        let written = written.strip_prefix(QUALIFIER_SEPARATORS)?;
        let types: Vec<SymbolAt> = self
            .qualified_as(strings.get(written)?)
            .filter(|&at| derives(self.graph.sym(at).kind))
            .collect();
        self.nearest_of(call, types.into_iter())
    }

    /// What every [`ReceiverMembers`] but `Declared` binds: the member of the name that the nearest type above the
    /// receiver's class holds, where the class holds none itself, or the field that answers ahead of it.
    fn member_above_the_receiver_s_class(
        &self,
        call: &Call,
        receiver: Str,
        candidates: &Candidates<'_>,
    ) -> Option<SymbolAt> {
        if self.conventions.receiver_members == ReceiverMembers::Declared {
            return None;
        }
        let class = self.receiver_class(call, receiver)?;
        if self
            .parts(class)
            .any(|part| self.held_by(part, candidates).is_some())
        {
            return None;
        }
        self.member_above(class, candidates)
    }

    /// The member a call on an instance of `class` runs: the one `class` holds, else the nearest type above it, unless
    /// a field answers ahead of it.
    pub(crate) fn member_of_an_instance(&self, call: &Call, class: SymbolAt) -> Option<SymbolAt> {
        let candidates = self.candidates(call);
        self.held_by(class, &candidates)
            .or_else(|| self.member_above(class, &candidates))
            .filter(|&at| self.graph.sym(at).kind != SymbolKind::Field)
    }

    /// Whether an instance made by calling `class` may hold the callee's member though neither `class` nor a type the
    /// graph finds above it does: one of them holds a member named `maker`, names as a parent a definition its file
    /// sees that is no type, or goes by the name of another owner that holds one, as a class that stands in for an
    /// import that failed does.
    pub(crate) fn may_hold_other_members(&self, call: &Call, class: SymbolAt, maker: &str) -> bool {
        let strings = &self.graph.strings;
        let makers = strings
            .get(maker)
            .map_or(&[][..], |maker| self.named(maker));
        let candidates = self.candidates(call);
        let holds_one = |owner: Str| !candidates.with_owner(self.graph, owner).is_empty();
        let unsettled = |ty: SymbolAt| {
            let mut parents = self.graph.file(ty.file).parents_of(ty.index).iter();
            makers.iter().any(|&at| self.class_of(at) == Some(ty))
                || parents.any(|parent| {
                    (strings.get(last_segment(strings.resolve(parent.written))))
                        .is_some_and(holds_one)
                        || self.names_no_type(ty, parent)
                })
        };
        holds_one(self.graph.sym(class).name)
            || unsettled(class)
            || self.has_above(class, unsettled)
    }

    /// Whether `parent`, as `ty` writes it, names a definition the file of `ty` sees, and no type.
    fn names_no_type(&self, ty: SymbolAt, parent: &Parent) -> bool {
        let Some(owner) = self.parent_name(ty, parent.written) else {
            return false;
        };
        let base = self.declared_base(ty, parent, owner);
        self.named(owner).iter().any(|&at| self.sees(ty.file, at))
            && self.base_types(base, ty, |_| true).is_empty()
    }

    /// The member of the name that one of `types` holds, else, under every [`ReceiverMembers`] but `Declared`, the one
    /// the nearest type above one of them holds.
    pub(crate) fn member_of_a_type(
        &self,
        call: &Call,
        types: &[SymbolAt],
        candidates: &Candidates<'_>,
    ) -> Option<SymbolAt> {
        let held: Vec<SymbolAt> = (types.iter())
            .filter_map(|&ty| self.held_by(ty, candidates))
            .collect();
        self.nearest(call, candidates, held.into_iter())
            .or_else(|| {
                if self.conventions.receiver_members == ReceiverMembers::Declared {
                    return None;
                }
                (types.iter()).find_map(|&ty| self.member_above(ty, candidates))
            })
    }

    /// The types of the qualified name of `class`, `class` among them, where [`TypeParts::OneType`] makes them parts
    /// of one type; `class` alone otherwise.
    pub(crate) fn parts(&self, class: SymbolAt) -> impl Iterator<Item = SymbolAt> + '_ {
        let named = match self.conventions.type_parts {
            TypeParts::OneType => self.named(self.graph.sym(class).name),
            _ => &[],
        };
        let others =
            (named.iter().copied()).filter(move |&at| at != class && self.is_part_of(at, class));
        std::iter::once(class).chain(others)
    }

    /// Whether `at` is among the [`parts`](Self::parts) of `class`.
    pub(crate) fn is_part_of(&self, at: SymbolAt, class: SymbolAt) -> bool {
        let part = self.graph.sym(at);
        at == class
            || self.conventions.type_parts == TypeParts::OneType
                && derives(part.kind)
                && part.qualified_name == self.graph.sym(class).qualified_name
    }

    // constraint: an instance method of a class is no method of the class object, so a class's own method above the
    // class answers `self.class.generators` where the class itself holds only `def generators`
    /// The member of the name that the class `owner` holds as its own, else the nearest type above it.
    fn member_of_the_caller_s_class(
        &self,
        call: &Call,
        owner: Str,
        candidates: &Candidates<'_>,
    ) -> Option<SymbolAt> {
        let classes: Vec<SymbolAt> = (self.qualified_as(owner))
            .filter(|&at| derives(self.graph.sym(at).kind))
            .collect();
        let members = candidates.with_owner(self.graph, owner);
        let own = (members.iter().copied())
            .filter(|&at| classes.is_empty() || self.is_of_the_kind(true, at));
        self.nearest(call, candidates, own).or_else(|| {
            let class = self.nearest_of(call, classes.iter().copied())?;
            self.member_above(class, candidates)
        })
    }

    // constraint: an interface hands a class only a declaration, which a body any type above the class holds fulfils
    // however far up it stands, and an interface of a parent's name is no parent where a class of that name stands as
    // near, so the walk over the types that hold bodies goes first
    fn member_above(&self, class: SymbolAt, candidates: &Candidates<'_>) -> Option<SymbolAt> {
        let walk = |admitted: fn(SymbolKind) -> bool| {
            let parents = self.parents_of(&[class], admitted);
            self.nearest_holder((class, parents), candidates, admitted)
        };
        let own_field = self.field_held_by(class, candidates);
        if own_field.is_some() && self.a_field_answers_alone() {
            return own_field;
        }
        let member = walk(holds_a_body).or_else(|| walk(|_| true))?;
        Some(own_field.unwrap_or(member))
    }

    // constraint: a class's table holds what its parents gave it, so a member no type of the graph above the class has
    // stands in a class the graph does not hold, and no class's namesake answers it; only a name written in full tells
    // such a parent from a type the walk failed to find
    /// Whether the receiver's class holds no member of the name, and it, or a type above it, extends a class no type of
    /// the graph is named, which [may take](Self::may_take_from_a_trait) not every candidate from a trait.
    pub(crate) fn inherits_from_outside_the_graph(
        &self,
        call: &Call,
        candidates: &Candidates<'_>,
    ) -> bool {
        if self.conventions.parent_spelling != ParentSpelling::FromRoot {
            return false;
        }
        let Some(class) = (self.named_receiver(call))
            .and_then(|receiver| self.receiver_class(call, receiver))
            .filter(|&class| self.held_by(class, candidates).is_none())
        else {
            return false;
        };
        let targets = &candidates.targets;
        self.parent_outside_the_graph(class).is_some_and(|outside| {
            targets.is_empty()
                || !(targets.iter()).all(|&at| self.may_take_from_a_trait(outside, at))
        })
    }

    // constraint: a class outside the graph can use a trait of the tree, and nothing the graph holds says so. A class
    // of the tree that extends that class and uses the trait itself is a sign, though PHP lets both use it, that the
    // class outside does not, and an abstract member hands a class no body
    /// Whether the class `outside`, which the graph does not hold, may take the member `at` from a trait: one with a
    /// body, of a trait that types of the graph use, none of them below `outside`.
    fn may_take_from_a_trait(&self, outside: Str, at: SymbolAt) -> bool {
        let Some(holder) = self.class_of(at).map(|ty| self.graph.sym(ty)) else {
            return false;
        };
        let member = self.graph.sym(at);
        let strings = &self.graph.strings;
        let is_abstract =
            |head: Str| is_written_abstract(strings.resolve(head), strings.resolve(member.name));
        if holder.kind != SymbolKind::Trait || member.signature.is_some_and(is_abstract) {
            return false;
        }
        let mut users = (self.graph.parenting_files(holder.name).iter())
            .flat_map(|&file| {
                (self.graph.file(file).parents.iter())
                    .filter(|parent| parent.written == holder.qualified_name)
                    .map(move |parent| SymbolAt::new(file, parent.symbol))
            })
            .peekable();
        users.peek().is_some()
            && users.all(|user| self.parent_outside_the_graph(user) != Some(outside))
    }

    // constraint: a language writes the class a type extends as its first base
    /// The name no type of the graph has that `class`, or the first type above it to write one, writes as the class it
    /// extends: what each type extends comes before its traits.
    fn parent_outside_the_graph(&self, class: SymbolAt) -> Option<Str> {
        let mut walked: HashSet<SymbolAt, FixedState> = HashSet::default();
        walked.insert(class);
        let mut pending = vec![class];
        while let Some(ty) = pending.pop() {
            let parents = self.graph.file(ty.file).parents_of(ty.index);
            let types_of = |parent: &Parent| {
                self.qualified_as(parent.written)
                    .filter(|&at| derives(self.graph.sym(at).kind))
            };
            if let Some(base) = parents.first()
                && types_of(base).next().is_none()
            {
                return Some(base.written);
            }
            pending.extend(
                (parents.iter().rev().flat_map(types_of))
                    .filter(|&at| holds_a_body(self.graph.sym(at).kind) && walked.insert(at)),
            );
        }
        None
    }

    /// The field `name` that the code of the caller reads on an instance in scope: of its class, else of the nearest
    /// class around that.
    fn inherited_field(&self, call: &Call, name: &str) -> Option<SymbolAt> {
        let named = self.named(self.graph.strings.get(name)?);
        std::iter::successors(self.class_of(call.caller_at()), |&class| {
            (self.type_around(class)).filter(|&around| self.has_an_instance_of(around, class))
        })
        .find_map(|class| self.field_of(class, named))
    }

    // constraint: a child reads the table its parents gave it, so the nearest declaration is the property; a parent's
    // private one stays behind in that parent, and the read names no slot of it (`zend_get_property_offset`,
    // `Zend/zend_object_handlers.c`), while a trait's is copied into the class that uses it
    // (`zend_do_traits_property_binding`, `Zend/zend_inheritance.c`), which a trait it uses in turn hands on
    // constraint: a type declared in parts has the members of every part, a private one included, C# standard
    // `classes.md`:991
    // constraint: the graph marks a C# `internal` field as it marks a `private` one, and a subclass of the same project
    // reads the first
    /// The field among `named` of the nearest type at or above `class`, any of its parts among them, that declares
    /// one, where `class` reads that field.
    pub(crate) fn field_of(&self, class: SymbolAt, named: &[SymbolAt]) -> Option<SymbolAt> {
        let marks_internal_private = self.conventions.namespace_types == NamespaceTypes::Enclosing;
        let mut level = vec![class];
        let mut walked: HashSet<SymbolAt, FixedState> = level.iter().copied().collect();
        let mut copied = level.clone();
        while !level.is_empty() {
            let declared = (level.iter())
                .flat_map(|&ty| self.parts(ty).map(move |part| (ty, part)))
                .find_map(|(ty, part)| Some((ty, self.field_declared_by(part, named)?)));
            if let Some((ty, field)) = declared {
                let is_read = marks_internal_private
                    || self.graph.sym(field).exported()
                    || copied.contains(&ty);
                return is_read.then_some(field);
            }
            copied = self.parents_of(&copied, |kind| kind == SymbolKind::Trait);
            level = self.parents_of(&level, holds_a_body);
            level.retain(|&ty| walked.insert(ty));
        }
        None
    }

    /// The class that the value type of the field that [`Cascade::inherited_field`] finds names.
    pub(crate) fn class_of_an_inherited_field(&self, call: &Call, name: &str) -> Option<Str> {
        let field = self.inherited_field(call, name)?;
        self.graph.file(field.file).value_types(field.index)
    }

    /// The definition of the call's name, nearest the call, that the first of `bodies`, one a line, holding one gives.
    pub(crate) fn member_of_a_pasted_body(&self, call: &Call, bodies: &str) -> Option<SymbolAt> {
        let named = self.named(call.callee).iter().copied();
        bodies.split('\n').find_map(|line| {
            let held = |at: &SymbolAt| self.held_by_a_body(*at, line);
            self.nearest_of(call, named.clone().filter(held))
        })
    }

    /// Whether the body that `line`, a name or `@` and a filter, stands for holds the definition at `at`.
    fn held_by_a_body(&self, at: SymbolAt, line: &str) -> bool {
        let Some(body) = self.graph.file(at.file).value_types(at.index) else {
            return false;
        };
        line.strip_prefix('@').map_or_else(
            || self.graph.strings.resolve(body) == line,
            |filter| self.graph.pastes(body, filter),
        )
    }

    /// The field among `named` that the body of `ty` declares.
    fn field_declared_by(&self, ty: SymbolAt, named: &[SymbolAt]) -> Option<SymbolAt> {
        let symbol = self.graph.sym(ty);
        let body = self.body(ty);
        (self.graph.in_file(named, ty.file).iter().copied()).find(|&at| {
            self.is_field_of(at, |owner| owner == symbol.name)
                && body.contains(at.file, self.graph.sym(at).line)
        })
    }

    /// The class a receiver names: the one [`Cascade::class_in_scope`] reads for a receiver the language writes for a
    /// value of the caller's own type, else the class of the receiver's name nearest the call.
    pub(crate) fn receiver_class(&self, call: &Call, receiver: Str) -> Option<SymbolAt> {
        let written = self.graph.strings.resolve(receiver);
        if (self.conventions.own_type_receivers).is_some_and(|own| own.contains(&written)) {
            return self.class_in_scope(call.caller_at());
        }
        self.class_in_the_caller_s_scope(call, receiver, derives)
            .or_else(|| {
                let located = self.located_types(receiver, call.file, |_| true);
                if self.past_the_imports(call.file, &located) {
                    return None;
                }
                self.nearest_of(call, located.into_iter())
            })
    }

    // constraint: where a bare receiver names a class, the language reads that name through the file's imports, else
    // under the file's namespace, so a type those give stands ahead of a namesake a transitive include reaches
    /// The class of the receiver's name, of a kind `admits` takes, that the caller's file holds or includes itself,
    /// else one of the caller's scope. Under [`NamedMemberCalls::OnClasses`] and
    /// [`NamedMemberCalls::OnWrittenClasses`] the file's own class is one of that scope, and an included one stands in
    /// a file named for it.
    fn class_in_the_caller_s_scope(
        &self,
        call: &Call,
        receiver: Str,
        admits: fn(SymbolKind) -> bool,
    ) -> Option<SymbolAt> {
        if !matches!(self.conventions.bare_receivers, BareReceivers::Classes(_)) {
            return None;
        }
        let types =
            (self.named(receiver).iter().copied()).filter(|&ty| admits(self.graph.sym(ty).kind));
        let includes = self.includes(call.file);
        let rank = |&slot: &u32| self.graph.path_rank(slot);
        let scope = LazyCell::new(|| {
            let caller = call.caller_at();
            self.graph
                .qualifier(self.class_of(caller).unwrap_or(caller))
        });
        let in_scope = |&ty: &SymbolAt| self.graph.qualifier(ty) == *scope;
        let by_name = self.names_classes_as_the_source_does();
        let imported = types.clone().filter(|ty| {
            if ty.file == call.file {
                return !by_name || in_scope(ty);
            }
            includes.binary_search_by_key(&rank(&ty.file), rank).is_ok()
                && (!by_name || self.is_named_for(ty.file, receiver))
        });
        self.nearest_of(call, imported)
            .or_else(|| self.nearest_of(call, types.filter(in_scope)))
    }

    /// Whether the call's receiver, at its last segment, spells the owner of `at` in any case: `session` or
    /// `self.session` spells `Session`.
    pub(crate) fn receiver_spells_owner(&self, call: &Call, at: SymbolAt) -> bool {
        self.named_receiver(call)
            .zip(self.owner(at))
            .is_some_and(|(receiver, owner)| self.spells(receiver, owner))
    }

    /// Whether `receiver`, at its last segment, spells the last segment of `owner` in any case.
    fn spells(&self, receiver: Str, owner: Str) -> bool {
        let strings = &self.graph.strings;
        let Some(spelled) = strings.resolve(receiver).rsplit(['.', ':']).next() else {
            return false;
        };
        let name = strings.resolve(owner).rsplit(['.', ':']).next();
        spelled
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            && name.is_some_and(|name| name.eq_ignore_ascii_case(spelled))
    }

    pub(crate) fn member_of_the_caller_s_owner(
        &self,
        call: &Call,
        candidates: &Candidates<'_>,
    ) -> Option<Bound> {
        let receiver = self.named_receiver(call)?;
        let listed = (self.conventions.own_type_receivers)
            .is_none_or(|own| own.contains(&self.graph.strings.resolve(receiver)));
        if !listed
            && matches!(
                self.conventions.unlisted_receivers,
                UnlistedReceivers::NoOwnMember | UnlistedReceivers::NoOwnMemberOnFields
            )
        {
            return None;
        }
        let caller_owner = self
            .graph
            .file(call.file)
            .symbols
            .get(call.caller as usize)?
            .owner?;
        let owned = candidates.with_owner(self.graph, caller_owner);
        if owned.is_empty() {
            return None;
        }
        let owned = owned.iter().copied();
        let at = match self.qualified_owner(call.caller_at()) {
            Some(own) => self.nearest(
                call,
                candidates,
                owned.filter(|&at| self.qualified_owner(at).is_none_or(|other| other == own)),
            ),
            None => self.nearest(call, candidates, owned),
        }?;
        Some((at, confidence::SAME_FILE))
    }

    /// Whether `call` reaches `at`, a member of the caller's own owner, through one field of a receiver the language
    /// lists for that owner, `this.slot` and not `this.a.b`, where [`UnlistedReceivers::OwnMemberFieldsAsGuess`] holds.
    pub(crate) fn own_member_on_a_field(&self, call: &Call, at: SymbolAt) -> bool {
        if self.conventions.unlisted_receivers != UnlistedReceivers::OwnMemberFieldsAsGuess {
            return false;
        }
        let owner = self.owner(at);
        let Some(field) = self.field_of_an_own_receiver(call) else {
            return false;
        };
        owner.is_some()
            && owner == self.owner(call.caller_at())
            && field
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    }

    /// Whether `call` reaches `at`, a member of the caller's own owner, through a field, at any depth, of a receiver
    /// the language lists for that owner, where [`UnlistedReceivers::NoOwnMemberOnFields`] holds.
    pub(crate) fn own_member_behind_a_field(&self, call: &Call, at: SymbolAt) -> bool {
        self.conventions.unlisted_receivers == UnlistedReceivers::NoOwnMemberOnFields
            && self.field_of_an_own_receiver(call).is_some()
            && self
                .qualified_owner(at)
                .is_some_and(|owner| self.qualified_owner(call.caller_at()) == Some(owner))
    }

    /// What a receiver writes after one the language lists for the caller's own type, `a.b` in `self.a.b`.
    fn field_of_an_own_receiver(&self, call: &Call) -> Option<&str> {
        let receiver = self.named_receiver(call)?;
        let (root, field) = self.graph.strings.resolve(receiver).split_once('.')?;
        (self.conventions.own_type_receivers)
            .is_some_and(|own| own.contains(&root))
            .then_some(field)
    }

    /// Whether `call`, a message send, reaches `at` on a receiver that does not spell its owner: a member of a class
    /// the receiver's class does not derive from, where the receiver names a class, or else a member of the caller's
    /// own owner.
    // constraint: the receiver's class alone answers a send, with the classes it derives from
    // (`SemaObjC::LookupMethodInObjectType`, clang/lib/Sema/SemaExprObjC.cpp:1939, and
    // `ObjCInterfaceDecl::lookupMethod`, clang/lib/AST/DeclObjC.cpp:696 and :745), so where the graph holds no class of
    // the receiver, the namesake the name alone reaches is no likelier the callee than any other: `[name length]` in a
    // class with a `length` of its own most often asks a string, and `tint.color` on a `UIColor` asks no `color` of the
    // file's other classes
    pub(crate) fn sends_to_another_class(&self, call: &Call, at: SymbolAt) -> bool {
        call.sends_a_message && !self.receiver_spells_owner(call, at) && {
            let owner = self.owner(at);
            self.class_receiver(call).map_or_else(
                || owner.is_some() && owner == self.owner(call.caller_at()),
                |class| owner.is_none_or(|owner| !self.owner_derives_from(class, owner)),
            )
        }
    }

    /// The class the call's receiver names, which a chain of fields, `.lock` or `->layer`, does not.
    fn class_receiver(&self, call: &Call) -> Option<Str> {
        self.named_receiver(call).filter(|&receiver| {
            let spelled = self.graph.strings.resolve(receiver);
            !spelled.contains('.') && !spelled.contains("->")
        })
    }

    // constraint: C# looks a simple name up in the class around it, with what that class inherits, before it reads the
    // namespace, standard `expressions.md` 12.8.4, and a name alone finds no explicit implementation
    /// Under [`NamespaceTypes::Enclosing`], the member a bare method call names: the one the caller's class holds in
    /// any of its parts, else the one the nearest type above it holds.
    pub(crate) fn member_a_bare_call_names(
        &self,
        call: &Call,
        candidates: &Candidates<'_>,
    ) -> Option<SymbolAt> {
        if self.conventions.namespace_types != NamespaceTypes::Enclosing
            || call.receiver.is_some()
            || !call.calls_a_method
        {
            return None;
        }
        let class = self.class_of(call.caller_at())?;
        (self.parts(class))
            .find_map(|part| self.held_by(part, candidates))
            .or_else(|| self.member_above(class, candidates))
            .filter(|&at| !self.is_explicit(at))
    }

    /// What a call through one of [`kartta_lang::Conventions::base_receivers`] binds: the member of the name that the
    /// first base the caller's class declares, in any of its parts, holds, else the nearest class above that base, and
    /// nothing where the graph holds neither or a field hides the member. `None` for any other receiver, and for a
    /// caller in no class the graph holds, as a method of a class the language writes without a name, whose call the
    /// tiers below bind.
    pub(crate) fn member_of_the_caller_s_base(&self, call: &Call) -> Option<Result<Bound, Miss>> {
        let receiver = self.named_receiver(call)?;
        if !(self.conventions.base_receivers).contains(&self.graph.strings.resolve(receiver)) {
            return None;
        }
        let class = self.class_of(call.caller_at())?;
        Some(
            self.held_by_a_base(class, &self.candidates(call))
                .filter(|&at| self.graph.sym(at).kind != SymbolKind::Field)
                .map(|at| (at, confidence::RECEIVER))
                .ok_or(Miss::NotAdmitted),
        )
    }

    // constraint: the base receiver names the class the caller's class extends, which a language writes as its first
    // base, PHP's `extends` before its interfaces and its traits, and C# in any one of the parts of a class, where
    // another can name an interface first (`classes.md`:868); above that class, the member is the one the nearest
    // type holds, a class's traits before the class it extends in turn
    fn held_by_a_base(&self, class: SymbolAt, candidates: &Candidates<'_>) -> Option<SymbolAt> {
        let level = (self.parts(class))
            .filter_map(|part| Some((part, *self.declared_bases(part).first()?)))
            .flat_map(|(part, base)| self.base_types(base, part, holds_a_body))
            .filter(|&ty| self.graph.sym(ty).kind != SymbolKind::Trait)
            .collect();
        self.nearest_holder((class, level), candidates, holds_a_body)
    }

    /// The member of the name that the nearest type holds, walking from `level`, the types nearest `class`, up through
    /// the parents of each level, a level's traits first, taking the types `admitted` admits; the first field of the
    /// name in that walk where one stands ahead of the member, or where the walk finds none and a field answers alone.
    fn nearest_holder(
        &self,
        (class, mut level): (SymbolAt, Vec<SymbolAt>),
        candidates: &Candidates<'_>,
        admitted: fn(SymbolKind) -> bool,
    ) -> Option<SymbolAt> {
        let mut walked: HashSet<SymbolAt, FixedState> = HashSet::default();
        walked.insert(class);
        level.retain(|&ty| walked.insert(ty));
        let mut field = None;
        while !level.is_empty() {
            let held = self.held_at_level(&level, candidates, &mut field);
            if held.is_some() {
                return field.or(held);
            }
            level = self.parents_of(&level, admitted);
            level.retain(|&ty| walked.insert(ty));
        }
        field.filter(|_| self.a_field_answers_alone())
    }

    /// The member of the name that the first type of `level` to hold one holds, keeping in `field` the first field of
    /// the name a type ahead of that one holds.
    fn held_at_level(
        &self,
        level: &[SymbolAt],
        candidates: &Candidates<'_>,
        field: &mut Option<SymbolAt>,
    ) -> Option<SymbolAt> {
        (level.iter().flat_map(|&ty| self.parts(ty))).find_map(|ty| {
            let held = self.held_by(ty, candidates);
            if held.is_none() {
                *field = field.or_else(|| self.field_held_by(ty, candidates));
            }
            held
        })
    }

    /// Whether `above` is among the types the member walk reaches above `class`, however far up.
    pub(crate) fn is_above(&self, above: SymbolAt, class: SymbolAt) -> bool {
        self.has_above(class, |ty| ty == above)
    }

    // constraint: the arms of a `try` or an `if` that take a base from two modules leave open which class it is, so a
    // member only such a base lends is no surer than the base
    /// The tier of a call on an instance of `class` that binds the member `at`, one `class` holds or a class above it.
    pub(crate) fn member_tier(&self, class: SymbolAt, at: SymbolAt) -> u8 {
        let is_settled = |child: SymbolAt, written: Str| {
            !matches!(
                self.imported_parent(child, written),
                Some(Ok((_, confidence::FIRST_PARTY)))
            )
        };
        let only_an_open_base_leads_to = |holder: SymbolAt| {
            let is_holder = |ty| ty == holder;
            holder != class
                && !self.has_above_through(class, is_holder, is_settled)
                && self.has_above(class, is_holder)
        };
        if self.modules_are_namespaces()
            && self.class_of(at).is_some_and(only_an_open_base_leads_to)
        {
            confidence::FIRST_PARTY
        } else {
            confidence::RECEIVER
        }
    }

    /// Whether `matches` holds for a type the member walk reaches above `class`, however far up.
    fn has_above(&self, class: SymbolAt, matches: impl Fn(SymbolAt) -> bool) -> bool {
        self.has_above_through(class, matches, |_, _| true)
    }

    fn has_above_through(
        &self,
        class: SymbolAt,
        matches: impl Fn(SymbolAt) -> bool,
        passes: impl Fn(SymbolAt, Str) -> bool + Copy,
    ) -> bool {
        let mut walked = vec![class];
        let mut level = vec![class];
        while !level.is_empty() {
            let mut parents = self.parents_through(&level, |_| true, passes);
            if parents.iter().any(|&ty| matches(ty)) {
                return true;
            }
            parents.retain(|at| !walked.contains(at));
            parents.sort_unstable();
            parents.dedup();
            walked.extend_from_slice(&parents);
            level = parents;
        }
        false
    }

    /// The types that the types of `level` name as parents, a trait before any other type.
    fn parents_of(&self, level: &[SymbolAt], admitted: fn(SymbolKind) -> bool) -> Vec<SymbolAt> {
        self.parents_through(level, admitted, |_, _| true)
    }

    /// As [`parents_of`](Self::parents_of), through the parents alone that `passes` takes, each with its writer.
    fn parents_through(
        &self,
        level: &[SymbolAt],
        admitted: fn(SymbolKind) -> bool,
        passes: impl Fn(SymbolAt, Str) -> bool + Copy,
    ) -> Vec<SymbolAt> {
        let mut parents: Vec<SymbolAt> = level
            .iter()
            .flat_map(|&ty| self.parts(ty))
            .flat_map(|ty| {
                let parents = self.graph.file(ty.file).parents_of(ty.index).iter();
                parents
                    .filter(move |parent| passes(ty, parent.written))
                    .flat_map(move |parent| self.types_of_a_parent(ty, parent, admitted))
            })
            .collect();
        parents.sort_by_key(|&ty| self.graph.sym(ty).kind != SymbolKind::Trait);
        parents
    }

    /// The types of a kind `admitted` admits that `ty` names by `parent`: where a file's imports tell its types, those
    /// it declares or imports by the name.
    pub(crate) fn types_of_a_parent(
        &self,
        ty: SymbolAt,
        parent: &Parent,
        admitted: fn(SymbolKind) -> bool,
    ) -> Vec<SymbolAt> {
        if self.reads_types_through_imports() {
            return self
                .held_types(ty, parent.written, Meaning::Type)
                .into_iter()
                .filter(|held| held.tier == confidence::RECEIVER)
                .flat_map(|held| held.types)
                .filter(|&above| above != ty && admitted(self.graph.sym(above).kind))
                .collect();
        }
        let Some(owner) = self.parent_name(ty, parent.written) else {
            return Vec::new();
        };
        self.base_types(self.declared_base(ty, parent, owner), ty, admitted)
    }

    // constraint: a parent is often a class of another module, which no scope around the child spells, so the walk
    // reads it by its last name, as `Base` for `b.Base`, and the file's imports tell the namesakes of that name apart
    /// The last name of the parent `ty` writes as `written`, or that of the definition an import binds it to, which a
    /// type of the graph can hold: `None` where the name the parent starts with comes from outside the repository.
    fn parent_name(&self, ty: SymbolAt, written: Str) -> Option<Str> {
        if let Some(found) = self.imported_parent(ty, written) {
            return Some(self.graph.sym(found.ok()?.0).name);
        }
        let strings = &self.graph.strings;
        let written = strings.resolve(written);
        let head = written
            .split(QUALIFIER_SEPARATORS)
            .next()
            .unwrap_or(written);
        if self.conventions.value_uses == ValueUses::Imported
            && strings
                .get(head)
                .is_some_and(|head| self.binding(ty.file, head) == Some(None))
        {
            return None;
        }
        strings.get(last_segment(written))
    }

    // constraint: a module sees another file's class only through an import, so a class of the name in its directory
    // that it does not import is a namesake, not the name it writes
    /// Whether `located`, the types of one name nearest `file`, lie past what `file` imports, where the language
    /// imports what a module uses.
    fn past_the_imports(&self, file: u32, located: &[SymbolAt]) -> bool {
        self.conventions.value_uses == ValueUses::Imported
            && located
                .first()
                .is_some_and(|&ty| self.distance_from(file)(ty) > IMPORTED)
    }

    // constraint: a member's owner is the chain of classes inside its file, which a qualified name runs past into the
    // module, so the owner is a tail of the type's qualified name, and the body tells a namesake's members apart
    /// The candidate that `ty` itself holds.
    fn held_by(&self, ty: SymbolAt, candidates: &Candidates<'_>) -> Option<SymbolAt> {
        let strings = &self.graph.strings;
        let qualified = strings.resolve(self.graph.sym(ty).qualified_name);
        let body = self.body(ty);
        std::iter::once(qualified)
            .chain(tails(qualified))
            .filter_map(|owner| strings.get(owner))
            .find_map(|owner| {
                (candidates.with_owner(self.graph, owner).iter())
                    .copied()
                    .find(|&at| body.contains(at.file, self.graph.sym(at).line))
            })
    }

    /// Whether a field stops the walk with no member above it, not only ahead of one.
    fn a_field_answers_alone(&self) -> bool {
        self.conventions.receiver_members == ReceiverMembers::InheritedUpToAnyField
    }

    /// The field of the name that `ty` itself holds, where the convention has a field stop the walk, and the field
    /// holds a value: one recorded with a value type only declares the name.
    fn field_held_by(&self, ty: SymbolAt, candidates: &Candidates<'_>) -> Option<SymbolAt> {
        if !matches!(
            self.conventions.receiver_members,
            ReceiverMembers::InheritedUpToFields | ReceiverMembers::InheritedUpToAnyField
        ) {
            return None;
        }
        let strings = &self.graph.strings;
        let qualified = strings.resolve(self.graph.sym(ty).qualified_name);
        let body = self.body(ty);
        let holds = |owner: Str| {
            let owner = strings.resolve(owner);
            std::iter::once(qualified)
                .chain(tails(qualified))
                .any(|tail| tail == owner)
        };
        let mut named = candidates.in_file(self.graph, ty.file).iter().copied();
        named.find(|&at| {
            let symbol = self.graph.sym(at);
            symbol.kind == SymbolKind::Field
                && body.contains(at.file, symbol.line)
                && symbol.owner.is_some_and(holds)
                && self.graph.file(at.file).value_types(at.index).is_none()
        })
    }

    // constraint: a class is never its own base, so a base that shares the class's name, Quirrel's `class
    // (itemsModal.handlerClass)` in a `handlerClass` of its own, is the nearest other type of that name; a file
    // reaches a type of another scope through an include, as PHP's `use` of a class the repository's autoload maps, so
    // a type of another scope that the child's file neither holds, includes nor shares a directory with is a namesake
    // of a base outside the graph, PHPUnit's `TestCase` for `Illuminate\Foundation\Testing\TestCase`
    /// The types of a kind `admitted` admits that `base`, which `child` declares, names, the nearest to `child` first.
    fn base_types(
        &self,
        base: DeclaredBase,
        child: SymbolAt,
        admitted: fn(SymbolKind) -> bool,
    ) -> Vec<SymbolAt> {
        if let Some(found) = self.imported_parent(child, base.written) {
            let is_base = |&at: &SymbolAt| {
                let kind = self.graph.sym(at).kind;
                at != child && derives(kind) && admitted(kind)
            };
            let base = found.ok().map(|(at, _)| at);
            return base.filter(is_base).into_iter().collect();
        }
        let in_scope = self.parent_in_scope(child, base.written);
        let admits = |ty: SymbolAt| {
            admitted(self.graph.sym(ty).kind)
                && in_scope(ty)
                && (ty.file == child.file || !self.is_native(base.written))
        };
        if base.written_from_root {
            let mut located = self.located_base_types(base, child);
            located.retain(|&ty| admits(ty));
            return located;
        }
        let mut located = self.located_types(base.owner, child.file, admits);
        if self.past_the_imports(child.file, &located) {
            return Vec::new();
        }
        if located
            .first()
            .is_some_and(|&ty| self.distance_from(child.file)(ty) == FAR)
        {
            let scope = self.graph.qualifier(child);
            located.retain(|&ty| self.graph.qualifier(ty) == scope);
        }
        located
    }

    /// The owner `at` is a member of, as its qualified name spells it: `A\App` for `A\App::m`.
    pub(crate) fn qualified_owner(&self, at: SymbolAt) -> Option<&str> {
        let owner = self
            .graph
            .qualifier(at)?
            .trim_end_matches(QUALIFIER_SEPARATORS);
        (!owner.is_empty()).then_some(owner)
    }

    /// Whether `at`, a member of `holder`, is qualified through the companion object of `holder`.
    pub(crate) fn is_of_a_companion(&self, at: SymbolAt, holder: SymbolAt) -> bool {
        self.qualified_owner(at) != Some(self.qualified_name(holder))
    }

    pub(crate) fn chain_ends_in(&self, owner: Str, receiver: Str, separator: &str) -> bool {
        let strings = &self.graph.strings;
        strings
            .resolve(owner)
            .strip_suffix(strings.resolve(receiver))
            .is_some_and(|chain| chain.ends_with(separator))
    }

    /// Whether `call` is a member call on the empty receiver in a language that guesses no member near its caller.
    fn guesses_no_member_near(&self, call: &Call) -> bool {
        self.conventions.calls_on_values == CallsOnValues::NoNearestGuess
            && call
                .receiver
                .is_some_and(|receiver| self.graph.strings.resolve(receiver).is_empty())
    }

    /// Whether `at` is the caller or a declaration of the caller's qualified name, while a callable of another
    /// qualified name answers the call's name.
    fn forwards_past_the_caller(&self, call: &Call, at: SymbolAt) -> bool {
        let caller = call.caller_at();
        let own = self.graph.sym(caller).qualified_name;
        let declares_the_caller = || {
            self.graph.sym(at).qualified_name == own
                && (self.graph.file(at.file).callable(at.index))
                    .is_some_and(|callable| callable.role == CallableRole::Declaration)
        };
        (at == caller || declares_the_caller())
            && self.named(call.callee).iter().any(|&other| {
                let symbol = self.graph.sym(other);
                symbol.qualified_name != own && self.is_call_target(symbol)
            })
    }

    pub(crate) fn resolve_by_proximity(
        &self,
        call: &Call,
        candidates: &Candidates<'_>,
        reach: Option<&Reach>,
    ) -> Option<Bound> {
        if self.guesses_no_member_near(call) {
            return None;
        }
        let caller_file = self.graph.file(call.file);
        let values = self.bodies_values(call, candidates);
        let [value_in_dir, value_in_parent_dir, value_first_party] =
            values.fold([false; 3], |[dir, parent, first], at| {
                let file = self.graph.file(at.file);
                [
                    dir || file.dir == caller_file.dir,
                    parent || file.parent_dir == caller_file.parent_dir,
                    first || !self.graph.sym(at).flags.is_vendored(),
                ]
            });
        let same_dir = self.nameable_by(call, candidates.in_dir(self.graph, caller_file.dir));
        let (nearby, confidence, value_nearby) = if same_dir.is_empty() && !value_in_dir {
            let parent_dir = self.nameable_by(
                call,
                candidates.in_parent_dir(self.graph, caller_file.parent_dir),
            );
            if !parent_dir.is_empty() || value_in_parent_dir {
                (parent_dir, confidence::PARENT_DIR, value_in_parent_dir)
            } else if candidates.turned_away {
                // constraint: the code outside vendored code is no nearer the caller than the one callable of the name
                // is, so a name that packages the caller's is not built with also define binds no guess there
                return None;
            } else {
                let nearby = self.nameable_by(call, candidates.first_party(self.graph));
                (nearby, confidence::FIRST_PARTY, value_first_party)
            }
        } else {
            (same_dir, confidence::SAME_DIR, value_in_dir)
        };
        if value_nearby {
            return None;
        }
        let nearby = nearby.iter().copied();
        let shape = if call.receiver.is_some() && confidence == confidence::FIRST_PARTY {
            Shape::Member
        } else {
            self.shape(call, &nearby, reach)
        };
        // constraint: code outside the graph can define a name the graph holds, and a definition a call's arguments
        // turn away shows the name has overloads, so the nearest definition that fits is a guess
        let guess = |at| {
            if self.passes_too_few_as_near(call, candidates.named, confidence) {
                None
            } else if self.takes_too_few_arguments(call, candidates.named) {
                Some((at, confidence::FIRST_PARTY))
            } else {
                Some((at, confidence))
            }
        };
        self.one_callable(&shape, nearby.clone())
            .or_else(|| self.constructor_of_a_type_outside(&shape, &nearby))
            .and_then(guess)
    }

    /// The definitions of `near` that `call` can name, as [`Cascade::is_kept_from`] reads it.
    pub(crate) fn nameable_by<'n>(
        &self,
        call: &Call,
        near: Cow<'n, [SymbolAt]>,
    ) -> Cow<'n, [SymbolAt]> {
        let Some(first) = near.iter().position(|&at| self.is_kept_from(call, at)) else {
            return near;
        };
        let mut nameable = near[..first].to_vec();
        nameable
            .extend((near[first + 1..].iter().copied()).filter(|&at| !self.is_kept_from(call, at)));
        Cow::Owned(nameable)
    }

    fn constructor_of_a_type_outside(
        &self,
        shape: &Shape,
        nearby: &(impl Iterator<Item = SymbolAt> + Clone),
    ) -> Option<SymbolAt> {
        if !matches!(
            shape,
            Shape::Free
                | Shape::FreeFunction
                | Shape::Global
                | Shape::FreeOrInherited(_)
                | Shape::FreeOrEnclosing(_)
        ) {
            return None;
        }
        let outside = |at: SymbolAt| {
            self.constructor_types(at)
                .is_some_and(|types| !nearby.clone().any(|other| types.contains(&other)))
        };
        let mut constructors = nearby.clone();
        let first = constructors.next()?;
        (nearby.clone().all(outside) && self.is_one_callable(first, constructors)).then_some(first)
    }
}

// constraint: an interface holds no body a call through the base receiver can run
/// Whether a type of `kind` can hold a member's body.
fn holds_a_body(kind: SymbolKind) -> bool {
    kind != SymbolKind::Interface
}

/// Whether a value can be of a type of `kind`: of one that derives, or of an enum.
pub(crate) const fn has_values(kind: SymbolKind) -> bool {
    derives(kind) || matches!(kind, SymbolKind::Enum)
}

/// Whether a base of `kind` hands its members on to the types that name it: a class, a struct, an interface, a trait or
/// a namespace.
const fn hands_members_on(kind: SymbolKind) -> bool {
    derives(kind) || matches!(kind, SymbolKind::Namespace)
}

/// The class a receiver spells before the fields it reads through, `Out` of `Out.value->next`, empty where the first
/// field is one of the caller's class, `.lock`, and the links of those fields, each a field after the operator that
/// takes what comes after it, before the `[]` of an element of it; `None` where the receiver spells no field.
pub(crate) fn fields_spelled(receiver: &str) -> Option<(&str, &str)> {
    let mut start = receiver.len();
    loop {
        let link = &receiver[..start];
        let link = link.strip_suffix("[]").unwrap_or(link);
        let name = link.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
        if name.len() == link.len() {
            break;
        }
        start = match (name.strip_suffix("->"), name.strip_suffix('.')) {
            (Some(root), _) | (None, Some(root)) => root.len(),
            (None, None) => break,
        };
    }
    (start < receiver.len()).then(|| receiver.split_at(start))
}

/// The fields of the links `fields_spelled` cuts, `.lock->locks[]`, each with how many pointers the operator after it
/// goes through: `->` is one, and `[]` one more.
fn field_links(links: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut rest = links;
    std::iter::from_fn(move || {
        let (pointers, link) = rest
            .strip_prefix("->")
            .map(|link| (1, link))
            .or_else(|| rest.strip_prefix('.').map(|link| (0, link)))?;
        let end = link.find(['.', '-', '[']).unwrap_or(link.len());
        let (name, after) = link.split_at(end);
        let (pointers, after) = after
            .strip_prefix("[]")
            .map_or((pointers, after), |after| (pointers + 1, after));
        rest = after;
        Some((pointers, name))
    })
}

/// Whether `head`, the signature of the method `name`, has `abstract` among the modifiers right before its `function`,
/// whatever the text of an attribute says.
fn is_written_abstract(head: &str, name: &str) -> bool {
    let mut modifiers = head.rmatch_indices(name).filter_map(|(at, _)| {
        let before = head[..at].trim_end_matches(|c: char| c == '&' || c.is_whitespace());
        let mut words = before.split_whitespace().rev();
        words
            .next()?
            .eq_ignore_ascii_case("function")
            .then_some(words)
    });
    modifiers.next().is_some_and(|words| {
        words
            .take_while(|word| word.bytes().all(|byte| byte.is_ascii_alphabetic()))
            .any(|word| word.eq_ignore_ascii_case("abstract"))
    })
}

pub(crate) const fn is_value(kind: SymbolKind) -> bool {
    matches!(kind, SymbolKind::Variable | SymbolKind::Constant)
}
