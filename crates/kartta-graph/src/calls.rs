use std::borrow::Cow;
use std::cell::{LazyCell, RefCell};
use std::cmp::Reverse;
use std::collections::VecDeque;
use std::fmt;
use std::hash::Hash;
use std::ops::Range;
use std::rc::Rc;

use foldhash::fast::FixedState;
use hashbrown::{HashMap, HashSet};
use kartta_lang::{Access, Accessor, DataUses, SymbolKind};

use crate::confidence;
use crate::dispatch::{self, Declared, Dispatching};
use crate::graph::{
    Candidate, Definition, Graph, QUALIFIER_SEPARATORS, Rename, Selector, distinct, is_data_kind,
    is_referent, keep_first, listed, narrow,
};
use crate::implementations::Types;
use crate::parts::Parts;
use crate::resolution::{Miss, Unbound};
use crate::resolve::{Call, Cascade, Derived, ReceiverType, UseMiss, derived};
use crate::stored::{Entry, Site, StoredUse, SymbolAt, UseAt, UseReceiver};
use crate::strings::Str;

/// How far a walk over calls goes, and which calls it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Limits {
    /// How many calls away from the symbol the walk goes: 1 takes the direct calls alone.
    pub depth: u32,
    /// The least [`confidence`](crate::confidence) a call needs to be taken, 0 to 100; 0 takes every call.
    pub min_confidence: u8,
    /// How many symbols the walk reaches before it stops, the symbol it starts from included; 0 sets no cap.
    pub max_symbols: usize,
    /// How many of the calls that bound no definition a walk over callees lists in [`Walk::unbound`]; 0 lists none.
    pub unbound: usize,
    /// How many of the calls [`Walk::ambiguous`] counts a walk over callers lists in [`Walk::ambiguous_sites`]; 0
    /// lists none.
    pub ambiguous: usize,
}

impl Limits {
    /// A walk `depth` calls deep that takes every call and reaches as many symbols as there are.
    #[must_use]
    pub const fn new(depth: u32) -> Self {
        Self {
            depth,
            min_confidence: 0,
            max_symbols: 0,
            unbound: 0,
            ambiguous: 0,
        }
    }

    /// These limits with the confidence floor set to `min_confidence`.
    #[must_use]
    pub const fn with_min_confidence(self, min_confidence: u8) -> Self {
        Self {
            min_confidence,
            ..self
        }
    }

    /// These limits with the symbol cap set to `max_symbols`.
    #[must_use]
    pub const fn with_max_symbols(self, max_symbols: usize) -> Self {
        Self {
            max_symbols,
            ..self
        }
    }

    /// These limits listing at most `unbound` of the calls a walk over callees counts in [`Walk::unresolved`].
    #[must_use]
    pub const fn with_unbound(self, unbound: usize) -> Self {
        Self { unbound, ..self }
    }

    /// These limits listing at most `ambiguous` of the calls a walk over callers counts in [`Walk::ambiguous`].
    #[must_use]
    pub const fn with_ambiguous(self, ambiguous: usize) -> Self {
        Self { ambiguous, ..self }
    }
}

/// A symbol a walk over calls reached, and the call it reached it through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Reached<'g> {
    /// The symbol: a caller in a walk over callers, a callee in a walk over callees.
    pub symbol: Definition<'g>,
    /// How many calls away from the start it is.
    pub depth: u32,
    /// How sure the resolution of the call is, 15 to 95: the [`confidence`](crate::confidence) of the tier of the
    /// cascade that bound it, at most [`FIRST_PARTY`](crate::confidence::FIRST_PARTY) for a call that reaches the
    /// symbol [`through`](Self::through) a parent its owner reaches only through a base its file's imports name.
    pub confidence: u8,
    /// The one-based line of the call, in the caller's file. Where a caller calls a callee from several lines, the
    /// first line among the calls the most confident tier bound, those outside every closure first. Where the caller
    /// reaches the callee [`through`](Self::through) a parent's member, only the calls whose own receiver may run the
    /// callee count.
    pub line: u32,
    /// The member the call or the use binds where it reaches the member that runs only through it: a method of the same
    /// name that a parent of that member's owner declares, an interface, a trait or a base class, or a property
    /// likewise. The call or the use is made on that parent, so it runs whichever implementation the value holds, this
    /// one or another implementor's. Of several such methods the caller reaches it through, the one its most confident
    /// call binds, then the one its first such call binds, then the first in path order, as between copies of one
    /// interface in two files. A walk over callees lists such a method after the callees the expanded symbol's calls
    /// bind. In either walk, also the field of function type a Go call calls where it reaches the function only as a
    /// value the caller's package assigns to that field, so it runs whichever function the field holds. `None` for a
    /// call that binds the reached symbol itself, and for one that goes [`through_outside`](Self::through_outside).
    pub through: Option<Definition<'g>>,
    /// The type the graph holds no definition of that the call is made on a value of, by its full name, where the call
    /// binds nothing and reaches the member that runs only because that member's owner, or a type above it, names the
    /// type as a parent: an interface or a base class of a library outside the tree. The call runs whichever
    /// implementation the value holds, this one, another implementor's or one outside the tree.
    pub through_outside: Option<&'g str>,
    /// Whether a closure holds every call between the caller and the callee that the walk took them through: a
    /// function literal, a lambda or a closure in the caller's code, which runs when it is called, and not when the
    /// caller runs, as [`CallRef::in_closure`](kartta_lang::CallRef::in_closure) says, or as
    /// [`UseRef::in_closure`](kartta_lang::UseRef::in_closure) says of a use that calls an accessor. Where a call
    /// outside every closure binds them too, this is false and [`line`](Self::line) is that call's line, of the calls
    /// the most confident tier bound. Always false in a language whose extraction marks neither a call nor a use.
    pub in_closure: bool,
}

/// What a walk over calls found, and what it left out.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Walk<'g> {
    /// The symbol the walk starts from: the callable the name selects, a declaration's linked definition.
    pub root: Definition<'g>,
    /// The other callables the name selects, which the walk did not start from.
    pub passed_over: usize,
    /// The most called of those, the most first, then in path order, at most the selector's
    /// [`candidate_limit`](Selector::candidate_limit).
    pub candidates: Vec<Candidate<'g>>,
    /// The symbols reached, each once, nearest first.
    pub reached: Vec<Reached<'g>>,
    /// Whether the symbol cap stopped the walk.
    pub truncated: bool,
    /// The symbols the cap turned away, each once.
    pub turned_away: usize,
    /// How many calls from the root the walk reached every symbol within its limits: the limits' depth, or where the
    /// cap first turned a symbol away, the depth of the symbol whose calls it was taking, whose own were all reached.
    pub whole_depth: u32,
    /// The symbols reached whose own calls the walk did not follow: those at the depth bound, the root itself at a
    /// depth of 0, and those the cap left.
    pub unexpanded: usize,
    /// The symbols the confidence floor left out, counted at each symbol the walk expanded that calls them or that they
    /// call: a symbol that calls another from several lines counts once there, at its most confident call. A walk over
    /// callers also counts the files of [`file_scope`](Self::file_scope) the floor left out, as it counts calls: at
    /// each expanded symbol a file names, until one lists the file.
    pub below_confidence: usize,
    /// The calls at the symbols a walk over callees expanded that bound no definition the graph holds: calls into
    /// code outside it, and calls the cascade could not tell apart. A construction of a class outside the graph is one
    /// such call, whatever the language records for its constructor. A call that reaches a method through a type
    /// outside the graph is none of them. A walk over callers counts none.
    pub unresolved: usize,
    /// The first of the [`unresolved`](Self::unresolved) calls, in the order the walk expanded their callers and each
    /// caller's calls by name before its local calls, at most the limits' [`unbound`](Limits::unbound).
    pub unbound: Vec<Unbound<'g>>,
    /// The calls of the root's name that bound no definition because several definitions of the name may be meant and
    /// none is nearer, made as a call of the root can be made: through a receiver for a member, and for a free
    /// definition bare, or through a receiver where no member of the name is a call target, and passing a count of
    /// arguments the root takes where the call counts them. A call left ambiguous among the types of a union its
    /// receiver spells counts for the members of those types alone, and one on a value of a type outside the graph for
    /// the extension functions of other such types alone where its file sees one. The
    /// [`not_included`](Self::not_included) calls count too. Any of them may call the root, and none is among
    /// [`reached`](Self::reached). Counted for the root alone, so every depth counts the same; a root local to a body
    /// counts none, and neither does a walk over callees.
    pub ambiguous: usize,
    /// Of the [`ambiguous`](Self::ambiguous) calls, those that miss as [`Miss::NotIncluded`]: the root is the one
    /// method of the name, and no include of their file reaches it. Each is on the root's owner or a class below it, or
    /// on a value of unknown class in a file that makes a call on that owner, and its file reaches no type of the
    /// owner's name.
    pub not_included: usize,
    /// The calls of the root's name left ambiguous and made as [`ambiguous`](Self::ambiguous) counts them, but
    /// passing a count of arguments the root does not take, which [`ambiguous`](Self::ambiguous) leaves out: none of
    /// them can call the root. Counted as [`ambiguous`](Self::ambiguous) is, so none for a root local to a body or a
    /// walk over callees.
    pub ambiguous_other_arity: usize,
    /// The first of the [`ambiguous`](Self::ambiguous) calls, at most the limits'
    /// [`ambiguous`](Limits::ambiguous), in the order [`Ambiguous`] gives.
    pub ambiguous_sites: Vec<Ambiguous<'g>>,
    /// The files whose top level, outside every definition, calls or uses the name of a symbol the walk expanded and
    /// sees that symbol, each once, at the depth past the nearest such symbol, nearest first, then in path order:
    /// callers no symbol holds, so the walk does not go past them. A file whose top level names the root is at a depth
    /// of 1, one that names a caller at a depth of 1 is at 2. A walk over callees lists none, and neither does a symbol
    /// no call binds, such as a field, whose name a top level reads rather than calls, nor a symbol the walk did not
    /// expand: those at the depth bound and those the cap left, which [`unexpanded`](Self::unexpanded) counts.
    pub file_scope: Vec<FileScope<'g>>,
    /// The root's call of itself, which [`reached`](Self::reached) does not list, since the walk starts there and
    /// reaches each symbol once; one under the confidence floor counts in
    /// [`below_confidence`](Self::below_confidence) instead. A symbol the walk reaches further out that calls itself
    /// is listed once, as every symbol is.
    pub self_call: Option<SelfCall>,
    /// Whether the root is a variable, a constant, a function or a type local to the body that declares it, as
    /// [`References::local_value`] says: no use binds such a value, so a walk over its callers reaches only the calls
    /// of it from inside that body, and none of its uses as a value.
    pub local_value: bool,
    /// The recorded uses of a function or a method root that read it as a value outside a call, at the confidence
    /// floor or above, one a line for each way a line reads it, as [`References::counts`] counts reads and updates:
    /// code may call it through any of them, and the walk does not follow them. Counted for a walk over callers, and 0
    /// for a walk over callees.
    pub value_reads: usize,
    /// Whether the root is an accessor of a property, by the words its signature writes as
    /// [`kartta_lang::Conventions::accessor_words`] names them or the decorator it opens with as
    /// [`kartta_lang::Conventions::accessor_decorators`] does: each member read or write of the property that runs it
    /// is a call of it. Read for a walk over callers, and false for a walk over callees.
    pub accessor: bool,
}

/// A call of a symbol from its own body: a recursion, or a call of another definition of its name that bound the
/// symbol itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct SelfCall {
    /// How sure the resolution of the call is, 15 to 95: the [`confidence`](crate::confidence) of the tier of the
    /// cascade that bound it.
    pub confidence: u8,
    /// The one-based line of the call; where the symbol calls itself from several lines, the first line among the
    /// calls the most confident tier bound.
    pub line: u32,
}

/// A file whose top level calls or uses a name, outside every definition.
///
/// The graph keeps the names a file's top level spells, each with the first line that spells it, so whether a call or
/// a use spelled it is not known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct FileScope<'g> {
    /// The root-relative path of the file.
    pub file: &'g str,
    /// How sure the name is to mean the symbol, by how the file sees it: the [`confidence`](crate::confidence) of a
    /// definition in the same file, in its package, or in a file it includes.
    pub confidence: u8,
    /// How many calls away from the start of a walk over callers it is, as [`Reached::depth`] counts them: 1 for a
    /// file whose top level names the root, one past the depth of the caller it names otherwise. 1 in
    /// [`References::file_scope`], whose files name the symbol itself.
    pub depth: u32,
    /// The one-based line, in the file, of the first call or use of its top level that spells the name the file is
    /// listed through.
    pub line: u32,
}

/// Which of a symbol's sites [`Graph::references`] answers, and how many of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct SiteQuery {
    /// The least [`confidence`](crate::confidence) a site needs, 0 to 100; 0 takes every site.
    pub min_confidence: u8,
    /// The uses kept: those that read the symbol or name it as a type for [`Access::Read`], that assign or
    /// delete it for [`Access::Write`], the updates alone for [`Access::Update`], and the uses as a type alone for
    /// [`Access::Type`]; an update reads and assigns, and no call is kept. `None` keeps every site.
    pub access: Option<Access>,
    /// How many sites the answer lists at most.
    pub limit: usize,
}

impl SiteQuery {
    /// A query for at most `limit` sites, of any confidence and any access.
    #[must_use]
    pub const fn new(limit: usize) -> Self {
        Self {
            min_confidence: 0,
            access: None,
            limit,
        }
    }

    /// This query with the confidence floor set to `min_confidence`.
    #[must_use]
    pub const fn with_min_confidence(self, min_confidence: u8) -> Self {
        Self {
            min_confidence,
            ..self
        }
    }

    /// This query keeping only the uses that touch the symbol as `access` says.
    #[must_use]
    pub const fn with_access(self, access: Access) -> Self {
        Self {
            access: Some(access),
            ..self
        }
    }

    const fn keeps(self, access: Option<Access>) -> bool {
        match (self.access, access) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(Access::Read), Some(access)) => access.reads() || matches!(access, Access::Type),
            (Some(Access::Write), Some(access)) => access.writes(),
            (Some(Access::Update), Some(access)) => matches!(access, Access::Update),
            (Some(Access::Type), Some(access)) => matches!(access, Access::Type),
        }
    }
}

/// A site that uses a symbol: a call of it, or a use of its name outside a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Reference<'g> {
    /// The symbol whose body holds the site.
    pub site_of: Definition<'g>,
    /// The one-based line of the site.
    pub line: u32,
    /// How sure the resolution of the site is, 15 to 95: the [`confidence`](crate::confidence) of the tier that
    /// bound it.
    pub confidence: u8,
    /// Whether the site calls the symbol. A caller counts once, at the line of its call; any other use counts once a
    /// line for each way it touches the symbol.
    pub call: bool,
    /// Whether a closure in the code of [`site_of`](Self::site_of) holds the site: a call as
    /// [`Reached::in_closure`] says, and a use where it holds every use on the site's line that touches the symbol
    /// as [`access`](Self::access) says, as [`UseRef::in_closure`](kartta_lang::UseRef::in_closure) marks each.
    pub in_closure: bool,
    /// How the site touches the symbol; a call reads it.
    pub access: Access,
}

/// A call or a use of a symbol's name that may be the symbol's: it bound no definition, since several may be meant, or
/// since no include of its file reaches the symbol, as [`Walk::not_included`] counts.
///
/// A list of them holds those in the files that see the symbol first, as a name a file spells binds a definition it
/// sees: those in the symbol's own file, then in its package where a package is a directory, then in the files that
/// include or import its file; then the rest, each part by file and line. The order ranks; it rules none out, since a
/// call or a use through a value reaches the symbol wherever the value's type comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Ambiguous<'g> {
    /// The symbol whose body holds the call or the use.
    pub site_of: Definition<'g>,
    /// The one-based line of the call or the use.
    pub line: u32,
    /// Whether it is a call; a use takes a member of the name on a value.
    pub call: bool,
    /// How a use touches the name; a call reads it.
    pub access: Access,
}

/// How many sites of each kind a symbol has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub struct SiteCounts {
    /// The calls.
    pub calls: usize,
    /// The other uses that read the symbol.
    pub reads: usize,
    /// The uses that assign or delete it without reading it.
    pub writes: usize,
    /// The uses that read and assign it.
    pub updates: usize,
    /// The uses that name it as a type.
    pub types: usize,
}

impl SiteCounts {
    const fn add(&mut self, access: Option<Access>) {
        match access {
            None => self.calls += 1,
            Some(Access::Read) => self.reads += 1,
            Some(Access::Write) => self.writes += 1,
            Some(Access::Update) => self.updates += 1,
            Some(Access::Type) => self.types += 1,
        }
    }
}

/// The sites that use one symbol.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct References<'g> {
    /// The symbol the name selects.
    pub symbol: Definition<'g>,
    /// The other symbols the name selects, whose sites these are not.
    pub passed_over: usize,
    /// The most used of those, the most sites first, then in path order, at most the selector's
    /// [`candidate_limit`](Selector::candidate_limit).
    pub candidates: Vec<Candidate<'g>>,
    /// The sites, by file and line, at most the query's limit.
    pub sites: Vec<Reference<'g>>,
    /// The sites that pass the confidence floor and the access the query keeps, before the limit.
    pub total: usize,
    /// The sites of the access the query keeps that the confidence floor left out, and the files of
    /// [`file_scope`](Self::file_scope) it left out.
    pub below_confidence: usize,
    /// The sites that pass the confidence floor, of each kind, whatever access the query keeps.
    pub counts: SiteCounts,
    /// The files whose top level, outside every definition, calls or uses the symbol's name and sees the symbol, in
    /// path order, as [`Walk::file_scope`] lists them for a callable. They are no sites: the graph keeps one line for
    /// each and not how they touch the symbol, so neither the limit nor the access the query keeps bounds them. A file
    /// keeps no receiver for a name either, so for a member each file the name reaches through how the file sees it is
    /// a guess, at [`FIRST_PARTY`](crate::confidence::FIRST_PARTY). A file whose top level reads the name through the
    /// body the symbol's value names takes [`RECEIVER`](crate::confidence::RECEIVER) instead: that read carries its
    /// receiver.
    pub file_scope: Vec<FileScope<'g>>,
    /// The calls of the symbol's name that [`Walk::ambiguous`] counts for a walk from it, and the uses that take a
    /// member of its name on a value and bind no definition, because the graph could not follow the value's type and
    /// no other tier picked one of the members of the name, and those of the own receiver that several bases may
    /// hold: any of them, this one included, may be meant. The uses are counted for a member only.
    pub ambiguous: usize,
    /// The calls of the symbol's name that [`Walk::not_included`] counts for a walk from it.
    pub not_included: usize,
    /// The calls of the symbol's name that [`Walk::ambiguous_other_arity`] counts for a walk from it, which
    /// [`ambiguous`](Self::ambiguous) leaves out.
    pub ambiguous_other_arity: usize,
    /// The first of the [`ambiguous`](Self::ambiguous) calls and uses that the query's access keeps, at most its limit,
    /// in the order [`Ambiguous`] gives; the confidence floor bounds none, since none binds.
    pub ambiguous_sites: Vec<Ambiguous<'g>>,
    /// Whether the symbol is a variable, a constant, a function or a type local to the body that declares it, one of
    /// the extraction's [`local_symbols`](kartta_lang::Extraction::local_symbols): no use binds such a value, so its
    /// sites hold only the calls of it from inside that body, and none of its reads or writes, a function's uses as a
    /// value and a type's uses as a type or a value among them.
    pub local_value: bool,
}

impl References<'_> {
    /// Whether the graph holds no site of the access the query keeps and no file whose top level uses the symbol, at
    /// any confidence. It does not show that nothing uses the symbol: a language records only some uses.
    #[must_use]
    pub const fn holds_no_use(&self) -> bool {
        self.total == 0 && self.below_confidence == 0 && self.file_scope.is_empty()
    }
}

/// The shortest chain of calls the graph holds from one symbol to another.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct CallPath<'g> {
    /// The callable the first name selects.
    pub from: Definition<'g>,
    /// The callable the second name selects.
    pub to: Definition<'g>,
    /// The callers along the chain, `from` first, each calling the next and the last calling `to`; empty when no
    /// chain was found, and when `from` is `to`.
    pub hops: Vec<Reached<'g>>,
    /// Whether a chain was found within the depth bound; a symbol reaches itself with no hop.
    pub found: bool,
    /// Whether the symbol cap stopped the search before it covered the depth bound.
    pub truncated: bool,
    /// The callers the cap turned away at the callable where it stopped the search.
    pub turned_away: usize,
    /// The callers other than `from` the search reached at the depth bound, whose own callers it did not look at: a
    /// chain longer than the bound may pass through them.
    pub at_depth_bound: usize,
    /// The callers the confidence floor left out, counted at each callable the search looked at the callers of: a
    /// caller that calls it from several lines counts once there, at its most confident call.
    pub below_confidence: usize,
    /// The other callables each name selects, which the search did not start or end at: `from`'s, then `to`'s.
    pub passed_over: (usize, usize),
    /// The most called of each end's passed-over callables, `from`'s then `to`'s, the most first, then in path order,
    /// at most each end's selector's [`candidate_limit`](Selector::candidate_limit).
    pub candidates: (Vec<Candidate<'g>>, Vec<Candidate<'g>>),
    /// On a miss the symbol cap did not stop, under limits that list [`unbound`](Limits::unbound) calls, what `from`
    /// reaches within the same limits; `None` otherwise.
    pub reach: Option<Reach<'g>>,
    /// On a miss the symbol cap did not stop, the symbols that reach `to` within the depth bound through calls the
    /// confidence floor keeps, each once, as the search over callers took them; `None` otherwise.
    pub callers: Option<usize>,
}

/// What a walk over the callees of a call path's `from` found where no chain joins the ends.
///
/// It counts how far the walk got and lists the calls along it the graph could not follow, past which a chain the
/// graph does not hold can run.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Reach<'g> {
    /// The symbols `from` reaches through the calls the graph binds, each once, as [`Graph::callees`] walks them.
    pub symbols: usize,
    /// Whether the symbol cap stopped the walk, so `from` reaches more than [`symbols`](Self::symbols).
    pub truncated: bool,
    /// The calls of the symbols the walk expanded that the graph could not follow: those [`Walk::unresolved`] counts,
    /// and those bound to a method an interface declares with no call of its own, of whose name the graph holds no
    /// method outside an interface, so what runs is code the graph does not hold.
    pub unresolved: usize,
    /// The first of the calls that bound no definition, as [`Walk::unbound`] lists them.
    pub unbound: Vec<Unbound<'g>>,
    /// The first of the calls bound to such an interface method, in the same order; with
    /// [`unbound`](Self::unbound), at most the limits' [`unbound`](Limits::unbound).
    pub undispatched: Vec<Undispatched<'g>>,
}

/// A call bound to a method an interface declares that no method the graph holds may implement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Undispatched<'g> {
    /// The definition whose body makes the call.
    pub caller: Definition<'g>,
    /// The one-based line of the call.
    pub line: u32,
    /// The interface's method the call binds.
    pub method: Definition<'g>,
}

/// Whether a call names the member that runs, and the type its receiver names, as [`Edge`] holds them.
type Receiver = (bool, Option<Declared>);

/// The strongest edge of each callable, caller and receiver.
type CallerEdges = HashMap<(SymbolAt, SymbolAt, Receiver), Edge, FixedState>;

/// What a use uses, the symbol that holds it, its line and its access.
type UseSite = (SymbolAt, SymbolAt, u32, Access);

/// What a call reaches a member through where it does not bind that member itself.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Through {
    /// The member the call binds.
    Member(SymbolAt),
    /// The type outside the graph the call is made on a value of, as [`Cascade::outside_type`] spells it.
    Outside(Str),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Edge {
    pub(crate) far: SymbolAt,
    pub(crate) confidence: u8,
    pub(crate) line: u32,
    pub(crate) through: Option<Through>,
    pub(crate) names_the_member: bool,
    pub(crate) declared: Option<Declared>,
    pub(crate) in_closure: bool,
    /// The parts of `far`'s code a walk that takes the edge goes on through: over callees those the call runs, over
    /// callers those that make it.
    pub(crate) parts: Parts,
}

impl Edge {
    const fn new(far: SymbolAt, confidence: u8, line: u32) -> Self {
        Self {
            far,
            confidence,
            line,
            through: None,
            names_the_member: false,
            declared: None,
            in_closure: false,
            parts: Parts::REST,
        }
    }

    const fn of_call(far: SymbolAt, confidence: u8, call: &Call) -> Self {
        Self {
            in_closure: call.in_closure,
            ..Self::new(far, confidence, call.line)
        }
    }

    const fn of_use(far: SymbolAt, confidence: u8, stored: StoredUse) -> Self {
        Self {
            in_closure: stored.is_in_closure(),
            parts: Parts::of(stored.accessor()),
            ..Self::new(far, confidence, stored.line())
        }
    }

    /// What the receiver says of the method that runs in the callee's place.
    const fn receiver(&self) -> Receiver {
        (self.names_the_member, self.declared)
    }

    const fn rank(&self) -> (u8, bool, Reverse<u32>) {
        (self.confidence, !self.in_closure, Reverse(self.line))
    }

    /// Merges `other`, of the same symbols, into this edge, which keeps the receiver of the stronger of the two.
    fn merge(&mut self, other: Self) {
        let in_closure = self.in_closure && other.in_closure;
        let parts = self.parts.with(other.parts);
        if other.rank() > self.rank() {
            *self = other;
        }
        self.in_closure = in_closure;
        self.parts = parts;
    }

    pub(crate) fn reached(self, graph: &Graph, depth: u32) -> Reached<'_> {
        let (through, through_outside) = match self.through {
            Some(Through::Member(member)) => (Some(graph.definition_at(member)), None),
            Some(Through::Outside(outside)) => (None, Some(graph.strings.resolve(outside))),
            None => (None, None),
        };
        Reached {
            symbol: graph.definition_at(self.far),
            depth,
            confidence: self.confidence,
            line: self.line,
            through,
            through_outside,
            in_closure: self.in_closure,
        }
    }
}

#[derive(Default)]
pub(crate) struct LeftOut {
    pub(crate) truncated: bool,
    pub(crate) turned_away: usize,
    pub(crate) whole_depth: u32,
    pub(crate) unexpanded: usize,
    pub(crate) below_confidence: usize,
    pub(crate) self_call: Option<Edge>,
}

/// The accessors of a property a member is, as [`kartta_lang::Conventions::accessor_words`] or
/// [`kartta_lang::Conventions::accessor_decorators`] names them: a TypeScript accessor is one, a C# or Kotlin property
/// each of its own that has a body.
#[derive(Debug, Clone, Copy, Default)]
struct Accessors {
    getter: bool,
    setter: bool,
    /// Whether a decorator makes them, so a use on the class runs none.
    decorated: bool,
}

impl Accessors {
    const fn any(self) -> bool {
        self.getter || self.setter
    }

    /// The parts of the property's code a use of `access` runs.
    const fn run_by(self, access: Access) -> Parts {
        let getter = if access.reads() && self.getter {
            Parts::of(Some(Accessor::Getter))
        } else {
            Parts::NONE
        };
        if access.writes() && self.setter {
            getter.with(Parts::of(Some(Accessor::Setter)))
        } else {
            getter
        }
    }

    /// These accessors without those `parts` does not hold.
    const fn within(self, parts: Parts) -> Self {
        Self {
            getter: self.getter && parts.meets(Parts::of(Some(Accessor::Getter))),
            setter: self.setter && parts.meets(Parts::of(Some(Accessor::Setter))),
            ..self
        }
    }

    const fn has(self, accessor: Accessor) -> bool {
        match accessor {
            Accessor::Getter => self.getter,
            Accessor::Setter => self.setter,
        }
    }
}

/// Which accessors `head` declares the `name` it declares as, by the words `(getter, setters)`: the one a word right
/// before the name writes, `get` in `static get size()`, or, after the name, each word of its list of accessors
/// written bare, where one without a body writes its `;` right after the word, `get` in `Size { get {…} set; }`, and
/// the getter for an arrow right after the name, `Size => …`.
fn accessors_in(head: &str, name: &str, (getter, setters): (&str, &[&str])) -> Accessors {
    let mut found = Accessors::default();
    for (at, _) in head.match_indices(name) {
        if let Some(before) = head[..at].strip_suffix(char::is_whitespace)
            && let Some(word) = before.trim_end().rsplit(char::is_whitespace).next()
        {
            found.getter = word == getter;
            found.setter = setters.contains(&word);
            if found.any() {
                return found;
            }
        }
        let after = head[at + name.len()..].trim_start();
        if after.starts_with("=>") {
            found.getter = true;
            return found;
        }
        if after.starts_with('{') {
            for word in after.split_whitespace() {
                found.getter |= word == getter;
                found.setter |= setters.contains(&word);
            }
            return found;
        }
    }
    found
}

/// Which accessors `head` writes with a body after its declaration's type, by the openings `(getter, setters)` of their
/// heads: `get(` and `set(` find both in `size: Int get() = … private set(value) {…}`. Each body is cut to a `…`, and
/// an accessor with none writes no `…`.
fn accessors_opened(head: &str, (getter, setters): (&str, &[&str])) -> Accessors {
    let mut found = Accessors::default();
    let with_bodies = (head.split_inclusive('…'))
        .filter_map(|part| (part.strip_suffix("{…")).or_else(|| part.strip_suffix("= …")));
    let sets = |word: &str| setters.iter().any(|&setter| word.starts_with(setter));
    for accessor in with_bodies {
        let opening =
            (accessor.split_whitespace().rev()).find(|word| word.starts_with(getter) || sets(word));
        if let Some(word) = opening {
            found.getter |= word.starts_with(getter);
            found.setter |= sets(word);
        }
    }
    found
}

/// Which accessor the decorator `head` opens with makes the method it heads, by the last name of the decorator's chain:
/// one of `getters`, `property` in `@property def size(self)`, or the `setter`; none for a head that opens with no
/// decorator.
fn accessor_decorated(head: &str, (getters, setter): (&[&str], &str)) -> Accessors {
    let written = (head.strip_prefix('@'))
        .and_then(|decorated| decorated.split_whitespace().next()?.rsplit('.').next());
    Accessors {
        getter: written.is_some_and(|last| getters.contains(&last)),
        setter: written == Some(setter),
        decorated: true,
    }
}

/// How many of `uses` are bound at `floor` or above, and how many of those below [`confidence::SAME_FILE`], which
/// makes them loose.
fn counted<'u>(uses: impl Iterator<Item = &'u (Edge, Access)>, floor: u8) -> (usize, usize) {
    uses.map(|(edge, _)| edge.confidence)
        .filter(|&confidence| confidence >= floor)
        .fold((0, 0), |(all, loose), confidence| {
            (
                all + 1,
                loose + usize::from(confidence < confidence::SAME_FILE),
            )
        })
}

fn keep_stronger<K: Eq + Hash>(strongest: &mut HashMap<K, Edge, FixedState>, key: K, edge: Edge) {
    strongest
        .entry(key)
        .and_modify(|held| held.merge(edge))
        .or_insert(edge);
}

/// Merges the edges of one symbol into one, in `edges` sorted as [`Calls::sort`] sorts them.
fn merge_receivers(edges: &mut Vec<Edge>) {
    edges.dedup_by(|edge, held| {
        let is_one = edge.far == held.far;
        if is_one {
            held.merge(*edge);
        }
        is_one
    });
}

impl Graph {
    /// The callers of the symbol `name` selects, transitively within `limits`, or `None` when it selects none.
    ///
    /// A name selects as [`Graph::definitions`] does, and one symbol among them, a callable before any symbol that is
    /// not one: by default the symbol whose qualified name it is, else, among the definitions of a bare name, the one
    /// with the most callers, else the one callable a qualified name ends with at a separator; a selector whose
    /// [`Selector::ranks_namesakes_together`] is set takes the first two as one tier, the first on a tie. Where several
    /// share the qualified name, as free functions of one name do, the one with the most callers is selected, the first
    /// in path order on a tie. A declaration and the definition it links to are one callable, and a call of either is a
    /// call of that definition.
    ///
    /// A selector's path prefix keeps only the symbols in the files under it, and its line only those that start on
    /// it, before any of these rules: the prefix reaches one of several copies that share a qualified name, and the
    /// line one of several symbols of the name in one file.
    ///
    /// A caller that is a property holding its accessors is reached in the accessor that makes the call, and the walk
    /// goes on to the uses that run that accessor; the property's initializer runs for none of them.
    ///
    /// Calls are resolved when this asks, from the call sites the graph keeps: the cost grows with the call sites of
    /// each name the walk reaches. The walk also lists the files whose top level names a symbol it expands and sees it,
    /// which the confidence floor bounds as it bounds a call.
    #[must_use]
    pub fn callers<'s>(&self, name: impl Into<Selector<'s>>, limits: Limits) -> Option<Walk<'_>> {
        self.callers_in(&mut Calls::new(self), name.into(), limits)
    }

    /// [`Graph::callers`], through `calls` and what its earlier queries resolved.
    fn callers_in<'g>(
        &'g self,
        calls: &mut Calls<'g>,
        selector: Selector<'_>,
        limits: Limits,
    ) -> Option<Walk<'g>> {
        calls.wanted = Wanted::Callables;
        calls.lists_ambiguous = calls.shared || limits.ambiguous > 0;
        let root = calls.select(selector, Calls::caller_count)?;
        calls.resolve_callers(self.sym(root).name);
        calls.lists_ambiguous = calls.shared;
        calls.expanded = Some(Vec::new());
        let mut walk = calls.walk(WalkState::new(root, limits), Calls::callers_of);
        let expanded = calls.expanded.take().unwrap_or_default();
        (walk.value_reads, _) = calls.value_reads(root, limits.min_confidence);
        walk.accessor = self.accessor(root).any();
        let listed = (expanded.into_iter())
            .filter(|&(at, _)| calls.cascade.is_call_target(self.sym(at)))
            .flat_map(|(at, depth)| {
                (calls.file_scope_callers(at))
                    .map(move |(file, confidence, line)| (file, confidence, depth + 1, line))
            });
        let below_confidence;
        (walk.file_scope, below_confidence) = self.file_scope(listed, limits.min_confidence);
        walk.below_confidence += below_confidence;
        let ambiguous = calls.ambiguous(root, false, SiteQuery::new(limits.ambiguous));
        walk.ambiguous = ambiguous.total;
        walk.not_included = ambiguous.not_included;
        walk.ambiguous_other_arity = ambiguous.other_arity;
        walk.ambiguous_sites = ambiguous.sites;
        (walk.passed_over, walk.candidates) =
            calls.passed_over(selector, root, Calls::caller_count);
        Some(walk)
    }

    /// The callees of the symbol `name` selects, transitively within `limits`, or `None` when it selects none; a name
    /// selects as [`Graph::callers`] describes. A call that binds a method goes on to the methods that reach it through
    /// that method, as [`Graph::callers`] reads them from the other end, each marked with it in
    /// [`Reached::through`], unless the call names the member that runs, as `parent::f()` and `Base::f()` do. A call
    /// whose receiver names a class below the method's goes on only to the methods of that class and the classes below.
    /// Where [`Implements::ClassOrInterface`](kartta_lang::Implements::ClassOrInterface) reads a property as standing
    /// for a parent's, a use that binds the parent's goes on in the same way to each whose accessor its access runs.
    /// From a property that is one symbol with its accessors, the walk goes on to what the accessor its use runs calls;
    /// from one `name` selects, to all its declaration calls. Where the symbol cap would stop the walk, it keeps room
    /// for the symbols the root reaches within `limits` through the callees calls bind alone, and the methods reached
    /// through a parent take what room they leave.
    #[must_use]
    pub fn callees<'s>(&self, name: impl Into<Selector<'s>>, limits: Limits) -> Option<Walk<'_>> {
        let selector = name.into();
        let mut calls = Calls::new(self);
        let root = calls.select(selector, Calls::caller_count)?;
        let mut walk = calls.walk(WalkState::new(root, limits), Calls::walked_callees);
        if walk.truncated {
            drop(walk);
            let bound = calls.bound_reach(root, limits);
            let state = WalkState::new(root, limits).keeping(bound);
            walk = calls.walk(state, Calls::walked_callees);
        }
        (walk.passed_over, walk.candidates) =
            calls.passed_over(selector, root, Calls::caller_count);
        Some(walk)
    }

    /// Whether `name` selects a symbol as [`Graph::callers`] selects one, and so as [`Graph::callees`] and each end of
    /// [`Graph::call_path`] do. It ranks none of the symbols a name selects among and resolves no call: those decide
    /// which symbol a name selects, not whether it selects one.
    #[must_use]
    pub fn selects_as_callers<'s>(&self, name: impl Into<Selector<'s>>) -> bool {
        Calls::new(self).selectable(name.into()).is_some()
    }

    /// The sites that call or use the symbol `name` selects that `query` keeps, or `None` when it selects none. A name
    /// selects among every symbol a use can name, a value and a field included where calls target neither, in the
    /// tiers [`Graph::callers`] describes, and of several in one tier the one with the most sites; a path prefix and a
    /// line narrow them as [`Graph::callers`] describes.
    ///
    /// The uses are those the language records. A member taken on a value binds through the type the language spells
    /// for the value, or of the owner its path names. A path neither reaches binds nothing but in five cases: an empty
    /// path; a Go path the graph cannot follow at all, not even to an imported or undeclared type; a C++ path to a type
    /// the graph holds that declares no such member, nor does a base; a C++ path of fields, or an HLSL or DSHL one of a
    /// single bare name, whose last class the graph cannot reach or gives the use no member; and a C++ or HLSL path to
    /// an element whose class the graph does not hold or gives the use no member. Those bind, where the language allows
    /// it, the one field of the name in the use's own file, and where the language says so, in the files it includes or
    /// reaches. A member of `this` or `self` binds the member of the class around the use or of a base the graph finds,
    /// and where a bare name in a member reads the class first, the field of the own class or of the one base that
    /// lookup finds. A use that binds a property's accessor, as [`kartta_lang::Conventions::accessor_words`] or
    /// [`kartta_lang::Conventions::accessor_decorators`] names them, is a site of each accessor of the property its
    /// access runs, the getter for a read, the setter for a write and both for an update, and of the member it binds
    /// where its access runs none. Every site of the name is resolved before the query's limit applies, so the limit
    /// bounds the answer, not the work, and `total` counts them all. The answer also lists the files whose top level
    /// names the symbol and sees it, which the confidence floor bounds as it bounds a site.
    #[must_use]
    pub fn references<'s>(
        &self,
        name: impl Into<Selector<'s>>,
        query: SiteQuery,
    ) -> Option<References<'_>> {
        self.references_in(&mut Calls::new(self), name.into(), query)
    }

    /// [`Graph::references`], through `calls` and what its earlier queries resolved.
    fn references_in<'g>(
        &'g self,
        calls: &mut Calls<'g>,
        selector: Selector<'_>,
        query: SiteQuery,
    ) -> Option<References<'g>> {
        calls.wanted = Wanted::Referents;
        calls.lists_ambiguous = calls.shared || query.limit > 0;
        let root = calls.select(selector, Calls::site_count)?;

        let named = self.sym(root).name;
        calls.resolve_callers(named);
        calls.resolve_uses(named);
        calls.lists_ambiguous = calls.shared;
        let mut sites: Vec<(Edge, Option<Access>)> = (calls.resolved_callers(root).iter())
            .map(|&edge| (edge, None))
            .chain(
                listed(&calls.uses, &root)
                    .iter()
                    .map(|&(edge, access)| (edge, Some(access))),
            )
            .collect();
        let mut below_confidence = 0;
        let mut counts = SiteCounts::default();
        sites.retain(|&(edge, access)| {
            let kept = query.keeps(access);
            if edge.confidence < query.min_confidence {
                below_confidence += usize::from(kept);
                return false;
            }
            counts.add(access);
            kept
        });
        let total = sites.len();
        let by_file_and_line = |&(edge, access): &(Edge, Option<Access>)| {
            (
                self.path_rank(edge.far.file),
                edge.line,
                access,
                edge.far.index,
            )
        };
        keep_first(&mut sites, query.limit, |left, right| {
            by_file_and_line(left).cmp(&by_file_and_line(right))
        });
        sites.sort_unstable_by_key(by_file_and_line);
        let member = self.sym(root).owner.is_some();
        let (file_scope, files_below_confidence) =
            self.file_scope_of(calls, root, query.min_confidence);
        let (passed_over, candidates) = calls.passed_over(selector, root, Calls::site_count);
        let ambiguous = calls.ambiguous(root, member, query);
        Some(References {
            symbol: self.definition_at(root),
            passed_over,
            candidates,
            total,
            sites: sites
                .into_iter()
                .map(|(edge, access)| Reference {
                    site_of: self.definition_at(edge.far),
                    line: edge.line,
                    confidence: edge.confidence,
                    call: access.is_none(),
                    in_closure: edge.in_closure,
                    access: access.unwrap_or(Access::Read),
                })
                .collect(),
            below_confidence: below_confidence + files_below_confidence,
            counts,
            file_scope,
            ambiguous: ambiguous.total,
            not_included: ambiguous.not_included,
            ambiguous_other_arity: ambiguous.other_arity,
            ambiguous_sites: ambiguous.sites,
            local_value: self.is_local_value(root),
        })
    }

    fn is_local_value(&self, at: SymbolAt) -> bool {
        let kind = self.sym(at).kind;
        (kind.is_type()
            || matches!(
                kind,
                SymbolKind::Variable | SymbolKind::Constant | SymbolKind::Function
            ))
            && self.file(at.file).holder(at.index).is_some()
    }

    /// The shortest chain of calls from the symbol `from` selects to the one `to` selects, within `limits`, or `None`
    /// when either selects none; each name selects as [`Graph::callers`] describes. Its hops are those a walk over
    /// callers takes, so past a property that holds its accessors it goes on through the accessor the use runs. A chain
    /// the graph does not hold is no proof that the code holds none: calls are resolved by name and miss dynamic
    /// dispatch.
    #[must_use]
    pub fn call_path<'s>(
        &self,
        from: impl Into<Selector<'s>>,
        to: impl Into<Selector<'s>>,
        limits: Limits,
    ) -> Option<CallPath<'_>> {
        let (from, to) = (from.into(), to.into());
        let mut calls = Calls::new(self);
        let start = calls.select(from, Calls::caller_count)?;
        let target = calls.select(to, Calls::caller_count)?;
        let mut path = calls.path(start, target, limits);
        let (from_count, from_candidates) = calls.passed_over(from, start, Calls::caller_count);
        let (to_count, to_candidates) = calls.passed_over(to, target, Calls::caller_count);
        path.passed_over = (from_count, to_count);
        path.candidates = (from_candidates, to_candidates);
        Some(path)
    }

    /// The files whose top level calls or uses the name of the symbol at `root` and sees it, at `min_confidence` or
    /// above, in path order, as [`References::file_scope`] lists them, and how many the floor left out. For a member
    /// each file the name reaches through how the file sees it is a guess, at
    /// [`FIRST_PARTY`](confidence::FIRST_PARTY): the stored name keeps no receiver.
    pub(crate) fn file_scope_of(
        &self,
        calls: &Calls<'_>,
        root: SymbolAt,
        min_confidence: u8,
    ) -> (Vec<FileScope<'_>>, usize) {
        let member = self.sym(root).owner.is_some();
        let listed = calls
            .file_scope_callers(root)
            .map(|(file, confidence, line)| {
                if member && confidence <= confidence::SAME_FILE {
                    (file, confidence::FIRST_PARTY, 1, line)
                } else {
                    (file, confidence, 1, line)
                }
            });
        self.file_scope(listed, min_confidence)
    }

    /// The files of `listed`, which comes nearest first, each with its confidence, depth and line, the first time it
    /// passes `min_confidence` alone, nearest first, then in path order; and how many times one under the floor was
    /// left out before it was listed.
    fn file_scope(
        &self,
        listed: impl Iterator<Item = (u32, u8, u32, u32)>,
        min_confidence: u8,
    ) -> (Vec<FileScope<'_>>, usize) {
        let mut files: Vec<(u32, u8, u32, u32)> = Vec::new();
        let mut seen: HashSet<u32, FixedState> = HashSet::default();
        let mut below_confidence = 0;
        for (file, confidence, depth, line) in listed {
            if seen.contains(&file) {
                continue;
            }
            if confidence < min_confidence {
                below_confidence += 1;
                continue;
            }
            seen.insert(file);
            files.push((file, confidence, depth, line));
        }
        files.sort_unstable_by_key(|&(file, _, depth, _)| (depth, self.path_rank(file)));
        let files = files
            .into_iter()
            .map(|(file, confidence, depth, line)| FileScope {
                file: self.strings.resolve(self.file(file).path),
                confidence,
                depth,
                line,
            })
            .collect();
        (files, below_confidence)
    }

    /// Queries of this graph that resolve each name once between them, as [`Queries`] describes.
    #[must_use]
    pub fn queries(&self) -> Queries<'_> {
        let mut calls = Calls::new(self);
        calls.shared = true;
        Queries { calls }
    }

    // constraint: a class's `get` and `set` of one name make one property (ecma262 spec.html:24581-24609), which
    // TypeScript binds as one symbol (binder.ts:2988, :2990)
    /// The `wanted` accessor of the property the accessor at `at` belongs to: `at` itself, or the accessor of its name
    /// that its owner declares beside it in its file.
    pub(crate) fn accessor_of(&self, at: SymbolAt, wanted: Accessor) -> Option<SymbolAt> {
        let symbol = self.sym(at);
        let beside = self.in_file(self.named(symbol.name), at.file);
        std::iter::once(at)
            .chain(beside.iter().copied())
            .find(|&other| {
                self.sym(other).owner == symbol.owner && self.accessor(other).has(wanted)
            })
    }

    /// Which accessors the symbol at `at` is, by the words its signature writes right before its name or for the
    /// accessors with a body after its name, as [`kartta_lang::Conventions::accessor_words`] names them, or
    /// by the decorator it opens with, as [`kartta_lang::Conventions::accessor_decorators`] does; none for any other
    /// symbol.
    fn accessor(&self, at: SymbolAt) -> Accessors {
        let symbol = self.sym(at);
        let (conventions, strings) = (&self.conventions, &self.strings);
        let Some(head) = symbol.signature else {
            return Accessors::default();
        };
        let by_words = (conventions.accessor_words).map(|words| {
            if words.0.ends_with('(') {
                accessors_opened(strings.resolve(head), words)
            } else {
                accessors_in(strings.resolve(head), strings.resolve(symbol.name), words)
            }
        });
        let by_decorator = (conventions.accessor_decorators)
            .map(|decorators| accessor_decorated(strings.resolve(head), decorators));
        (by_words.filter(|found| found.any()))
            .or(by_decorator)
            .unwrap_or_default()
    }
}

/// Queries of one graph that resolve each name once between them.
///
/// A query reads the calls and uses of a name that an earlier one resolved, where [`Graph::references`] and
/// [`Graph::callers`] each resolve every name they reach afresh, and answers what the [`Graph`] method of its name
/// answers. What they resolved is held until this drops, so it serves the queries one answer asks of one name, not a
/// session's.
pub struct Queries<'g> {
    calls: Calls<'g>,
}

impl fmt::Debug for Queries<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Queries").finish_non_exhaustive()
    }
}

impl<'g> Queries<'g> {
    /// What [`Graph::references`] answers for `name` and `query`.
    #[must_use]
    pub fn references<'s>(
        &mut self,
        name: impl Into<Selector<'s>>,
        query: SiteQuery,
    ) -> Option<References<'g>> {
        let graph = self.calls.graph;
        graph.references_in(&mut self.calls, name.into(), query)
    }

    /// What [`Graph::callers`] answers for `name` and `limits`.
    #[must_use]
    pub fn callers<'s>(
        &mut self,
        name: impl Into<Selector<'s>>,
        limits: Limits,
    ) -> Option<Walk<'g>> {
        let graph = self.calls.graph;
        graph.callers_in(&mut self.calls, name.into(), limits)
    }
}

type Rank<'g> = fn(&mut Calls<'g>, SymbolAt) -> usize;

/// The edges a walk takes from a symbol whose code it reached in some parts.
pub(crate) type EdgesOf<'g> = for<'c> fn(&'c mut Calls<'g>, SymbolAt, Parts) -> Cow<'c, [Edge]>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wanted {
    Callables,
    Referents,
}

/// What a selector selects before any ranking: the symbols to rank, at least one, or the one callable they all are.
enum Selectable {
    Among(Vec<SymbolAt>),
    One(SymbolAt),
}

pub(crate) struct Calls<'g> {
    graph: &'g Graph,
    pub(crate) cascade: Cascade<'g>,
    wanted: Wanted,
    unresolved: usize,
    unbound_limit: usize,
    unbound: Vec<Unbound<'g>>,
    lists_undispatched: bool,
    undispatched: Vec<Undispatched<'g>>,
    implementations: HashMap<SymbolAt, Vec<(SymbolAt, Dispatching)>, FixedState>,
    callers: HashMap<SymbolAt, Vec<Edge>, FixedState>,
    /// The callers of each callable that one of them calls on several receivers, one edge for each receiver, which
    /// `callers` and `accessor_callers` merge into one for each caller.
    callers_by_receiver: HashMap<SymbolAt, Vec<Edge>, FixedState>,
    /// The calls of each name that bind nothing and are made on a value of a type outside the graph, each through it.
    outside_callers: HashMap<Str, Vec<Edge>, FixedState>,
    /// Where the resolutions are [`shared`](Self::shared), the callers of each accessor whose property's uses call it,
    /// those uses' calls with the ones in `callers`: a query that wants callables reads them in place of `callers`, and
    /// one that wants referents counts the uses alone.
    accessor_callers: HashMap<SymbolAt, Vec<Edge>, FixedState>,
    called_names: HashSet<Str, FixedState>,
    uncertain: HashMap<Str, Uncertain, FixedState>,
    uses: HashMap<SymbolAt, Vec<(Edge, Access)>, FixedState>,
    /// The uses of each property, each with its receiver, which `uses` merges where one line holds several.
    property_uses: HashMap<SymbolAt, Vec<(Edge, Access)>, FixedState>,
    /// The uses that run each accessor, as [`Calls::runs`] picks it, once `resolve_uses` read the accessor's name, each
    /// with the part of the accessor's property it runs.
    accessor_runs: HashMap<SymbolAt, Vec<(Edge, Parts)>, FixedState>,
    used_names: HashSet<Str, FixedState>,
    ambiguous: HashMap<Str, usize, FixedState>,
    ambiguous_members: HashSet<Str, FixedState>,
    /// Whether a name resolved now keeps each of its calls and uses that bound none as ambiguous in
    /// `ambiguous_sites`: a query that lists them sets it while it resolves the name of its symbol alone.
    lists_ambiguous: bool,
    /// Whether the resolutions serve every later query, as [`Queries`] needs: each name resolved keeps its ambiguous
    /// calls and uses, since a name one query resolved for a walk can be the symbol's name of a later query that lists
    /// them, and its accessors' callers apart in `accessor_callers`, since a later query can want what this one does
    /// not.
    shared: bool,
    ambiguous_sites: HashMap<Str, Vec<AmbiguousAt>, FixedState>,
    /// The symbols a walk expanded, each with its depth, in the order it expanded them, while a walk over callers keeps
    /// them to list the files whose top level names them.
    expanded: Option<Vec<(SymbolAt, u32)>>,
    unbound_use_files: HashMap<Str, Vec<u32>, FixedState>,
    field_callers: HashMap<SymbolAt, Vec<Edge>, FixedState>,
    assigned_names: HashSet<Str, FixedState>,
    held_fields: HashMap<SymbolAt, Vec<Assigned>, FixedState>,
    held_names: HashSet<Str, FixedState>,
    held_values: HashMap<SymbolAt, Vec<Assigned>, FixedState>,
    constructed: Derived<SymbolAt, Rc<[Vec<SymbolAt>]>>,
    types: Types<'g>,
}

// constraint: the calls of one name that bind no definition, bind one only by proximity or a fallback, or bind their
// own caller through a value, by how they are written: whether one is bare, and the files that make one through a
// receiver, sorted and once each, with how many of each way bound none as ambiguous, and how many of those that count
// their arguments pass each count; whether a member of the name exists is found once, when a free definition first asks
#[derive(Debug, Default)]
struct Uncertain {
    bare: bool,
    through_a_receiver_in: Vec<u32>,
    ambiguous_bare: usize,
    ambiguous_through_a_receiver: usize,
    ambiguous_counted: Vec<(bool, u8, usize)>,
    ambiguous_by_owner: Vec<Call>,
    has_members: Option<bool>,
}

/// The calls and uses [`Walk::ambiguous`] or [`References::ambiguous`] counts, and the first of them.
struct AmbiguousSites<'g> {
    total: usize,
    not_included: usize,
    other_arity: usize,
    sites: Vec<Ambiguous<'g>>,
}

/// A call or a use the cascade left ambiguous: the symbol that holds it, its line, and how it is made.
#[derive(Debug, Clone, Copy)]
struct AmbiguousAt {
    holder: SymbolAt,
    line: u32,
    made: Made,
    arguments: u8,
    /// Where [`Uncertain::ambiguous_by_owner`] holds the call.
    by_owner: Option<usize>,
}

/// The calls of a symbol's name that may call it, those of them that miss as [`Miss::NotIncluded`], and those that pass
/// a count of arguments it does not take.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct AmbiguousCalls {
    pub(crate) total: usize,
    pub(crate) not_included: usize,
    pub(crate) other_arity: usize,
}

/// How a call or a use of a name is made: a call bare or through a receiver, or a use that touches the name so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Made {
    Bare,
    ThroughAReceiver,
    Use(Access),
}

impl Made {
    const fn of(call: &Call) -> Self {
        if call.receiver.is_none() {
            Self::Bare
        } else {
            Self::ThroughAReceiver
        }
    }
}

impl Uncertain {
    /// Adds `call` and gives its place in `ambiguous_by_owner` where it has one.
    fn add(&mut self, cascade: &Cascade<'_>, call: &Call, missed: Option<Miss>) -> Option<usize> {
        let by_owner = (call.receiver_type == ReceiverType::Several
            || is_a_member_call_not_included(call, missed)
            || missed == Some(Miss::Ambiguous)
                && cascade.is_on_an_outside_type(call)
                && cascade.may_run_an_extension_of_an_outside_type(call))
        .then(|| {
            self.ambiguous_by_owner.push(*call);
            self.ambiguous_by_owner.len() - 1
        });
        let ambiguous = usize::from(missed == Some(Miss::Ambiguous) && by_owner.is_none());
        if ambiguous > 0 && call.arguments != 0 {
            let way = (call.receiver.is_some(), call.arguments);
            match (self.ambiguous_counted.iter_mut())
                .find(|(made, arguments, _)| (*made, *arguments) == way)
            {
                Some((_, _, calls)) => *calls += 1,
                None => self.ambiguous_counted.push((way.0, way.1, 1)),
            }
        }
        if call.receiver.is_none() {
            self.bare = true;
            self.ambiguous_bare += ambiguous;
            return by_owner;
        }
        self.ambiguous_through_a_receiver += ambiguous;
        if self.through_a_receiver_in.last() != Some(&call.file) {
            self.through_a_receiver_in.push(call.file);
        }
        by_owner
    }

    fn has_members(&mut self, cascade: &Cascade<'_>, name: Str) -> bool {
        *self.has_members.get_or_insert_with(|| {
            cascade.named(name).iter().any(|&member| {
                let member = cascade.graph.sym(member);
                member.owner.is_some() && cascade.is_call_target(member)
            })
        })
    }
}

fn is_a_member_call_not_included(call: &Call, missed: Option<Miss>) -> bool {
    missed == Some(Miss::NotIncluded) && call.receiver.is_some()
}

impl<'g> Calls<'g> {
    pub(crate) fn canonical(&self, at: SymbolAt) -> SymbolAt {
        self.cascade.canonical(at)
    }

    pub(crate) const fn unresolved(&self) -> usize {
        self.unresolved
    }

    pub(crate) fn reached_by(&mut self, at: SymbolAt) -> impl Iterator<Item = (SymbolAt, u8)> + '_ {
        let name = self.graph.sym(at).name;
        self.resolve_callers(name);
        self.resolve_uses(name);
        let uses = listed(&self.uses, &at).iter().map(|&(edge, _)| edge);
        self.resolved_callers(at)
            .iter()
            .copied()
            .chain(uses)
            .map(|edge| (edge.far, edge.confidence))
    }

    // constraint: a call that binds no definition, binds one only by proximity or a fallback, or binds its own caller
    // through a value may reach any other definition the way it is written admits: a bare call any definition of the
    // name, and a call through a receiver a member, or a free definition its file sees or that no member of the name
    // could stand for, as a module's function, a function a table holds, or one the extractor could not place in its
    // class is called
    pub(crate) fn is_called_uncertainly(&mut self, at: SymbolAt) -> bool {
        let symbol = self.graph.sym(at);
        self.resolve_callers(symbol.name);
        let cascade = &self.cascade;
        let Some(uncertain) = self.uncertain.get_mut(&symbol.name) else {
            return false;
        };
        let files = &uncertain.through_a_receiver_in;
        if uncertain.bare || (symbol.owner.is_some() && !files.is_empty()) {
            return true;
        }
        if files.is_empty() {
            return false;
        }
        if files.iter().any(|&file| cascade.sees(file, at)) {
            return true;
        }
        !uncertain.has_members(cascade, symbol.name)
    }

    // constraint: a use that binds no definition, as one of a member on a value whose type the graph could not follow,
    // may be meant for a member of its name wherever that member is, and for a free value in a file that sees it; one
    // left ambiguous among members of every kind, as a method taken as a value on such a value is, for a member of any
    // kind wherever it is, and one left ambiguous among fields alone for a field alone
    pub(crate) fn is_used_uncertainly(&mut self, at: SymbolAt) -> bool {
        let symbol = self.graph.sym(at);
        self.resolve_uses(symbol.name);
        if symbol.owner.is_some() && self.ambiguous_members.contains(&symbol.name) {
            return true;
        }
        if !is_data_kind(symbol.kind) {
            return false;
        }
        let cascade = &self.cascade;
        self.unbound_use_files
            .get(&symbol.name)
            .is_some_and(|files| {
                symbol.owner.is_some() || files.iter().any(|&file| cascade.sees(file, at))
            })
    }

    // constraint: the cascade leaves a call ambiguous among the definitions its shape admits, and a call through a
    // receiver takes the member shape wherever a member of the name is a call target, a bare call a free shape; a
    // definition local to a body is a candidate of a call in that body alone, which binds it as a local call
    fn counted_ways(&mut self, at: SymbolAt) -> [bool; 2] {
        let symbol = self.graph.sym(at);
        if !self.cascade.is_call_target(symbol) || self.cascade.holder(at).is_some() {
            return [false, false];
        }
        self.resolve_callers(symbol.name);
        let cascade = &self.cascade;
        let Some(uncertain) = self.uncertain.get_mut(&symbol.name) else {
            return [false, false];
        };
        if symbol.owner.is_some() {
            return [false, true];
        }
        let through_a_receiver = uncertain.ambiguous_through_a_receiver > 0
            && !uncertain.has_members(cascade, symbol.name);
        [true, through_a_receiver]
    }

    /// The calls of `at`'s name that [`Walk`] counts for a walk from it.
    pub(crate) fn ambiguous_calls(&mut self, at: SymbolAt) -> AmbiguousCalls {
        let ways = self.counted_ways(at);
        self.calls_of_ways(at, ways)
    }

    /// The calls of `root`'s name left ambiguous that are made in the ways `[bare, through_a_receiver]` count.
    fn calls_of_ways(
        &self,
        root: SymbolAt,
        [bare, through_a_receiver]: [bool; 2],
    ) -> AmbiguousCalls {
        let Some(uncertain) = self.uncertain.get(&self.graph.sym(root).name) else {
            return AmbiguousCalls::default();
        };
        let counted = |made| if made { through_a_receiver } else { bare };
        let turned_away: usize = (uncertain.ambiguous_counted.iter())
            .filter(|&&(made, arguments, _)| {
                counted(made) && !self.cascade.may_take(root, made, arguments)
            })
            .map(|&(_, _, calls)| calls)
            .sum();
        let mut by_owner = AmbiguousCalls::default();
        for call in &uncertain.ambiguous_by_owner {
            if !(bare || through_a_receiver) || !self.may_run_by_owner(call, root) {
                continue;
            }
            if self.cascade.may_take(root, true, call.arguments) {
                by_owner.total += 1;
                by_owner.not_included += usize::from(
                    call.receiver_type != ReceiverType::Several
                        && !self.cascade.is_on_an_outside_type(call),
                );
            } else {
                by_owner.other_arity += 1;
            }
        }
        let made: usize = [
            (bare, uncertain.ambiguous_bare),
            (through_a_receiver, uncertain.ambiguous_through_a_receiver),
        ]
        .iter()
        .filter(|&&(counted, _)| counted)
        .map(|&(_, calls)| calls)
        .sum();
        AmbiguousCalls {
            total: made - turned_away + by_owner.total,
            other_arity: turned_away + by_owner.other_arity,
            ..by_owner
        }
    }

    /// Whether `call`, one [`Uncertain::ambiguous_by_owner`] holds, may run `root` by the owner of `root`, or by the
    /// type `root` extends.
    fn may_run_by_owner(&self, call: &Call, root: SymbolAt) -> bool {
        if call.receiver_type == ReceiverType::Several {
            self.cascade.is_owned_in(*call, root)
        } else if self.cascade.is_on_an_outside_type(call) {
            self.cascade.may_extend_an_outside_type(call, root)
        } else {
            self.cascade.may_run_unincluded(call, root)
        }
    }

    /// How many calls of `root`'s name [`ambiguous_calls`](Self::ambiguous_calls) counts, with `uses` the uses of its
    /// name left ambiguous too, and the first of them `query` keeps in the order [`Ambiguous`] gives, of those its
    /// name kept while [`lists_ambiguous`](Self::lists_ambiguous) was set.
    fn ambiguous(&mut self, root: SymbolAt, uses: bool, query: SiteQuery) -> AmbiguousSites<'g> {
        let name = self.graph.sym(root).name;
        let ambiguous_uses = if uses {
            self.ambiguous.get(&name).copied().unwrap_or(0)
        } else {
            0
        };
        let ways = self.counted_ways(root);
        let calls = self.calls_of_ways(root, ways);
        let total = calls.total + ambiguous_uses;
        if query.limit == 0 || total == 0 {
            return AmbiguousSites {
                total,
                not_included: calls.not_included,
                other_arity: calls.other_arity,
                sites: Vec::new(),
            };
        }
        let [bare, through_a_receiver] = ways;
        let cascade = &self.cascade;
        let by_owner =
            (self.uncertain.get(&name)).map_or(&[][..], |uncertain| &uncertain.ambiguous_by_owner);
        let kept = |site: &AmbiguousAt| match site.made {
            Made::Bare => {
                bare && query.keeps(None) && cascade.may_take(root, false, site.arguments)
            }
            Made::ThroughAReceiver => {
                (site.by_owner).map_or(through_a_receiver, |at| {
                    (bare || through_a_receiver) && self.may_run_by_owner(&by_owner[at], root)
                }) && query.keeps(None)
                    && cascade.may_take(root, true, site.arguments)
            }
            Made::Use(access) => uses && query.keeps(Some(access)),
        };
        let mut seen: Vec<(Option<u8>, AmbiguousAt)> = (self.ambiguous_sites.get(&name))
            .into_iter()
            .flatten()
            .filter(|site| kept(site))
            .map(|&site| (self.cascade.seen_from(site.holder.file, root), site))
            .collect();
        let graph = self.graph;
        let order = |&(seen, site): &(Option<u8>, AmbiguousAt)| {
            let at = site.holder;
            (
                Reverse(seen),
                graph.path_rank(at.file),
                site.line,
                at.index,
                site.made,
            )
        };
        keep_first(&mut seen, query.limit, |left, right| {
            order(left).cmp(&order(right))
        });
        seen.sort_unstable_by_key(order);
        let sites = seen
            .into_iter()
            .map(|(_, site)| {
                let access = match site.made {
                    Made::Use(access) => Some(access),
                    Made::Bare | Made::ThroughAReceiver => None,
                };
                Ambiguous {
                    site_of: graph.definition_at(site.holder),
                    line: site.line,
                    call: access.is_none(),
                    access: access.unwrap_or(Access::Read),
                }
            })
            .collect();
        AmbiguousSites {
            total,
            not_included: calls.not_included,
            other_arity: calls.other_arity,
            sites,
        }
    }

    pub(crate) fn new(graph: &'g Graph) -> Self {
        Self {
            graph,
            cascade: Cascade::new(graph),
            wanted: Wanted::Callables,
            unresolved: 0,
            unbound_limit: 0,
            unbound: Vec::new(),
            lists_undispatched: false,
            undispatched: Vec::new(),
            implementations: HashMap::default(),
            callers: HashMap::default(),
            callers_by_receiver: HashMap::default(),
            outside_callers: HashMap::default(),
            accessor_callers: HashMap::default(),
            called_names: HashSet::default(),
            uncertain: HashMap::default(),
            uses: HashMap::default(),
            property_uses: HashMap::default(),
            accessor_runs: HashMap::default(),
            used_names: HashSet::default(),
            ambiguous: HashMap::default(),
            ambiguous_members: HashSet::default(),
            lists_ambiguous: false,
            shared: false,
            expanded: None,
            ambiguous_sites: HashMap::default(),
            unbound_use_files: HashMap::default(),
            field_callers: HashMap::default(),
            assigned_names: HashSet::default(),
            held_fields: HashMap::default(),
            held_names: HashSet::default(),
            held_values: HashMap::default(),
            constructed: RefCell::default(),
            types: Types::new(graph),
        }
    }

    fn select(&mut self, selector: Selector<'_>, rank: Rank<'g>) -> Option<SymbolAt> {
        match self.selectable(selector)? {
            Selectable::Among(candidates) => self.ranked_first(&candidates, rank),
            Selectable::One(at) => Some(at),
        }
    }

    fn selectable(&self, selector: Selector<'_>) -> Option<Selectable> {
        let within = |at: &SymbolAt| self.graph.is_within(*at, selector);
        let key = self.graph.strings.get(selector.name);
        let mut holders: Vec<SymbolAt> = key.map_or_else(Vec::new, |key| {
            self.cascade.qualified_as(key).filter(within).collect()
        });
        if !selector.ranks_namesakes_together {
            holders = self.wanted_first(holders);
            if !holders.is_empty() {
                return Some(Selectable::Among(holders));
            }
        }
        let mut named = holders;
        let whole = named.len();
        for &at in key.map_or(&[][..], |key| self.graph.named(key)) {
            if within(&at) && !named[..whole].contains(&at) {
                named.push(at);
            }
        }
        let named = self.wanted_first(named);
        if !named.is_empty() {
            return Some(Selectable::Among(named));
        }
        if !selector.name.contains(QUALIFIER_SEPARATORS) {
            return None;
        }
        let mut pool = self
            .wanted_first(self.graph.selected(selector.name).filter(within).collect())
            .into_iter()
            .map(|at| self.cascade.canonical(at));
        let first = pool.next()?;
        pool.all(|at| at == first).then_some(Selectable::One(first))
    }

    fn wanted_first(&self, mut candidates: Vec<SymbolAt>) -> Vec<SymbolAt> {
        let is_wanted = |at: SymbolAt| {
            let symbol = self.graph.sym(at);
            match self.wanted {
                Wanted::Callables => self.cascade.is_call_target(symbol),
                Wanted::Referents => is_referent(symbol.kind),
            }
        };
        if self.wanted == Wanted::Referents || candidates.iter().any(|&at| is_wanted(at)) {
            candidates.retain(|&at| is_wanted(at));
        }
        candidates
    }

    fn ranked_first(&mut self, candidates: &[SymbolAt], rank: Rank<'g>) -> Option<SymbolAt> {
        let (&first, others) = candidates.split_first()?;
        if self.cascade.is_one_callable(first, others.iter().copied()) {
            return Some(self.cascade.canonical(first));
        }
        let mut best: Option<(SymbolAt, usize)> = None;
        for &at in candidates {
            let callable = self.cascade.canonical(at);
            let ranked = rank(self, callable);
            if best.is_none_or(|(_, held)| ranked > held) {
                best = Some((callable, ranked));
            }
        }
        best.map(|(callable, _)| callable)
    }

    fn others(&self, selector: Selector<'_>, chosen: SymbolAt) -> Vec<SymbolAt> {
        let selected = self
            .graph
            .selected(selector.name)
            .filter(|&at| self.graph.is_within(at, selector))
            .collect();
        let others = self
            .wanted_first(selected)
            .into_iter()
            .map(|at| self.cascade.canonical(at))
            .filter(|&at| at != chosen);
        distinct(others)
    }

    fn passed_over(
        &mut self,
        selector: Selector<'_>,
        chosen: SymbolAt,
        rank: Rank<'g>,
    ) -> (usize, Vec<Candidate<'g>>) {
        let others = self.others(selector, chosen);
        let count = others.len();
        let ranked = others.into_iter().map(|at| (at, rank(self, at))).collect();
        (
            count,
            self.graph.candidates(ranked, selector.candidate_limit),
        )
    }

    /// `name`, then each name `renames` gives it.
    fn renamings(name: Str, renames: &[Rename]) -> Vec<Str> {
        let mut seen: HashSet<Str, FixedState> = HashSet::default();
        let locals = renames.iter().map(|rename| rename.local_name);
        std::iter::once(name)
            .chain(locals)
            .filter(|&local| seen.insert(local))
            .collect()
    }

    /// Whether `call` may mean a definition of `name`: it spells `name`'s own key, or a name one of `renames` its file
    /// holds gives `name`.
    fn spells(&self, name: Str, renames: &[Rename], call: &Call) -> bool {
        let key = self.graph.listing_key(call.callee);
        key == self.graph.listing_key(name)
            || (renames.iter()).any(|rename| {
                rename.file == call.file && self.graph.listing_key(rename.local_name) == key
            })
    }

    fn sites_of_name(&self, name: Str) -> Vec<Site> {
        self.sites_spelled(name, &self.graph.renamed_in(name))
    }

    /// The call sites of `name`, and of each name `renames` gives it.
    fn sites_spelled(&self, name: Str, renames: &[Rename]) -> Vec<Site> {
        let keys = Self::renamings(name, renames)
            .into_iter()
            .filter_map(|name| self.graph.listing_key(name));
        let mut sites = Vec::new();
        for key in distinct(keys) {
            self.graph.sites_into(key, &mut sites);
        }
        if sites.len() > 1 {
            sites.sort_unstable();
        }
        sites
    }

    /// The callers of `target`: those whose calls bind it, then in path order with them those whose calls bind a
    /// method a parent of its owner declares and reach it only through that method, and those whose calls bind a field
    /// that code of their package assigns it to and reach it only through that field. Of a property, only those that
    /// run an accessor `parts` holds.
    pub(crate) fn callers_of(&mut self, target: SymbolAt, parts: Parts) -> Cow<'_, [Edge]> {
        let indirect = self.indirect_callers(target, parts);
        self.with_dispatched((target, parts), indirect)
    }

    fn indirect_callers(&mut self, target: SymbolAt, parts: Parts) -> Vec<Edge> {
        let mut indirect = self.dispatched_callers(target, parts);
        let through_fields = self.callers_through_fields(target, &indirect);
        indirect.extend(through_fields);
        indirect
    }

    /// What a change to `parts` of `target`'s code reaches first: its callers, and for a field, a variable or a
    /// constant, its users.
    pub(crate) fn dependents_of(&mut self, target: SymbolAt, parts: Parts) -> Cow<'_, [Edge]> {
        if is_data_kind(self.graph.sym(target).kind) {
            Cow::Owned(self.user_edges(target, parts))
        } else {
            self.callers_of(target, parts)
        }
    }

    fn with_dispatched(
        &self,
        (target, parts): (SymbolAt, Parts),
        dispatched: Vec<Edge>,
    ) -> Cow<'_, [Edge]> {
        let direct = self.callers_running(target, parts);
        if dispatched.is_empty() {
            return direct;
        }
        let mut edges = direct.into_owned();
        edges.extend(dispatched);
        self.sort(&mut edges);
        Cow::Owned(edges)
    }

    // constraint: a call bound to a method a parent of a method's owner declares runs whichever implementation the
    // value holds, but one from inside the parent's hierarchy on its own value runs only its own class's or a base's
    // own, and one from the method itself is no caller of it
    /// The callers that reach `target` only through a method a parent of its owner declares, each once, at its most
    /// confident call of the most confident such method, a caller whose call binds `target` itself not among them, and
    /// likewise those that reach it only on a value of a type outside the graph that its owner is below. A property is
    /// reached through a parent's by a use whose access runs an accessor it gives a body, and that `parts` holds.
    fn dispatched_callers(&mut self, target: SymbolAt, parts: Parts) -> Vec<Edge> {
        let symbol = self.graph.sym(target);
        let name = symbol.name;
        self.resolve_callers(name);
        let accessors = dispatch::is_a_property(&self.graph.conventions, symbol)
            .then(|| self.graph.accessor(target).within(parts));
        if let Some(accessors) = accessors {
            if !accessors.any() {
                return Vec::new();
            }
            self.resolve_uses(name);
        }
        let cascade = &self.cascade;
        let called = (self.graph.named(name).iter().copied())
            .filter(|&at| (self.running(cascade.canonical(at), accessors).next()).is_some());
        let dispatching = dispatch::parent_methods(&self.types, cascade, target, called);
        let outside = listed(&self.outside_callers, &name);
        if dispatching.parents.is_empty() && outside.is_empty() {
            return Vec::new();
        }
        let direct: HashSet<SymbolAt, FixedState> = (self.callers_running(target, parts).iter())
            .map(|edge| edge.far)
            .collect();
        let mut strongest: HashMap<SymbolAt, Edge, FixedState> = HashMap::default();
        let reached = (dispatching.parents.iter()).flat_map(|&parent| {
            (self.running(parent, accessors))
                .filter(|edge| !edge.names_the_member)
                .map(move |&edge| Edge {
                    through: Some(Through::Member(parent)),
                    ..edge
                })
        });
        let reads = (&self.types, cascade);
        let others = (reached.chain(outside.iter().copied()))
            .filter(|edge| edge.far != target && !direct.contains(&edge.far));
        for edge in others {
            let constructed = LazyCell::new(|| self.constructed_by(edge.far));
            let confidence = match edge.through {
                Some(Through::Member(parent)) => dispatching
                    .may_run(reads, (edge.far, parent, edge.declared), &constructed)
                    .then(|| {
                        dispatch::dispatched_confidence(reads, (target, parent), edge.confidence)
                    }),
                Some(Through::Outside(outside)) => {
                    dispatch::may_run_on_outside(reads, (edge.far, target, outside), &constructed)
                        .then_some(edge.confidence)
                }
                None => None,
            };
            if let Some(confidence) = confidence {
                keep_stronger(&mut strongest, edge.far, Edge { confidence, ..edge });
            }
        }
        strongest.into_values().collect()
    }

    /// The edges that may run a member standing for `parent`, one for each receiver: its callers, or for a property of
    /// `accessors` the uses of `parent` whose access runs one of them.
    fn running(
        &self,
        parent: SymbolAt,
        accessors: Option<Accessors>,
    ) -> impl Iterator<Item = &Edge> {
        let callers = match accessors {
            None => (self.callers_by_receiver.get(&parent))
                .map_or_else(|| self.resolved_callers(parent), Vec::as_slice),
            Some(_) => &[],
        };
        let uses = accessors.map(|accessors| {
            (listed(&self.property_uses, &parent).iter())
                .filter(move |(_, access)| !accessors.run_by(*access).is_empty())
                .map(|(edge, _)| edge)
        });
        callers.iter().chain(uses.into_iter().flatten())
    }

    /// The callers that reach the function or method at `target` only through a field the code assigns it to, each
    /// once, at its most confident call, none that calls `target` itself or that `taken` holds.
    fn callers_through_fields(&mut self, target: SymbolAt, taken: &[Edge]) -> Vec<Edge> {
        if !is_function_value(self.graph.sym(target).kind) {
            return Vec::new();
        }
        let fields = self.fields_holding(target).to_vec();
        if fields.is_empty() {
            return Vec::new();
        }
        let mut skipped: HashSet<SymbolAt, FixedState> = (self.caller_edges(target).iter())
            .chain(taken)
            .map(|edge| edge.far)
            .collect();
        skipped.insert(target);
        let mut strongest: HashMap<SymbolAt, Edge, FixedState> = HashMap::default();
        for field in fields {
            let calls = self.field_callers_of(field.at).to_vec();
            let reached = calls.into_iter().filter(|edge| {
                !skipped.contains(&edge.far) && self.in_one_package(edge.far.file, field.file)
            });
            for edge in reached {
                let edge = Edge {
                    confidence: edge.confidence.min(field.confidence),
                    through: Some(Through::Member(field.at)),
                    ..edge
                };
                keep_stronger(&mut strongest, edge.far, edge);
            }
        }
        strongest.into_values().collect()
    }

    /// The fields the function or method at `target` is assigned to, each once per file at its most confident
    /// assignment there: the field the one write of a line binds, where a read on that line, by the same caller, binds
    /// `target`. The assignments of every definition of the name are read at once, as a walk meets its namesakes.
    fn fields_holding(&mut self, target: SymbolAt) -> &[Assigned] {
        let name = self.graph.sym(target).name;
        if self.assigned_names.insert(name) {
            for (value, fields) in self.find_fields_holding(name) {
                self.held_fields.insert(value, fields);
            }
        }
        listed(&self.held_fields, &target)
    }

    fn find_fields_holding(&self, name: Str) -> HashMap<SymbolAt, Vec<Assigned>, FixedState> {
        let graph = self.graph;
        let mut found: HashMap<SymbolAt, Assignments, FixedState> = HashMap::default();
        for site in graph.uses(name) {
            if graph.file(site.file).uses[site.index as usize].access() != Access::Read {
                continue;
            }
            let Some((write, _)) = self.assignment(site) else {
                continue;
            };
            let Ok((read, read_confidence)) = self.cascade.resolve_use(site.file, site.index)
            else {
                continue;
            };
            let value = self.cascade.canonical(read);
            if !is_function_value(graph.sym(value).kind) {
                continue;
            }
            if let Ok((field, confidence)) = self.cascade.resolve_use(write.file, write.index)
                && graph.sym(field).kind == SymbolKind::Field
            {
                let held = (found.entry(value).or_default())
                    .entry((self.cascade.canonical(field), site.file))
                    .or_insert(0);
                *held = (*held).max(confidence.min(read_confidence));
            }
        }
        (found.into_iter())
            .map(|(value, fields)| (value, Assigned::listed(fields)))
            .collect()
    }

    /// The functions and methods the code assigns to the field at `field`, each once per file at its most confident
    /// assignment there: those a read binds on a line whose one write binds the field, by the same caller. The
    /// assignments of every field of the name are read at once, as a walk meets its namesakes.
    fn values_held(&mut self, field: SymbolAt) -> &[Assigned] {
        let name = self.graph.sym(field).name;
        if self.held_names.insert(name) {
            for (field, values) in self.find_values_held(name) {
                self.held_values.insert(field, values);
            }
        }
        listed(&self.held_values, &field)
    }

    fn find_values_held(&self, name: Str) -> HashMap<SymbolAt, Vec<Assigned>, FixedState> {
        let graph = self.graph;
        let mut found: HashMap<SymbolAt, Assignments, FixedState> = HashMap::default();
        for site in graph.uses(name) {
            if graph.file(site.file).uses[site.index as usize].access() != Access::Write {
                continue;
            }
            let Some((_, line)) = self.assignment(site) else {
                continue;
            };
            let Ok((written, written_confidence)) = self.cascade.resolve_use(site.file, site.index)
            else {
                continue;
            };
            let field = self.cascade.canonical(written);
            if graph.sym(field).kind != SymbolKind::Field {
                continue;
            }
            let functions = self.reads_on(site, line).filter_map(|read| {
                let (value, confidence) = self.cascade.resolve_use(read.file, read.index).ok()?;
                is_function_value(graph.sym(value).kind).then_some((value, confidence))
            });
            for (value, confidence) in functions {
                let held = (found.entry(field).or_default())
                    .entry((self.cascade.canonical(value), site.file))
                    .or_insert(0);
                *held = (*held).max(confidence.min(written_confidence));
            }
        }
        (found.into_iter())
            .map(|(field, values)| {
                let mut values = Assigned::listed(values);
                values.sort_unstable_by_key(|held| (graph.order_of(held.at), held.file));
                (field, values)
            })
            .collect()
    }

    // constraint: Go calls a value of function type as it calls a function, and a method value `x.M` is a function
    // value bound to `x` (`doc/go_spec.html`, Calls and Method values), so a call of a field runs the function that
    // an assignment stored in the field
    /// The functions a call that binds no definition reaches as values of the field of function type it calls, those
    /// the caller's package assigns to it; a call that reaches none is counted unbound.
    fn through_a_field(&mut self, site: Site, call: &Call, miss: Miss) -> Vec<Edge> {
        let field = (miss == Miss::NotAdmitted)
            .then(|| self.cascade.called_field(call))
            .flatten()
            .map(|at| self.cascade.canonical(at));
        let mut held = field.map_or_else(Vec::new, |field| self.values_held(field).to_vec());
        held.retain(|value| self.in_one_package(call.file, value.file));
        if held.is_empty() {
            self.count_unbound(site, call, miss);
        }
        (held.into_iter())
            .map(|value| Edge {
                through: field.map(Through::Member),
                ..Edge::of_call(value.at, value.confidence.min(confidence::RECEIVER), call)
            })
            .collect()
    }

    fn in_one_package(&self, file: u32, other: u32) -> bool {
        let (a, b) = (self.graph.file(file), self.graph.file(other));
        a.dir == b.dir && a.package == b.package
    }

    /// The calls of the field at `field` as a value of function type, each caller once at its most confident call.
    fn field_callers_of(&mut self, field: SymbolAt) -> &[Edge] {
        if !self.field_callers.contains_key(&field) {
            let edges = self.find_field_callers(field);
            self.field_callers.insert(field, edges);
        }
        listed(&self.field_callers, &field)
    }

    fn find_field_callers(&self, field: SymbolAt) -> Vec<Edge> {
        let mut strongest: HashMap<SymbolAt, Edge, FixedState> = HashMap::default();
        let calls = (self.sites_of_name(self.graph.sym(field).name).into_iter())
            .map(|site| self.cascade.call(site))
            .filter(|call| {
                self.cascade.resolve_call(call) == Err(Miss::NotAdmitted)
                    && (self.cascade.called_field(call)).map(|at| self.cascade.canonical(at))
                        == Some(field)
            });
        for call in calls {
            let caller = call.caller_at();
            let edge = Edge::of_call(caller, confidence::RECEIVER, &call);
            keep_stronger(&mut strongest, caller, edge);
        }
        strongest.into_values().collect()
    }

    /// The write among the uses the caller of the use at `site` makes on its line, when they hold one, and the span
    /// of the file's uses that holds the line.
    fn assignment(&self, site: UseAt) -> Option<(UseAt, Range<usize>)> {
        let uses = &self.graph.file(site.file).uses;
        let at = site.index as usize;
        let line = uses[at].line();
        let on_the_line = |index: &usize| uses[*index].line() == line;
        let first = (0..at).rev().take_while(on_the_line).last().unwrap_or(at);
        let end = at + (at..uses.len()).take_while(on_the_line).count();
        let mut writes = (first..end).filter(|&index| {
            uses[index].site_of() == uses[at].site_of() && uses[index].access() == Access::Write
        });
        let write = writes.next()?;
        writes.next().is_none().then_some((
            UseAt {
                file: site.file,
                index: narrow(write),
            },
            first..end,
        ))
    }

    /// The reads the caller of the use at `site` makes among the uses at `line`.
    fn reads_on(&self, site: UseAt, line: Range<usize>) -> impl Iterator<Item = UseAt> + '_ {
        let uses = &self.graph.file(site.file).uses;
        let caller = uses[site.index as usize].site_of();
        line.filter(move |&index| {
            uses[index].site_of() == caller && uses[index].access() == Access::Read
        })
        .map(move |index| UseAt {
            file: site.file,
            index: narrow(index),
        })
    }

    /// The users of a field, a variable or a constant: the symbols that call it, or whose code reads or writes it, and
    /// those that reach a property only through one it stands for, each once, at its most confident site, in path
    /// order; none for a symbol of any other kind. Where `parts` holds a property's accessors alone, the users are
    /// those that run them, as every user meets what its initializer sets. A symbol whose own use binds the property is
    /// listed at that use, however sure, and never through another property, as a caller of a method is.
    pub(crate) fn user_edges(&mut self, target: SymbolAt, parts: Parts) -> Vec<Edge> {
        let name = self.graph.sym(target).name;
        if !is_data_kind(self.graph.sym(target).kind) {
            return Vec::new();
        }
        let parts = if parts.meets(Parts::REST) {
            Parts::ALL
        } else {
            parts
        };
        let mut dispatched = self.dispatched_callers(target, parts);
        self.resolve_uses(name);
        let accessors = self.graph.accessor(target);
        let uses = (listed(&self.uses, &target).iter())
            .filter(|(_, access)| parts == Parts::ALL || accessors.run_by(*access).meets(parts))
            .map(|&(edge, _)| edge);
        let mut strongest: HashMap<SymbolAt, Edge, FixedState> = HashMap::default();
        for edge in self
            .callers_running(target, parts)
            .iter()
            .copied()
            .chain(uses)
        {
            if edge.far != target {
                keep_stronger(&mut strongest, edge.far, edge);
            }
        }
        dispatched.retain(|edge| !strongest.contains_key(&edge.far));
        dispatched.extend(strongest.into_values());
        self.sort(&mut dispatched);
        dispatched
    }

    /// The files whose top level calls or uses the name of the definition at `at` and see it, in the order the graph
    /// indexes them, each with how sure the name is to mean it and the first line that spells the name. A file keeps
    /// only the names its top level spells and that line, so whether a call or a use spelled it is not known.
    pub(crate) fn file_scope_callers(
        &self,
        at: SymbolAt,
    ) -> impl Iterator<Item = (u32, u8, u32)> + '_ {
        let symbol = self.graph.sym(at);
        let key = self.graph.listing_key(symbol.name);
        let files = key.map_or(&[][..], |key| self.graph.named_at_file_scope(key));
        let pasted = (self.graph.file(at.file).value_types(at.index))
            .filter(|_| self.cascade.reads_pasted_bodies())
            .map_or_else(Vec::new, |body| self.read_through_a_body(body, symbol.name));
        let seen = files.iter().filter_map(move |&file| {
            let confidence = self.cascade.seen_from(file, at)?;
            let line = key.map_or(0, |key| self.graph.file(file).file_scope_line(key));
            Some((file, confidence, line))
        });
        let read_through_a_body = (pasted.into_iter())
            .filter(move |&(file, _)| self.cascade.seen_from(file, at).is_none())
            .map(|(file, line)| (file, confidence::RECEIVER, line));
        seen.chain(read_through_a_body)
    }

    /// The files whose top level reads `name` through the body named `body`, by that name or a filter that pastes it,
    /// each once with the first line that reads it so.
    fn read_through_a_body(&self, body: Str, name: Str) -> Vec<(u32, u32)> {
        let strings = &self.graph.strings;
        let name = strings.resolve(name);
        let mut files = Vec::new();
        let mut read = |spelled: &str| {
            if let Some(read) = strings.get(&format!("{spelled}#{name}")) {
                files.extend(
                    (self.graph.named_at_file_scope(read).iter())
                        .map(|&file| (file, self.graph.file(file).file_scope_line(read))),
                );
            }
        };
        read(strings.resolve(body));
        for filter in self.graph.filters_pasting(body) {
            read(&format!("@{filter}"));
        }
        files.sort_unstable();
        files.dedup_by_key(|&mut (file, _)| file);
        files
    }

    /// The recorded uses of a function or a method that read it as a value outside a call, at `floor` or above, one a
    /// line for each way a line reads it, and how many of them [`counted`] takes as loose; 0 for an accessor and for a
    /// symbol of any other kind.
    pub(crate) fn value_reads(&mut self, target: SymbolAt, floor: u8) -> (usize, usize) {
        let symbol = self.graph.sym(target);
        if !is_function_value(symbol.kind) || self.graph.accessor(target).any() {
            return (0, 0);
        }
        self.resolve_uses(symbol.name);
        let reads = (listed(&self.uses, &target).iter()).filter(|(_, access)| access.reads());
        counted(reads, floor)
    }

    /// The recorded uses of a type inside definitions that are no call and stand outside the type's own lines, at
    /// `floor` or above, one a line for each way a line uses it, and none in code at the top level of a file, and how
    /// many of them [`counted`] takes as loose; 0 for a symbol of any other kind.
    pub(crate) fn type_uses(&mut self, target: SymbolAt, floor: u8) -> (usize, usize) {
        let symbol = self.graph.sym(target);
        if !symbol.kind.is_type() {
            return (0, 0);
        }
        let own = symbol.line..=symbol.end_line.max(symbol.line);
        self.resolve_uses(symbol.name);
        let uses = (listed(&self.uses, &target).iter())
            .filter(|(edge, _)| edge.far.file != target.file || !own.contains(&edge.line));
        counted(uses, floor)
    }

    pub(crate) fn caller_edges(&mut self, target: SymbolAt) -> &[Edge] {
        self.resolve_callers(self.graph.sym(target).name);
        self.resolved_callers(target)
    }

    fn caller_count(&mut self, target: SymbolAt) -> usize {
        self.caller_edges(target).len()
    }

    fn resolve_callers(&mut self, name: Str) {
        if !self.called_names.insert(name) {
            return;
        }
        let mut strongest: CallerEdges = HashMap::default();
        let renames = self.graph.renamed_in(name);
        for site in self.sites_spelled(name, &renames) {
            let call = self.cascade.call(site);
            let Some(resolved) = self.cascade.resolve_call(&call).transpose() else {
                continue;
            };
            let bound = resolved.ok();
            let through_a_value = call
                .receiver
                .is_some_and(|receiver| self.graph.strings.resolve(receiver).is_empty());
            let uncertain = bound.is_none_or(|(callee, confidence)| {
                confidence < confidence::UNIQUE
                    || self.graph.sym(callee).flags.is_fallback()
                    || (through_a_value && self.cascade.canonical(callee) == call.caller_at())
            });
            let missed = resolved.err();
            let lists = self.lists_ambiguous
                && (missed == Some(Miss::Ambiguous)
                    || is_a_member_call_not_included(&call, missed));
            let spelled = (uncertain || lists)
                && (renames.is_empty() || self.spells(name, self.graph.renamed_from(name), &call));
            let by_owner = (uncertain && spelled)
                .then(|| {
                    let uncertain = self.uncertain.entry(name).or_default();
                    uncertain.add(&self.cascade, &call, missed)
                })
                .flatten();
            if lists && spelled {
                let site = AmbiguousAt {
                    holder: call.caller_at(),
                    line: call.line,
                    made: Made::of(&call),
                    arguments: call.arguments,
                    by_owner,
                };
                self.ambiguous_sites.entry(name).or_default().push(site);
            }
            let Some((callee, confidence)) = bound else {
                self.keep_outside_caller(name, site, &call);
                continue;
            };
            let callable = self.cascade.canonical(callee);
            if self.graph.sym(callable).name != name {
                continue;
            }
            let reads = (&self.types, &self.cascade);
            let names_the_member = dispatch::names_the_member(reads, &call, callable);
            let edge = Edge {
                names_the_member,
                declared: (!names_the_member)
                    .then(|| dispatch::declared_class(reads, &call, callable))
                    .flatten(),
                parts: self.part_of(site),
                ..Edge::of_call(call.caller_at(), confidence, &call)
            };
            let (twins, tier) = self.cascade.twins(&call, (callee, confidence));
            for twin in twins {
                let edge = Edge {
                    confidence: tier,
                    ..edge
                };
                keep_stronger(&mut strongest, (twin, edge.far, edge.receiver()), edge);
            }
            keep_stronger(&mut strongest, (callable, edge.far, edge.receiver()), edge);
        }
        if !self.shared && self.wanted == Wanted::Callables {
            for (accessor, edge) in self.accessor_calls(name) {
                keep_stronger(&mut strongest, (accessor, edge.far, edge.receiver()), edge);
            }
        }
        let by_callable = self.by_callable(&strongest);
        self.callers.extend(by_callable);
        if self.shared {
            self.resolve_accessor_calls(name, strongest);
        }
    }

    /// Keeps `call`, which binds nothing, in `outside_callers` where it is a call of `name` on a value of a type
    /// outside the graph.
    fn keep_outside_caller(&mut self, name: Str, site: Site, call: &Call) {
        if call.callee == name
            && let Some(outside) = self.cascade.outside_type(call)
        {
            let edge = Edge {
                through: Some(Through::Outside(outside)),
                parts: self.part_of(site),
                ..Edge::of_call(call.caller_at(), confidence::RECEIVER, call)
            };
            self.outside_callers.entry(name).or_default().push(edge);
        }
    }

    /// Keeps in `accessor_callers` the callers of each accessor named `name` that the uses of its property call, with
    /// the callers `called` holds of it, merged as one resolution of both would merge them.
    fn resolve_accessor_calls(&mut self, name: Str, mut called: CallerEdges) {
        let accessor_calls = self.accessor_calls(name);
        if accessor_calls.is_empty() {
            return;
        }
        let accessors: HashSet<SymbolAt, FixedState> = (accessor_calls.iter())
            .map(|&(accessor, _)| accessor)
            .collect();
        called.retain(|(callable, _, _), _| accessors.contains(callable));
        for (accessor, edge) in accessor_calls {
            keep_stronger(&mut called, (accessor, edge.far, edge.receiver()), edge);
        }
        let by_callable = self.by_callable(&called);
        self.accessor_callers.extend(by_callable);
    }

    /// The edges of `strongest` by the callable each reaches, one for each caller, each callable's in path order. It
    /// keeps in `callers_by_receiver` those of a callable some caller calls on several receivers.
    fn by_callable(&mut self, strongest: &CallerEdges) -> HashMap<SymbolAt, Vec<Edge>, FixedState> {
        let mut by_callable: HashMap<SymbolAt, Vec<Edge>, FixedState> = HashMap::default();
        for (&(callable, _, _), &edge) in strongest {
            by_callable.entry(callable).or_default().push(edge);
        }
        for (&callable, edges) in &mut by_callable {
            self.sort(edges);
            if edges.windows(2).any(|pair| pair[0].far == pair[1].far) {
                self.callers_by_receiver.insert(callable, edges.clone());
                merge_receivers(edges);
            }
        }
        by_callable
    }

    /// The callers resolved of `target`, and where a query wants callables, the calls the uses of its property make of
    /// it as an accessor: [`Graph::callers`] counts those calls, and [`Graph::references`] counts the uses instead.
    fn resolved_callers(&self, target: SymbolAt) -> &[Edge] {
        let accessed = (self.wanted == Wanted::Callables)
            .then(|| self.accessor_callers.get(&target))
            .flatten();
        (accessed.or_else(|| self.callers.get(&target))).map_or(&[], Vec::as_slice)
    }

    /// The callers resolved of `target` whose calls run any of `parts` of its code.
    fn callers_running(&self, target: SymbolAt, parts: Parts) -> Cow<'_, [Edge]> {
        if parts == Parts::ALL || !self.holds_its_accessors(target) {
            return Cow::Borrowed(self.resolved_callers(target));
        }
        let mut strongest: HashMap<SymbolAt, Edge, FixedState> = HashMap::default();
        for &(edge, _) in
            (listed(&self.accessor_runs, &target).iter()).filter(|(_, runs)| runs.meets(parts))
        {
            keep_stronger(&mut strongest, edge.far, edge);
        }
        let mut edges: Vec<Edge> = strongest.into_values().collect();
        self.sort(&mut edges);
        Cow::Owned(edges)
    }

    /// Whether the symbol at `at` is a property and each of its accessors too, so its own calls and uses say which of
    /// them holds each: an accessor that is a symbol of its own is a method.
    fn holds_its_accessors(&self, at: SymbolAt) -> bool {
        is_data_kind(self.graph.sym(at).kind) && self.graph.accessor(at).any()
    }

    /// The part of the code of the symbol at `at` a use runs that runs its `accessor`.
    fn run_as(&self, at: SymbolAt, accessor: Accessor) -> Parts {
        if is_data_kind(self.graph.sym(at).kind) {
            Parts::of(Some(accessor))
        } else {
            Parts::REST
        }
    }

    /// The part of its caller's code that holds the call at `site`.
    fn part_of(&self, site: Site) -> Parts {
        Parts::of(match site.entry() {
            Entry::Call(index) => self.graph.file(site.file).calls[index as usize].accessor(),
            Entry::LocalCall(_) => None,
        })
    }

    pub(crate) fn callees_of(&mut self, body: SymbolAt, parts: Parts) -> Vec<Edge> {
        let uses = self.accessor_uses(body, parts);
        let mut edges = self.bound_callees((body, parts), &uses, None);
        merge_receivers(&mut edges);
        edges
    }

    /// The callees the calls `parts` of `body`'s code holds and its `uses`, as [`Calls::accessor_uses`] lists them,
    /// bind, in path order, one edge for each receiver. The methods a call that binds nothing reaches through a type
    /// outside the graph go to `outside`; without one, such a call is counted unbound, as one that reaches none is.
    fn bound_callees(
        &mut self,
        (body, parts): (SymbolAt, Parts),
        uses: &[(Edge, StoredUse)],
        mut outside: Option<&mut Vec<Edge>>,
    ) -> Vec<Edge> {
        let mut strongest: HashMap<(SymbolAt, Receiver), Edge, FixedState> = HashMap::default();
        for site in self.call_sites(body) {
            if !self.part_of(site).meets(parts) {
                continue;
            }
            let call = self.cascade.call(site);
            let (callee, confidence) = match self.cascade.resolve_call(&call) {
                Ok(Some(bound)) => bound,
                Ok(None) => continue,
                Err(_)
                    if outside
                        .as_deref_mut()
                        .is_some_and(|reached| self.reach_through_outside(&call, reached)) =>
                {
                    continue;
                }
                Err(miss) => {
                    (self.through_a_field(site, &call, miss).into_iter())
                        .map(|edge| ((edge.far, edge.receiver()), edge))
                        .for_each(|(key, edge)| keep_stronger(&mut strongest, key, edge));
                    continue;
                }
            };
            let callable = self.cascade.canonical(callee);
            if self.lists_undispatched && self.is_undispatched(callable) {
                self.count_undispatched(&call, callable);
            }
            let reads = (&self.types, &self.cascade);
            let names_the_member = dispatch::names_the_member(reads, &call, callable);
            let declared = (!names_the_member)
                .then(|| dispatch::declared_class(reads, &call, callable))
                .flatten();
            let edge = |far| Edge {
                names_the_member,
                declared,
                ..Edge::of_call(far, confidence, &call)
            };
            let (twins, tier) = self.cascade.twins(&call, (callee, confidence));
            for twin in twins {
                let edge = Edge {
                    confidence: tier,
                    ..edge(twin)
                };
                keep_stronger(&mut strongest, (twin, edge.receiver()), edge);
            }
            let edge = edge(callable);
            keep_stronger(&mut strongest, (callable, edge.receiver()), edge);
        }
        for &(edge, stored) in uses {
            for (far, accessor) in self.runs(edge.far, stored) {
                let parts = self.run_as(far, accessor);
                let edge = Edge { far, parts, ..edge };
                keep_stronger(&mut strongest, (far, edge.receiver()), edge);
            }
        }
        let mut edges: Vec<Edge> = strongest.into_values().collect();
        self.sort(&mut edges);
        edges
    }

    /// Adds to `reached` the methods that `call`, which binds nothing, may run on a value of a type outside the graph,
    /// the caller itself not among them, and says whether there is one.
    fn reach_through_outside(&self, call: &Call, reached: &mut Vec<Edge>) -> bool {
        let Some(outside) = self.cascade.outside_type(call) else {
            return false;
        };
        let caller = call.caller_at();
        let constructed = LazyCell::new(|| self.constructed_by(caller));
        let reads = (&self.types, &self.cascade);
        let before = reached.len();
        let runs = (self.graph.named(call.callee).iter().copied()).filter(|&method| {
            method != caller
                && dispatch::may_run_on_outside(reads, (caller, method, outside), &constructed)
        });
        reached.extend(runs.map(|method| Edge {
            through: Some(Through::Outside(outside)),
            ..Edge::of_call(method, confidence::RECEIVER, call)
        }));
        reached.len() > before
    }

    /// The calls of the accessors named `name` that member uses make, each the accessor a use runs with the user's
    /// edge; none where no definition of the name is an accessor.
    fn accessor_calls(&mut self, name: Str) -> Vec<(SymbolAt, Edge)> {
        let named = self.graph.named(name);
        if !named.iter().any(|&at| self.graph.accessor(at).any()) {
            return Vec::new();
        }
        self.resolve_uses(name);
        (named.iter())
            .flat_map(|&at| {
                (listed(&self.accessor_runs, &at).iter()).map(move |&(edge, _)| (at, edge))
            })
            .collect()
    }

    /// The uses `parts` of `body`'s code makes of the names an accessor has, each as an edge to the member it binds,
    /// with the use.
    fn accessor_uses(&self, body: SymbolAt, parts: Parts) -> Vec<(Edge, StoredUse)> {
        let conventions = &self.graph.conventions;
        if conventions.accessor_words.is_none() && conventions.accessor_decorators.is_none() {
            return Vec::new();
        }
        let mut made = Vec::new();
        for (index, stored) in self.graph.file(body.file).uses.iter().enumerate() {
            if stored.site_of() != body.index
                || !Parts::of(stored.accessor()).meets(parts)
                || !(self.graph.named(stored.name).iter()).any(|&at| self.graph.accessor(at).any())
            {
                continue;
            }
            let Ok(bound) = self.cascade.resolve_use(body.file, narrow(index)) else {
                continue;
            };
            for used in self
                .cascade
                .use_twins(body.file, bound)
                .into_iter()
                .chain([bound.0])
            {
                let used = self.cascade.canonical(used);
                let edge = Edge::of_use(used, bound.1, *stored);
                let on_a_property = self.on_a_property(edge, used, (body, stored));
                made.push((on_a_property.unwrap_or(edge), *stored));
            }
        }
        made
    }

    /// `edge`, of the use `stored` at `site` that binds `used`, with what the use's receiver says of the property that
    /// runs; none where `used` is no property.
    fn on_a_property(
        &self,
        edge: Edge,
        used: SymbolAt,
        (site, stored): (SymbolAt, &StoredUse),
    ) -> Option<Edge> {
        if !dispatch::is_a_property(&self.graph.conventions, self.graph.sym(used)) {
            return None;
        }
        let (names_the_member, declared) =
            dispatch::property_receiver(&self.cascade, site, stored.receiver());
        Some(Edge {
            names_the_member,
            declared,
            ..edge
        })
    }

    // constraint: ECMAScript runs a property's getter for a read and its setter for a write, a read then a write for
    // `++` and `op=`, and no function where the accessor is absent (ecma262 spec.html:13342, :13412-13413, :20379,
    // :21193), as Python does on an instance, while on the class it takes the property itself
    // (`property_descr_get` and `property_descr_set`, Objects/descrobject.c:1685 and :1721 of cpython)
    /// The accessors the use `stored` of the member at `used` runs, each with the symbol it is: the getter of the
    /// member's property for a read, its setter for a write, both for an update, and none for a member that is no
    /// accessor or for one a decorator makes and the use takes on its class.
    fn runs(
        &self,
        used: SymbolAt,
        stored: StoredUse,
    ) -> impl Iterator<Item = (SymbolAt, Accessor)> + '_ {
        let access = stored.access();
        let accessor = self.graph.accessor(used);
        let on_the_class = matches!(stored.receiver(), UseReceiver::Path(Some(_)));
        let is_accessor = accessor.any() && !(accessor.decorated && on_the_class);
        [
            (access.reads(), Accessor::Getter),
            (access.writes(), Accessor::Setter),
        ]
        .into_iter()
        .filter(move |&(runs, _)| runs && is_accessor)
        .filter_map(move |(_, wanted)| Some((self.graph.accessor_of(used, wanted)?, wanted)))
    }

    fn call_sites(&self, body: SymbolAt) -> impl Iterator<Item = Site> + 'g {
        let file = self.graph.file(body.file);
        file.calls_by(body.index)
            .map(move |index| Site::new(body.file, Entry::Call(narrow(index))))
            .chain(
                file.local_calls_by(body.index)
                    .map(move |index| Site::new(body.file, Entry::LocalCall(narrow(index)))),
            )
    }

    /// The classes and structs `body`'s calls bind, as [`Calls::constructed`] reads them from its call pairs, but for
    /// a call that initializes an object by default: a call on that object names its class.
    fn constructed_by(&self, body: SymbolAt) -> Rc<[Vec<SymbolAt>]> {
        derived(&self.constructed, body, || self.find_constructed_by(body))
    }

    fn find_constructed_by(&self, body: SymbolAt) -> Rc<[Vec<SymbolAt>]> {
        let mut callees: Vec<SymbolAt> = Vec::new();
        for site in self.call_sites(body) {
            let call = self.cascade.call(site);
            if call.initializes_by_default {
                continue;
            }
            let Ok(Some(bound)) = self.cascade.resolve_call(&call) else {
                continue;
            };
            callees.push(self.cascade.canonical(bound.0));
            callees.extend(self.cascade.twins(&call, bound).0);
        }
        self.constructed(callees)
    }

    /// The classes and structs among `callees`, each once, each first in a list of it and the types above it, as
    /// [`Types::ancestors`] reads them.
    fn constructed(&self, mut classes: Vec<SymbolAt>) -> Rc<[Vec<SymbolAt>]> {
        classes.retain(|&at| {
            matches!(
                self.graph.sym(at).kind,
                SymbolKind::Class | SymbolKind::Struct
            )
        });
        classes.sort_unstable();
        classes.dedup();
        (classes.into_iter())
            .map(|class| {
                let ancestors = self.types.ancestors(class, class.file);
                (self.cascade.parts(class))
                    .chain(ancestors.iter().copied())
                    .collect()
            })
            .collect()
    }

    fn count_unbound(&mut self, site: Site, call: &Call, miss: Miss) {
        if self.cascade.constructs_outside_the_graph(site, call) {
            return;
        }
        self.unresolved += 1;
        if self.unbound.len() + self.undispatched.len() < self.unbound_limit {
            self.unbound.push(Unbound::new(self.graph, call, miss));
        }
    }

    fn count_undispatched(&mut self, call: &Call, method: SymbolAt) {
        self.unresolved += 1;
        if self.unbound.len() + self.undispatched.len() < self.unbound_limit {
            self.undispatched.push(Undispatched {
                caller: self.graph.definition_at(call.caller_at()),
                line: call.line,
                method: self.graph.definition_at(method),
            });
        }
    }

    /// Whether `method` is a method an interface declares that makes no call, of whose name the graph holds no method
    /// outside an interface: no implementation the graph holds can run in its place.
    fn is_undispatched(&self, method: SymbolAt) -> bool {
        let graph = self.graph;
        let on_an_interface = |at: SymbolAt| {
            graph.sym(at).kind == SymbolKind::Method
                && (self.cascade.class_of(at))
                    .is_some_and(|class| graph.sym(class).kind == SymbolKind::Interface)
        };
        let file = graph.file(method.file);
        on_an_interface(method)
            && file.calls_by(method.index).is_empty()
            && file.local_calls_by(method.index).is_empty()
            && (graph.named(graph.sym(method).name).iter()).all(|&other| {
                other == method
                    || graph.sym(other).kind != SymbolKind::Method
                    || on_an_interface(other)
            })
    }

    /// The symbols `root` reaches within `limits` through the callees calls bind alone, without the methods a call
    /// reaches through a parent. It drops the calls it could not follow, which the walk after it counts.
    fn bound_reach(&mut self, root: SymbolAt, limits: Limits) -> HashSet<SymbolAt, FixedState> {
        let mut bound = HashSet::default();
        let bound_callees: EdgesOf<'g> =
            |calls, body, parts| Cow::Owned(calls.callees_of(body, parts));
        self.reach(WalkState::new(root, limits), bound_callees, |edge, _| {
            bound.insert(edge.far);
        });
        self.unresolved = 0;
        self.unbound.clear();
        bound
    }

    fn walked_callees(&mut self, body: SymbolAt, parts: Parts) -> Cow<'_, [Edge]> {
        let uses = self.accessor_uses(body, parts);
        let mut outside = Vec::new();
        let mut edges = self.bound_callees((body, parts), &uses, Some(&mut outside));
        let dispatched = self.dispatched_callees(body, (&edges, outside), &uses);
        merge_receivers(&mut edges);
        edges.extend(dispatched);
        Cow::Owned(edges)
    }

    // constraint: the callers walk reads the same relation from the other end, in dispatched_callers
    /// The methods `body` reaches only through a method a parent of their owner declares that one of its `direct`
    /// callees is, the properties it reaches only through one that one of its `uses` binds, and the `outside` methods
    /// it reaches through a type outside the graph, each once, at the most confident such call, `body` itself not among
    /// them, in path order. A walk takes a method `direct` also holds as the callee its own call binds, since it takes
    /// that edge first.
    fn dispatched_callees(
        &mut self,
        body: SymbolAt,
        (direct, outside): (&[Edge], Vec<Edge>),
        uses: &[(Edge, StoredUse)],
    ) -> Vec<Edge> {
        let graph = self.graph;
        let methods = (direct.iter())
            .filter(|edge| graph.sym(edge.far).kind == SymbolKind::Method)
            .map(|edge| (edge, None));
        let properties = (uses.iter())
            .filter(|(edge, _)| dispatch::is_a_property(&graph.conventions, graph.sym(edge.far)))
            .map(|(edge, stored)| (edge, Some(stored.access())));
        let bound = (methods.chain(properties)).filter(|(edge, _)| !edge.names_the_member);
        for (edge, _) in bound.clone() {
            self.find_implementations(edge.far);
        }
        let constructed = LazyCell::new(|| self.constructed_by(body));
        let mut strongest: HashMap<SymbolAt, Edge, FixedState> = HashMap::default();
        for (edge, access) in bound {
            let parent = edge.far;
            let runs =
                (self.implementations[&parent].iter()).filter_map(|(method, dispatching)| {
                    let parts =
                        access.map_or(edge.parts, |access| graph.accessor(*method).run_by(access));
                    let runs = *method != body
                        && !parts.is_empty()
                        && dispatching.may_run(
                            (&self.types, &self.cascade),
                            (body, parent, edge.declared),
                            &constructed,
                        );
                    runs.then_some((*method, parts))
                });
            for (method, parts) in runs {
                let confidence = dispatch::dispatched_confidence(
                    (&self.types, &self.cascade),
                    (method, parent),
                    edge.confidence,
                );
                keep_stronger(
                    &mut strongest,
                    method,
                    Edge {
                        far: method,
                        through: Some(Through::Member(parent)),
                        confidence,
                        parts,
                        ..*edge
                    },
                );
            }
        }
        for edge in outside {
            keep_stronger(&mut strongest, edge.far, edge);
        }
        let mut edges: Vec<Edge> = strongest.into_values().collect();
        self.sort(&mut edges);
        edges
    }

    /// Keeps the methods, or the properties, that may run in the place of `parent`, as [`dispatch::implementations`]
    /// finds them.
    fn find_implementations(&mut self, parent: SymbolAt) {
        let (types, cascade) = (&self.types, &self.cascade);
        (self.implementations)
            .entry(parent)
            .or_insert_with(|| dispatch::implementations(types, cascade, parent));
    }

    fn site_count(&mut self, target: SymbolAt) -> usize {
        let name = self.graph.sym(target).name;
        self.resolve_uses(name);
        self.caller_count(target) + listed(&self.uses, &target).len()
    }

    fn resolve_uses(&mut self, name: Str) {
        if !self.used_names.insert(name) {
            return;
        }
        let mut best: HashMap<UseSite, Edge, FixedState> = HashMap::default();
        let mut runs: Vec<(SymbolAt, (Edge, Parts))> = Vec::new();
        let mut ambiguous = 0;
        let mut listed = Vec::new();
        let mut among_members = false;
        let judges_data = self.graph.conventions.data_uses == DataUses::Every;
        let mut unbound_files: Vec<u32> = Vec::new();
        let renamings = Self::renamings(name, &self.graph.renamed_in(name));
        // constraint: a lone query of referents dispatches no use, and queries that share what they resolve may; an
        // accessor that a decorator makes is a method, not a property, and its uses reach it as calls
        let may_run = self.graph.conventions.accessor_words.is_some()
            && (self.shared || self.wanted == Wanted::Callables)
            && (self.graph.named(name).iter()).any(|&at| self.graph.accessor(at).any());
        for site in renamings.iter().flat_map(|&alias| self.graph.uses(alias)) {
            let stored = self.graph.file(site.file).uses[site.index as usize];
            let at = SymbolAt::new(site.file, stored.site_of());
            let (used, confidence) = match self.cascade.resolve_use(site.file, site.index) {
                Ok(bound) => bound,
                Err(missed) => {
                    let counted = missed != UseMiss::Elsewhere;
                    ambiguous += usize::from(counted);
                    listed.extend((counted && self.lists_ambiguous).then_some(AmbiguousAt {
                        holder: at,
                        line: stored.line(),
                        made: Made::Use(stored.access()),
                        arguments: 0,
                        by_owner: None,
                    }));
                    among_members |= missed == UseMiss::Ambiguous;
                    unbound_files.extend(judges_data.then_some(site.file));
                    continue;
                }
            };
            let twins = self.cascade.use_twins(site.file, (used, confidence));
            let edge = Edge::of_use(at, confidence, stored);
            let site_of = |used| (used, at, stored.line(), stored.access());
            for used in twins.into_iter().chain([used]) {
                let used = self.cascade.canonical(used);
                (may_run.then_some(edge))
                    .and_then(|edge| self.on_a_property(edge, used, (at, &stored)))
                    .map(|edge| (edge, stored.access()))
                    .into_iter()
                    .for_each(|use_of| self.property_uses.entry(used).or_default().push(use_of));
                let held = runs.len();
                runs.extend(
                    (self.runs(used, stored))
                        .map(|(at, accessor)| (at, (edge, Parts::of(Some(accessor))))),
                );
                let runs_none = (runs.len() == held).then_some(used);
                let accessors = runs[held..].iter().map(|&(accessor, _)| accessor);
                (accessors.chain(runs_none))
                    .for_each(|used| keep_stronger(&mut best, site_of(used), edge));
            }
        }
        if ambiguous > 0 {
            self.ambiguous.insert(name, ambiguous);
        }
        if !listed.is_empty() {
            self.ambiguous_sites.entry(name).or_default().extend(listed);
        }
        if among_members {
            self.ambiguous_members.insert(name);
        }
        if !unbound_files.is_empty() {
            unbound_files.sort_unstable();
            unbound_files.dedup();
            self.unbound_use_files.insert(name, unbound_files);
        }
        for ((used, _, _, access), edge) in best {
            self.uses.entry(used).or_default().push((edge, access));
        }
        for (accessor, run) in runs {
            self.accessor_runs.entry(accessor).or_default().push(run);
        }
    }

    // constraint: the strongest edge of a symbol comes first, for [`Edge::merge`] clears `in_closure` on a weaker
    // one, which then outranks a stronger one inside a closure that would come after it
    fn sort(&self, edges: &mut [Edge]) {
        edges.sort_unstable_by_key(|edge| {
            let file = self.graph.path_rank(edge.far.file);
            (file, edge.far.index, Reverse(edge.rank()))
        });
    }

    fn walk(&mut self, state: WalkState, edges_of: EdgesOf<'g>) -> Walk<'g> {
        let graph = self.graph;
        let (root, limits) = (state.root, state.limits);
        let mut reached = Vec::new();
        self.unbound_limit = limits.unbound;
        let left_out = self.reach(state, edges_of, |edge, depth| {
            reached.push(edge.reached(graph, depth));
        });
        let self_call = left_out.self_call;
        let dropped = self_call.is_some_and(|edge| edge.confidence < limits.min_confidence);
        Walk {
            root: graph.definition_at(root),
            passed_over: 0,
            candidates: Vec::new(),
            reached,
            truncated: left_out.truncated,
            turned_away: left_out.turned_away,
            whole_depth: left_out.whole_depth,
            unexpanded: left_out.unexpanded,
            below_confidence: left_out.below_confidence + usize::from(dropped),
            unresolved: self.unresolved,
            unbound: std::mem::take(&mut self.unbound),
            ambiguous: 0,
            not_included: 0,
            ambiguous_other_arity: 0,
            ambiguous_sites: Vec::new(),
            file_scope: Vec::new(),
            self_call: self_call.filter(|_| !dropped).map(|edge| SelfCall {
                confidence: edge.confidence,
                line: edge.line,
            }),
            local_value: graph.is_local_value(root),
            value_reads: 0,
            accessor: false,
        }
    }

    pub(crate) fn reach(
        &mut self,
        mut state: WalkState,
        edges_of: EdgesOf<'g>,
        mut visit: impl FnMut(Edge, u32),
    ) -> LeftOut {
        while let Some((current, parts, depth)) = state.queue.pop_front() {
            if depth >= state.limits.depth {
                state.leave(current);
                continue;
            }
            let canonical = self.cascade.canonical(current);
            if let Some(expanded) = &mut self.expanded
                && state.expands_first(current)
            {
                expanded.push((canonical, depth));
            }
            let edges = edges_of(self, canonical, parts);
            state.take(&edges, depth + 1, &mut visit);
            if state.left_out.truncated {
                state.left_out.whole_depth = state.left_out.whole_depth.min(depth);
            }
            if state.left_out.truncated && state.kept.is_empty() {
                state.leave_queued();
            }
        }
        state.left_out
    }

    fn path(&mut self, start: SymbolAt, target: SymbolAt, limits: Limits) -> CallPath<'g> {
        let mut search = PathSearch {
            start,
            limits,
            steps: vec![Step {
                at: target,
                parts: Parts::ALL,
                depth: 0,
                toward: None,
            }],
            taken: HashMap::default(),
            turned_away: 0,
            at_depth_bound: 0,
            below_confidence: 0,
        };
        search.taken.insert(target, (Parts::ALL, 0));
        let mut next = 0;
        let mut end = if start == target {
            PathEnd::Found
        } else {
            PathEnd::Exhausted
        };

        while end == PathEnd::Exhausted
            && let Some(&Step {
                at, parts, depth, ..
            }) = search.steps.get(next)
            && depth < limits.depth
        {
            let indirect = self.indirect_callers(at, parts);
            let edges = self.with_dispatched((at, parts), indirect);
            end = search.take(&self.cascade, (next, depth + 1), &edges);
            next += 1;
        }
        let reach = (end == PathEnd::Exhausted && limits.unbound > 0)
            .then(|| self.reach_from(start, limits));
        let callers = (end == PathEnd::Exhausted).then(|| search.taken.len() - 1);

        CallPath {
            from: self.graph.definition_at(start),
            to: self.graph.definition_at(target),
            hops: search.hops(self.graph, end),
            found: end == PathEnd::Found,
            truncated: end == PathEnd::Truncated,
            turned_away: search.turned_away,
            at_depth_bound: search.at_depth_bound,
            below_confidence: search.below_confidence,
            passed_over: (0, 0),
            candidates: (Vec::new(), Vec::new()),
            reach,
            callers,
        }
    }

    fn reach_from(&mut self, start: SymbolAt, limits: Limits) -> Reach<'g> {
        self.unbound_limit = limits.unbound;
        self.lists_undispatched = true;
        let mut symbols = 0;
        let left_out = self.reach(
            WalkState::new(start, limits),
            Calls::walked_callees,
            |_, _| {
                symbols += 1;
            },
        );
        Reach {
            symbols,
            truncated: left_out.truncated,
            unresolved: self.unresolved,
            unbound: std::mem::take(&mut self.unbound),
            undispatched: std::mem::take(&mut self.undispatched),
        }
    }
}

pub(crate) struct WalkState {
    root: SymbolAt,
    limits: Limits,
    left_out: LeftOut,
    visited: HashMap<SymbolAt, Visit, FixedState>,
    /// The parts of each symbol's code whose calls the walk still has to take, and how many calls away it reached them.
    queue: VecDeque<(SymbolAt, Parts, u32)>,
    kept: HashSet<SymbolAt, FixedState>,
}

/// What a walk holds of a symbol it reached: a property can be reached through one accessor and, further out, through
/// the other.
#[derive(Debug, Clone, Copy)]
struct Visit {
    /// The parts of its code the walk took or queued.
    parts: Parts,
    expanded: bool,
    left: bool,
}

impl Visit {
    const fn of(parts: Parts) -> Self {
        Self {
            parts,
            expanded: false,
            left: false,
        }
    }
}

impl WalkState {
    pub(crate) fn new(root: SymbolAt, limits: Limits) -> Self {
        let mut visited = HashMap::default();
        visited.insert(root, Visit::of(Parts::ALL));
        Self {
            root,
            limits,
            left_out: LeftOut {
                whole_depth: limits.depth,
                ..LeftOut::default()
            },
            visited,
            queue: VecDeque::from([(root, Parts::ALL, 0)]),
            kept: HashSet::default(),
        }
    }

    /// This walk, keeping room under the symbol cap for each of `kept` until it reaches them.
    fn keeping(self, kept: HashSet<SymbolAt, FixedState>) -> Self {
        Self { kept, ..self }
    }

    /// Whether the walk takes the calls of `at` for the first time.
    fn expands_first(&mut self, at: SymbolAt) -> bool {
        (self.visited.get_mut(&at))
            .is_some_and(|visit| !std::mem::replace(&mut visit.expanded, true))
    }

    /// Counts `at` once among the symbols some of whose calls the walk does not follow.
    fn leave(&mut self, at: SymbolAt) {
        if let Some(visit) = self.visited.get_mut(&at)
            && !std::mem::replace(&mut visit.left, true)
        {
            self.left_out.unexpanded += 1;
        }
    }

    fn leave_queued(&mut self) {
        for (at, ..) in std::mem::take(&mut self.queue) {
            self.leave(at);
        }
    }

    /// Queues the parts of `edge.far` the edge reaches and no edge before it did, which `reached` holds.
    fn take_further(&mut self, edge: Edge, reached: Visit, depth: u32) {
        let further = edge.parts.without(reached.parts);
        if further.is_empty() || edge.confidence < self.limits.min_confidence {
            return;
        }
        let parts = reached.parts.with(further);
        self.visited.insert(edge.far, Visit { parts, ..reached });
        self.queue.push_back((edge.far, further, depth));
    }

    fn take(&mut self, edges: &[Edge], depth: u32, visit: &mut impl FnMut(Edge, u32)) {
        for &edge in edges {
            // constraint: the root, at a depth of 0, is the one symbol whose edges are taken at a depth of 1
            if depth == 1 && edge.far == self.root {
                self.left_out.self_call = Some(edge);
                continue;
            }
            if let Some(&reached) = self.visited.get(&edge.far) {
                self.take_further(edge, reached, depth);
                continue;
            }
            if edge.confidence < self.limits.min_confidence {
                self.left_out.below_confidence += 1;
                continue;
            }
            let kept = self.kept.remove(&edge.far);
            let taken = self.visited.len() - self.left_out.turned_away;
            if !kept
                && self.limits.max_symbols > 0
                && taken + self.kept.len() >= self.limits.max_symbols
            {
                self.left_out.truncated = true;
                self.left_out.turned_away += 1;
                // constraint: a symbol turned away stays visited, so the cap counts it once and taken stays exact, and
                // in every part, so no later edge queues it
                self.visited.insert(edge.far, Visit::of(Parts::ALL));
                continue;
            }
            self.visited.insert(edge.far, Visit::of(edge.parts));
            self.queue.push_back((edge.far, edge.parts, depth));
            visit(edge, depth);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PathEnd {
    Found,
    Truncated,
    Exhausted,
}

/// A symbol a search over callers reached, in the parts of its code that call the step it goes `toward`, by its place
/// in [`PathSearch::steps`], through the edge beside it; the search's target goes toward none.
struct Step {
    at: SymbolAt,
    parts: Parts,
    depth: u32,
    toward: Option<(usize, Edge)>,
}

struct PathSearch {
    start: SymbolAt,
    limits: Limits,
    /// The steps in the order the search reached them, which is the order it looks at their callers in.
    steps: Vec<Step>,
    /// The parts of its code each symbol is a step in, and the depth of the last such step.
    taken: HashMap<SymbolAt, (Parts, u32), FixedState>,
    turned_away: usize,
    at_depth_bound: usize,
    below_confidence: usize,
}

impl PathSearch {
    fn take(
        &mut self,
        cascade: &Cascade<'_>,
        (nearer_the_end, depth): (usize, u32),
        edges: &[Edge],
    ) -> PathEnd {
        let is_taken = |search: &Self, edge: &Edge| {
            !search.taken.contains_key(&cascade.canonical(edge.far))
                && edge.confidence >= search.limits.min_confidence
        };
        for (at, &edge) in edges.iter().enumerate() {
            let reached = cascade.canonical(edge.far);
            let step = |parts| Step {
                at: reached,
                parts,
                depth,
                toward: Some((nearer_the_end, edge)),
            };
            if let Some(&taken) = self.taken.get(&reached) {
                self.take_further((step(edge.parts), edge.confidence), taken);
                continue;
            }
            if edge.confidence < self.limits.min_confidence {
                self.below_confidence += 1;
                continue;
            }
            if self.limits.max_symbols > 0 && self.taken.len() >= self.limits.max_symbols {
                self.turned_away = 1 + edges[at + 1..]
                    .iter()
                    .filter(|edge| is_taken(self, edge))
                    .count();
                return PathEnd::Truncated;
            }
            self.taken.insert(reached, (edge.parts, depth));
            self.steps.push(step(edge.parts));
            if reached == self.start {
                return PathEnd::Found;
            }
            self.at_depth_bound += usize::from(depth >= self.limits.depth);
        }
        PathEnd::Exhausted
    }

    /// Takes the parts of `step` that `taken`, those of the steps into its symbol before it, does not hold, if there
    /// are any and the search follows an edge of `confidence`. The last of those steps was `last` calls away, so a
    /// symbol that stood at the depth bound is counted there already.
    fn take_further(&mut self, (step, confidence): (Step, u8), (taken, last): (Parts, u32)) {
        let parts = step.parts.without(taken);
        if parts.is_empty() || confidence < self.limits.min_confidence {
            return;
        }
        self.taken.insert(step.at, (taken.with(parts), step.depth));
        self.at_depth_bound +=
            usize::from(last < self.limits.depth && step.depth >= self.limits.depth);
        self.steps.push(Step { parts, ..step });
    }

    fn hops<'g>(&self, graph: &'g Graph, end: PathEnd) -> Vec<Reached<'g>> {
        let mut hops = Vec::new();
        let mut step = self.steps.last().filter(|_| end == PathEnd::Found);
        while let Some(&Step {
            at,
            toward: Some((nearer, edge)),
            ..
        }) = step
        {
            hops.push(Reached {
                symbol: graph.definition_at(at),
                ..edge.reached(graph, narrow(hops.len()))
            });
            step = self.steps.get(nearer);
        }
        hops
    }
}

/// The most confident assignment of each symbol in each file that assigns it.
type Assignments = HashMap<(SymbolAt, u32), u8, FixedState>;

/// A function assigned to a field, or a field a function is assigned to, with how sure the assignment's two uses are
/// and the file that assigns it.
#[derive(Debug, Clone, Copy)]
struct Assigned {
    at: SymbolAt,
    confidence: u8,
    file: u32,
}

impl Assigned {
    fn listed(found: Assignments) -> Vec<Self> {
        (found.into_iter())
            .map(|((at, file), confidence)| Self {
                at,
                confidence,
                file,
            })
            .collect()
    }
}

/// Whether a symbol of `kind` is a function or a method, which a value of function type can hold.
const fn is_function_value(kind: SymbolKind) -> bool {
    matches!(kind, SymbolKind::Function | SymbolKind::Method)
}
