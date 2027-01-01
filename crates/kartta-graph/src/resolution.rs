use rayon::prelude::{ParallelIterator, ParallelSlice};

use crate::graph::{Definition, Graph, narrow};
use crate::resolve::{Call, Cascade};
use crate::stored::{Entry, Site, SymbolAt};

/// Why a call binds no definition the graph holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Miss {
    /// The receiver, or the callee of a bare call that the caller's file does not answer where a package is not a
    /// directory, names an import of a module outside the repository, so the call reaches code the graph does not hold.
    ExternalImport,
    /// The receiver names an import of a directory the graph holds, whose code outside its tests exports no callable of
    /// the name, or, under [`ModuleMembers::Reached`](kartta_lang::ModuleMembers::Reached), of a module that holds
    /// none, or whose included files hold several, where the name alone would bind a definition.
    NotExported,
    /// No definition the graph holds has the name as the call writes it, or the one a qualified name in the language's
    /// library namespace binds is in a file the caller's file does not reach: a builtin, or code outside the graph.
    Undefined,
    /// Definitions of the name exist, and the call can bind none of them: a field, a value where calls bind no value,
    /// a definition local to another body, a member of an owner the call does not reach, a member of another class
    /// than the one outside the graph that the receiver names, or, for a call from outside test code, a test definition
    /// that is the one callable of the name.
    NotAdmitted,
    /// One callable has the name, and where includes paste text, no include of the caller's file, or of a file that
    /// includes it, reaches that callable. Answers and counts write it as [`NotAdmitted`](Self::NotAdmitted).
    NotIncluded,
    /// Several definitions of the name may be meant, and neither scope nor nearness picks one, or, for a call from
    /// outside test code, nearness picks a test definition, or, on a value of a type outside the graph, the file sees
    /// an extension function of another such type, which may be above it.
    Ambiguous,
    /// The graph stopped reading the receiver at a bound, so nothing is known of what the call reaches: a cycle of
    /// declarations, which a compiler refuses, or a valid chain longer than the graph follows.
    PastBound,
}

impl Miss {
    /// The word for the miss in an answer: `external_import`, `not_exported`, `undefined`, `not_admitted`, `ambiguous`
    /// or `past_bound`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ExternalImport => "external_import",
            Self::NotExported => "not_exported",
            Self::Undefined => "undefined",
            Self::NotAdmitted | Self::NotIncluded => "not_admitted",
            Self::Ambiguous => "ambiguous",
            Self::PastBound => "past_bound",
        }
    }
}

/// The call sites that bound no definition, by reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub struct Misses {
    /// The sites [`Miss::ExternalImport`] names.
    pub external_import: usize,
    /// The sites [`Miss::NotExported`] names.
    pub not_exported: usize,
    /// The sites [`Miss::Undefined`] names.
    pub undefined: usize,
    /// The sites [`Miss::NotAdmitted`] and [`Miss::NotIncluded`] name.
    pub not_admitted: usize,
    /// The sites [`Miss::Ambiguous`] names.
    pub ambiguous: usize,
    /// The sites [`Miss::PastBound`] names.
    pub past_bound: usize,
    /// Of the undefined and the not-admitted sites, those made through any receiver, one that names an import
    /// included: most often a call of a member of a value whose type the graph does not define, a library's.
    pub through_a_receiver: usize,
}

impl Misses {
    const fn add(&mut self, miss: Miss, call: &Call) {
        let count = match miss {
            Miss::ExternalImport => &mut self.external_import,
            Miss::NotExported => &mut self.not_exported,
            Miss::Undefined => &mut self.undefined,
            Miss::NotAdmitted | Miss::NotIncluded => &mut self.not_admitted,
            Miss::Ambiguous => &mut self.ambiguous,
            Miss::PastBound => &mut self.past_bound,
        };
        *count += 1;
        if matches!(
            miss,
            Miss::Undefined | Miss::NotAdmitted | Miss::NotIncluded
        ) && call.receiver.is_some()
        {
            self.through_a_receiver += 1;
        }
    }

    const fn merge(&mut self, other: &Self) {
        self.external_import += other.external_import;
        self.not_exported += other.not_exported;
        self.undefined += other.undefined;
        self.not_admitted += other.not_admitted;
        self.ambiguous += other.ambiguous;
        self.past_bound += other.past_bound;
        self.through_a_receiver += other.through_a_receiver;
    }
}

/// A call site that bound no definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Unbound<'g> {
    /// The definition whose body makes the call.
    pub caller: Definition<'g>,
    /// The one-based line of the call.
    pub line: u32,
    /// The callee as the call writes it, without the separator that starts a call written from the root, or the full
    /// name from the root where the language's [`FreeFunctions`](kartta_lang::FreeFunctions) reads one.
    pub callee: &'g str,
    /// The receiver the cascade binds the call through, as the extraction spells it under the language's
    /// [`Receivers`](kartta_lang::Receivers) convention: where receivers are
    /// [`TypePaths`](kartta_lang::Receivers::TypePaths), as Go's are, the package a qualified call names, `os` for
    /// `os.Getenv()`, or else the type path of the receiver's value, `T` for `t.M()` on a `t T` and `T()` for
    /// `T(s).M()`, a type a body declares spelled `{n}` by the index of its symbol in the file, empty where the walk
    /// knows no type; otherwise the receiver as the convention spells what the call writes. A path of calls or a field
    /// the language spells for the cascade to follow is read as the owner it reaches, and a union the cascade picks no
    /// type of as the names of its types, `Project | Task`, or as empty where the walk cannot name one of them and none
    /// declares the member, or, where its only name comes from an import of code outside the graph, as the name that
    /// import binds, `Remote` for `Remote.Held`. `None` for a call with none.
    pub receiver: Option<&'g str>,
    /// Why it bound none.
    pub miss: Miss,
}

impl<'g> Unbound<'g> {
    pub(crate) fn new(graph: &'g Graph, call: &Call, miss: Miss) -> Self {
        Self {
            caller: graph.definition_at(call.caller_at()),
            line: call.line,
            callee: graph
                .strings
                .resolve(call.written_callee.unwrap_or(call.callee)),
            receiver: call
                .shown_receiver()
                .map(|receiver| graph.strings.resolve(receiver))
                .map(|spelled| spelled.trim_start_matches(['|', ' '])),
            miss,
        }
    }
}

/// A call site inside a definition, and what it binds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct CallSite<'g> {
    /// The definition whose body makes the call.
    pub caller: Definition<'g>,
    /// The one-based line of the call.
    pub line: u32,
    /// The callee as the call writes it, without the separator that starts a call written from the root, or the full
    /// name from the root where the language's [`FreeFunctions`](kartta_lang::FreeFunctions) reads one.
    pub callee: &'g str,
    /// The receiver as the extraction spells it under the language's [`Receivers`](kartta_lang::Receivers)
    /// convention, a path of calls or of fields or a union as written, a receiver on a class without the separator
    /// after the class; empty where the extraction spells none, as for Rust's `self.index.inner.go()`. `None` for a
    /// bare call: a local call, and a bare call the extraction spells with the bodies a library pastes around it.
    pub receiver: Option<&'g str>,
    /// The definition the call binds, a declaration as the definition it links to, with the
    /// [`confidence`](crate::confidence) of the tier that bound it, or why it bound none. The twins a language's
    /// conventions bind beside that definition are not listed.
    pub binding: Result<(Definition<'g>, u8), Miss>,
}

/// How a graph's call sites bind, every one of them resolved.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Resolution<'g> {
    /// The call sites resolved: every call and every local call inside a definition, but for the constructor's call of
    /// a construction of a class outside the graph, whose call of the class is the site.
    pub sites: usize,
    /// The sites that bound a definition, by the [`confidence`](crate::confidence) of the tier that bound them, the
    /// surest first, every confidence no site bound at left out.
    pub bound: Vec<(u8, usize)>,
    /// The pairs of a caller and the definition it calls, each pair once, a declaration counting as the definition it
    /// links to.
    pub edges: usize,
    /// The sites that bound none, by reason.
    pub misses: Misses,
    /// Sites that bound none, in path order and within a file, its calls by name before its local calls, each in the
    /// order of the definitions that make them, at most the query's limit.
    pub unbound: Vec<Unbound<'g>>,
    /// The sites that bound none and that `unbound` does not list.
    pub unlisted: usize,
}

impl Graph {
    /// Resolves every call site the graph holds, and answers how they bind: by the confidence of the tier that bound
    /// each, by the reason each of the others bound none, and how many caller and callee pairs they make. At most
    /// `limit` of the sites that bound none are listed; 0 answers the counts alone.
    ///
    /// The graph resolves calls only when a query asks, so this one costs what resolving every call costs: it runs in
    /// parallel on the rayon pool it is called on, each task resolving a run of files with a memo of its own, and takes
    /// about 0.3 s for 2.7 million call sites on 18 threads. A call or a use made outside every definition is not a
    /// site and is not resolved.
    #[must_use]
    pub fn resolution(&self, limit: usize) -> Resolution<'_> {
        let mut slots: Vec<u32> = self.file_slots().collect();
        if limit > 0 {
            slots.sort_unstable_by_key(|&slot| self.path_rank(slot));
        }
        let runs = rayon::current_num_threads().saturating_mul(RUNS_PER_THREAD);
        let tally = slots
            .par_chunks(slots.len().div_ceil(runs).max(1))
            .map(|run| {
                let mut tally = Tally::new(self, limit);
                tally.files(run);
                tally
            })
            .reduce(|| Tally::new(self, limit), Tally::merge);
        let listed = tally.unbound.len();
        let missed = tally.missed();
        Resolution {
            sites: tally.bound.iter().sum::<usize>() + missed,
            bound: tally
                .bound
                .iter()
                .enumerate()
                .rev()
                .filter(|&(_, &count)| count > 0)
                .map(|(confidence, &count)| (narrow_confidence(confidence), count))
                .collect(),
            edges: tally.edges,
            misses: tally.misses,
            unbound: tally.unbound,
            unlisted: missed - listed,
        }
    }

    /// The call sites the definitions of the file at `path` make, each resolved as [`resolution`](Self::resolution)
    /// resolves it, in the order it lists a file's unbound sites; `None` when the graph does not hold the file. A call
    /// made outside every definition is no site, and neither is a construction that calls nothing or the constructor's
    /// call of a class outside the graph, whose call of the class is the site.
    ///
    /// Each call resolves the file's calls through a memo of its own, which no later call reuses.
    #[must_use]
    pub fn call_sites(&self, path: &str) -> Option<Vec<CallSite<'_>>> {
        let slot = self.slot_of(self.strings.get(path)?)?;
        let file = self.file(slot);
        let calls = (0..file.calls.len()).map(|index| Entry::Call(narrow(index)));
        let local_calls = (0..file.local_calls.len()).map(|index| Entry::LocalCall(narrow(index)));
        let cascade = Cascade::new(self);
        let sites = calls.chain(local_calls).filter_map(|entry| {
            let site = Site::new(slot, entry);
            let call = cascade.call(site);
            let binding = match cascade.resolve_call(&call) {
                Ok(None) => return None,
                Ok(Some((callee, confidence))) => {
                    Ok((self.definition_at(cascade.canonical(callee)), confidence))
                }
                Err(_) if cascade.constructs_outside_the_graph(site, &call) => return None,
                Err(miss) => Err(miss),
            };
            Some(CallSite {
                caller: self.definition_at(call.caller_at()),
                line: call.line,
                callee: self
                    .strings
                    .resolve(call.written_callee.unwrap_or(call.callee)),
                receiver: match entry {
                    Entry::Call(index) => call.receiver.and(file.calls[index as usize].receiver),
                    Entry::LocalCall(_) => None,
                }
                .map(|receiver| self.strings.resolve(receiver)),
                binding,
            })
        });
        Some(sites.collect())
    }
}

const RUNS_PER_THREAD: usize = 4;

const CONFIDENCES: usize = 101;

struct Tally<'g> {
    graph: &'g Graph,
    limit: usize,
    bound: [usize; CONFIDENCES],
    edges: usize,
    misses: Misses,
    unbound: Vec<Unbound<'g>>,
}

impl<'g> Tally<'g> {
    fn new(graph: &'g Graph, limit: usize) -> Self {
        Self {
            graph,
            limit,
            bound: [0; CONFIDENCES],
            edges: 0,
            misses: Misses::default(),
            unbound: Vec::new(),
        }
    }

    const fn missed(&self) -> usize {
        let misses = &self.misses;
        misses.external_import
            + misses.not_exported
            + misses.undefined
            + misses.not_admitted
            + misses.ambiguous
            + misses.past_bound
    }

    fn files(&mut self, run: &[u32]) {
        let cascade = Cascade::new(self.graph);
        let mut pairs = Vec::new();
        for &slot in run {
            self.file(&cascade, slot, &mut pairs);
            pairs.sort_unstable();
            pairs.dedup();
            self.edges += pairs.len();
            pairs.clear();
        }
    }

    fn file(&mut self, cascade: &Cascade<'g>, slot: u32, pairs: &mut Vec<(u32, SymbolAt)>) {
        let file = self.graph.file(slot);
        let calls = (0..file.calls.len()).map(|index| Entry::Call(narrow(index)));
        let local_calls = (0..file.local_calls.len()).map(|index| Entry::LocalCall(narrow(index)));
        for entry in calls.chain(local_calls) {
            let site = Site::new(slot, entry);
            let call = cascade.call(site);
            match cascade.resolve_call(&call) {
                Ok(None) => {}
                Ok(Some((callee, confidence))) => {
                    self.bound[usize::from(confidence)] += 1;
                    pairs.push((call.caller, cascade.canonical(callee)));
                    let twins = cascade.twins(&call, (callee, confidence)).0;
                    pairs.extend(twins.into_iter().map(|twin| (call.caller, twin)));
                }
                Err(_) if cascade.constructs_outside_the_graph(site, &call) => {}
                Err(miss) => self.miss(miss, &call),
            }
        }
    }

    fn miss(&mut self, miss: Miss, call: &Call) {
        self.misses.add(miss, call);
        if self.unbound.len() < self.limit {
            self.unbound.push(Unbound::new(self.graph, call, miss));
        }
    }

    // constraint: rayon's reduce over an indexed iterator hands each merge the tally of earlier runs first, so the
    // unbound sites a merge keeps are the first in path order
    fn merge(mut self, mut other: Self) -> Self {
        for (held, more) in self.bound.iter_mut().zip(other.bound) {
            *held += more;
        }
        self.edges += other.edges;
        self.misses.merge(&other.misses);
        let room = self.limit - self.unbound.len();
        other.unbound.truncate(room);
        self.unbound.append(&mut other.unbound);
        self
    }
}

#[expect(
    clippy::expect_used,
    reason = "a confidence is at most 100, the size of the tally less one"
)]
fn narrow_confidence(confidence: usize) -> u8 {
    u8::try_from(confidence).expect("a confidence fits a byte")
}
