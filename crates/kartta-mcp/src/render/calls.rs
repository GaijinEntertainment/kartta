use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap};
use std::iter;
use std::ops::Range;

use kartta::confidence::Certainty;
use kartta::{
    Ambiguous, CallPath, Candidate, Conventions, Definition, DirectCalls, Engine, EngineChange,
    FileScope, Hotspot, Reach, Reached, Reference, References, Seed, Segment, SegmentSymbol,
    Selector, SelfCall, SymbolFlags, SymbolKind, Unbound, Walk,
};

use super::{
    Asked, Graphless, LIMIT_CUT, NameMiss, Unbuilt, candidate, candidates_cut, edge_role,
    empty_languages_note, file_element, fixed_cut, flat, kind, lines, missed, named, noted,
    one_or_two, qn, records_no_type_use, role, span, top_level_users, twin_line,
    unrecorded_definition_notes, unrecorded_uses, unresolved, uses_it,
};
use crate::diff::UnmatchedHunks;
use crate::llmxml::Element;

/// How many of a changed symbol's direct callers, or of their directories, an `impact_of_change` answer lists.
const SEED_CALLERS: usize = 10;

/// The blind spot of a method's sites.
const METHOD_NOTE: &str = "a call through a value of the owner's type resolves only where the graph can name that \
                           type, so some of those calls can be missing";

/// What a type's sites leave out in a family whose graph records no use of a type, after the name of that graph.
const NO_TYPE_USES: &str = "graph records no use of a type where code names it as one, such as a declaration, a \
                            signature, a generic argument or an import";

/// What a field's sites leave out in a family that records some field accesses, where it leaves out more than the
/// `ambiguous` count says.
const PARTIAL_DATA_ACCESS: &[(&str, &str)] = &[
    (
        "cpp",
        "a member access on a value whose type the graph cannot name binds only where one field of the name is in the \
         file or the files it includes; ambiguous counts the rest",
    ),
    (
        "dshl",
        "the dshl graph records only some uses of a field: one by the bare name, as in a method of its struct or in a \
         shader, binds nothing, and ambiguous counts only some of the others it misses; grep finds the rest",
    ),
    (
        "jsts",
        "a member access on a value whose declaration spells no one type binds nothing; ambiguous counts those",
    ),
    (
        "python",
        "an attribute of a value whose class the extraction cannot name binds only where one field of the name is in \
         its own file; ambiguous counts the rest",
    ),
    (
        "quirrel",
        "a field is recorded only where a method of its owner or of a class below it, or an unnamed function value \
         there with .bindenv(this), names it this.x, so its uses on another value, v.x, in any other function value, \
         by a computed key and as a call, this.x(), are missing from this answer",
    ),
];

/// What a `find_call_path` call asked, as its answer echoes it, with the reading of each end that selects nothing as
/// written.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PathAsk<'a> {
    pub(crate) from: &'a str,
    pub(crate) from_read_as: Option<&'a str>,
    pub(crate) to: &'a str,
    pub(crate) to_read_as: Option<&'a str>,
    pub(crate) languages: Option<&'a str>,
    pub(crate) hops: u32,
    /// The languages a filtered build holds, as [`crate::state::Indexed::languages`] echoes them.
    pub(crate) built: Option<&'a str>,
}

/// The `<candidate>` records of the symbols a name also selects, each with what `ranked` adds of the count it ranked
/// by, and the line that names the call listing the rest of `family`'s graph when they are fewer than the
/// `passed_over` symbols. Before that line stands the [`twin_line`] of `root`.
fn candidates(
    candidates: &[Candidate<'_>],
    ranked: impl Fn(Element, &Candidate<'_>) -> Element,
    (root, passed_over): (&Definition<'_>, usize),
    family: &str,
) -> Vec<String> {
    candidates
        .iter()
        .map(|listed| ranked(candidate(&listed.symbol), listed).close())
        .chain(twin_line(root, candidates).map(str::to_owned))
        .chain(candidates_cut(
            passed_over > candidates.len(),
            passed_over + 1,
            "this name",
            Some(family),
        ))
        .collect()
}

/// A references `<candidate>` with its sites, the count it ranked by, and the uses of its kind that the graph of
/// `family` under `conventions` leaves out of that count.
fn sites_count(
    family: &str,
    conventions: &Conventions,
) -> impl Fn(Element, &Candidate<'_>) -> Element {
    |element, listed| {
        element.attr("sites", listed.count).optional(
            "unrecorded",
            unrecorded_uses((family, conventions), listed.symbol.kind),
        )
    }
}

/// A walk's `<candidate>` with its callers, the count it ranked by.
fn callers_count(element: Element, listed: &Candidate<'_>) -> Element {
    element.attr("callers", listed.count)
}

/// A caller, a callee or a hop: where the symbol is defined, its role, how surely its call binds.
fn edge(tag: &'static str, reached: &Reached<'_>) -> Element {
    let symbol = &reached.symbol;
    named(tag, symbol)
        .attr("loc", span(symbol))
        .attr("role", edge_role(symbol.flags))
        .optional("confidence", Certainty::of(reached.confidence).mark())
        .optional(
            "through",
            reached.through.map(|parent| parent.qualified_name),
        )
        .optional("through_outside", reached.through_outside)
        .flag("in_closure", reached.in_closure)
}

/// The `find_call_path` answer: one `<match>` per family graph both names select a symbol in. With none, each end
/// that selects no symbol in any graph searched lists what its name matches instead, under its own `<from>` or
/// `<to>`, and ends that both select name the families each selects in, `selected_in` of from and of to.
pub(crate) fn call_path(
    ask: &PathAsk<'_>,
    paths: &[(&str, CallPath<'_>)],
    selected_in: &[Vec<&str>; 2],
    missed_ends: &[(&'static str, Selector<'_>, NameMiss<'_>)],
) -> String {
    let element = Element::new("call_path")
        .attr("from", ask.from)
        .optional("from_read_as", ask.from_read_as)
        .attr("to", ask.to)
        .optional("to_read_as", ask.to_read_as)
        .optional("languages", ask.languages)
        .attr("total", paths.len());
    if paths.is_empty() {
        if let Some(note) = empty_languages_note(ask.languages) {
            return element.inline(note);
        }
        if missed_ends.is_empty() {
            let [from, to] = selected_in;
            return element.inline(&format!(
                "no graph holds both a symbol from selects and one to selects: from selects in {}, to in {} - a call \
                 path runs inside one language's graph; find_symbols can pin the exact names",
                from.join(", "),
                to.join(", ")
            ));
        }
        let notes = unrecorded_definition_notes(
            missed_ends
                .iter()
                .flat_map(|(.., miss)| &miss.unrecorded_definitions),
        );
        return element.children(
            (missed_ends.iter())
                .map(|&(end, selector, ref miss)| {
                    let parameters = format!("{end}_");
                    let asked = Asked {
                        end: &parameters,
                        selector,
                        built: ask.built,
                        notes: &[],
                    };
                    unresolved(Element::new(end), ask.languages, asked, &miss.unmatched)
                })
                .chain(notes),
        );
    }
    element.children(
        paths
            .iter()
            .map(|(family, path)| path_match(ask, family, path)),
    )
}

fn path_match(ask: &PathAsk<'_>, family: &str, path: &CallPath<'_>) -> String {
    let (passed_over_from, passed_over_to) = path.passed_over;
    let element = Element::new("match")
        .attr("lang", family)
        .attr("from", path.from.qualified_name)
        .attr("from_loc", span(&path.from))
        .attr("to", path.to.qualified_name)
        .attr("to_loc", span(&path.to))
        .optional("hops", path.found.then_some(path.hops.len()))
        .attr("max_hops", ask.hops)
        .count("turned_away", path.turned_away)
        .count("at_hops_bound", path.at_depth_bound)
        .count("below_confidence", path.below_confidence)
        .count("passed_over_from", passed_over_from)
        .count("passed_over_to", passed_over_to);
    let (from_candidates, to_candidates) = &path.candidates;
    let ends = [
        (
            "from",
            "the from name",
            &path.from,
            from_candidates,
            passed_over_from,
        ),
        ("to", "the to name", &path.to, to_candidates, passed_over_to),
    ];
    let passed_over: Vec<String> = ends
        .into_iter()
        .flat_map(|(end, name, answered, listed, passed_over)| {
            listed
                .iter()
                .map(move |listed| {
                    candidate(&listed.symbol)
                        .attr("end", end)
                        .attr("callers", listed.count)
                        .close()
                })
                .chain(twin_line(answered, listed).map(str::to_owned))
                .chain(candidates_cut(
                    passed_over > listed.len(),
                    passed_over + 1,
                    name,
                    Some(family),
                ))
        })
        .collect();
    let picked_only = if passed_over_from + passed_over_to == 0 {
        ""
    } else {
        "; only from_loc to to_loc was searched - from_path_prefix and from_line, or to_path_prefix and to_line, \
         pick a candidate"
    };
    if !path.found && path.truncated {
        let text = format!(
            "the node cap stopped the search before it covered {} calls, so a chain can still exist in the graph - a \
             smaller hops value or a higher min_confidence narrows the search{picked_only}",
            ask.hops
        );
        return noted(element.attr("found", false), &text, passed_over);
    }
    if !path.found {
        return path_miss(ask, element, path, (picked_only, passed_over));
    }
    let hops = path
        .hops
        .iter()
        .map(|hop| edge("ref", hop).attr("at", hop.line).close());
    element.children(hops.chain(passed_over))
}

/// The `<match>` of a call path's miss the cap did not stop: the note of the search, then, where the walk over
/// `from`'s callees ran, what it reached and each call it could not follow; then the candidates `passed_over` and the
/// `picked_only` note that names them.
fn path_miss(
    ask: &PathAsk<'_>,
    element: Element,
    path: &CallPath<'_>,
    (picked_only, passed_over): (&str, Vec<String>),
) -> String {
    let none = format!("no call chain within {} calls", ask.hops);
    let text = if path.below_confidence > 0 {
        below_the_floor(
            &none,
            path.below_confidence,
            ("caller binds", "callers bind"),
        )
    } else if path.reach.is_none() {
        format!(
            "{none} - the graph misses dynamic and unresolved calls, so this does not show that the code holds none"
        )
    } else {
        none
    };
    let Some(reach) = &path.reach else {
        return noted(
            element.attr("found", false),
            &format!("{text}{picked_only}"),
            passed_over,
        );
    };
    let listed = reach.unbound.len() + reach.undispatched.len();
    let shown = if listed < reach.unresolved { listed } else { 0 };
    let element = element
        .optional("callers", path.callers.filter(|&callers| callers > 0))
        .count("callees", reach.symbols)
        .count("unresolved", reach.unresolved)
        .count("unresolved_shown", shown)
        .attr("found", false);
    let records = unfollowed_records(reach, &path.from, shown > 0);
    let text = format!("{text}{}{picked_only}", reach_note(reach, ask.hops));
    noted(element, &text, records.chain(passed_over).collect())
}

/// What a call path's miss says of the walk over `from`'s callees within `hops` calls, after the note of the search:
/// the cap that stopped the walk, then what its records are, or that every call the graph records along it binds.
fn reach_note(reach: &Reach<'_>, hops: u32) -> String {
    let stopped = if reach.truncated {
        "; the node cap stopped the walk over from's callees, which callees= counts"
    } else {
        ""
    };
    let records = if reach.unresolved > 0 {
        format!(
            " - each unresolved record is a call within {hops} calls of from that the graph could not follow, where a \
             chain it does not hold can pass: miss= says why the call bound nothing, through= names an interface \
             method that no method of the graph implements"
        )
    } else if reach.truncated {
        String::new()
    } else {
        format!(
            " - every call the graph records within {hops} calls of from binds a definition it holds"
        )
    };
    format!("{stopped}{records}")
}

/// The `<unresolved>` record of each call a call path's miss lists of those it could not follow: the first the walk
/// met, of either kind, up to the cap, the calls that bound nothing before those bound to an interface's method no
/// method implements, each kind in the order the walk met it; then the line that names the way to the rest, where the
/// cap `cut` them.
fn unfollowed_records<'a>(
    reach: &'a Reach<'_>,
    from: &'a Definition<'_>,
    cut: bool,
) -> impl Iterator<Item = String> + 'a {
    let unbound = (reach.unbound.iter()).map(|call| unbound_record(call, from));
    let undispatched = reach.undispatched.iter().map(|call| {
        Element::new("unresolved")
            .attr("name", call.method.name)
            .attr("at", call.line)
            .optional(
                "caller_loc",
                (call.caller != *from).then(|| span(&call.caller)),
            )
            .attr("through", call.method.qualified_name)
            .close()
    });
    let cut = cut.then(|| {
        fixed_cut(
            "these unresolved records",
            Some("read_definitions of the symbols find_callees of from walks with these hops"),
        )
    });
    unbound.chain(undispatched).chain(cut)
}

/// Which of a symbol's sites a `find_references` call lists.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SiteFilter<'a> {
    /// The path prefix of the files whose sites and file-scope users are listed, or `None` for every file.
    pub(crate) under: Option<&'a str>,
}

impl SiteFilter<'_> {
    /// The records of `listed` in a file under the prefix, each record's file read by `file`.
    // constraint: the graph lists a match's sites and file-scope users in path order, where the paths under a prefix
    // sit together
    fn kept<T>(self, listed: &[T], file: impl Fn(&T) -> &str) -> &[T] {
        let Some(prefix) = self.under else {
            return listed;
        };
        let under = |record: &T| file(record).starts_with(prefix);
        let start = listed.iter().position(&under).unwrap_or(listed.len());
        let end = start
            + listed[start..]
                .iter()
                .take_while(|&record| under(record))
                .count();
        &listed[start..end]
    }
}

/// The `find_references` answer: one `<match>` per family graph the name selects a symbol in, with the conventions
/// that say which uses that family records, listing the sites `listed` keeps.
pub(crate) fn references(
    ask: &CallersAsk<'_>,
    listed: SiteFilter<'_>,
    found: &[(&str, &Conventions, References<'_>)],
    miss: &NameMiss<'_>,
) -> String {
    let element = Element::new("references")
        .attr("of", ask.selector.name)
        .optional("read_as", ask.read_as)
        .optional("languages", ask.languages)
        .optional("sites_under", listed.under)
        .attr("total", found.len());
    if found.is_empty() {
        return missed(element, ask, miss);
    }
    element.children(found.iter().map(|(family, conventions, references)| {
        reference_match(listed, family, conventions, references)
    }))
}

/// How many sites a `find_references` match lists one by one, in the files with the most sites.
const LISTED_SITES: usize = 100;

/// How many more files a `find_references` match names once its listed sites run out, each with its count of sites.
const COUNTED_FILES: usize = 50;

/// The note of a `find_references` match whose `sites_under` kept none of its sites and file-scope users.
const NONE_UNDER: &str = "no recorded site and no file_scope file is under sites_under - excluded= and \
                          file_scope_excluded= count them, and a call without sites_under lists them";

/// How many `<ambiguous>` records a `find_callers` or a `find_references` match lists, nearest the symbol first.
pub(crate) const AMBIGUOUS_LISTED: usize = 20;

/// The line after a `find_callers` match's `<ambiguous>` records when the cap cut them.
const CALLERS_AMBIGUOUS_CUT: &str = "a fixed cap cut these ambiguous records, and no parameter raises it - \
    find_references of the symbol with sites_under lists the first 20 under a path";

/// The line after a `find_references` match's `<ambiguous>` records when the cap cut them.
const REFERENCES_AMBIGUOUS_CUT: &str = "a fixed cap cut these ambiguous records, and no parameter raises it - \
    a narrower sites_under lists the first 20 under it";

/// The calls and uses of a symbol's name a match counts as ambiguous: how many, how many of them are calls whose file
/// has no include that reaches the symbol, the listed ones a filter of the call kept, how many it kept of all of them,
/// and how many of those listed its `sites_under` left out; and the calls of its name left ambiguous at a count of
/// arguments the symbol does not take.
struct AmbiguousSites<'a, 'g> {
    total: usize,
    not_included: usize,
    other_arity: usize,
    kept: Vec<&'a Ambiguous<'g>>,
    kept_total: usize,
    excluded: usize,
}

impl<'a, 'g> AmbiguousSites<'a, 'g> {
    /// A `find_references` match's, keeping those in the files under `under`, or all for `None`.
    fn of_references(references: &'a References<'g>, under: Option<&str>) -> Self {
        let mut under_it = (references.ambiguous_sites.iter())
            .filter(|site| under.is_none_or(|under| site.site_of.file.starts_with(under)));
        let kept: Vec<&Ambiguous<'g>> = under_it.by_ref().take(AMBIGUOUS_LISTED).collect();
        let kept_total = kept.len() + under_it.count();
        Self {
            total: references.ambiguous,
            not_included: references.not_included,
            other_arity: references.ambiguous_other_arity,
            kept,
            kept_total,
            excluded: references.ambiguous_sites.len() - kept_total,
        }
    }

    /// A `find_callers` match's, of which the walk listed the first.
    fn of_walk(walk: &'a Walk<'g>) -> Self {
        Self {
            total: walk.ambiguous,
            not_included: walk.not_included,
            other_arity: walk.ambiguous_other_arity,
            kept: walk.ambiguous_sites.iter().collect(),
            kept_total: walk.ambiguous,
            excluded: 0,
        }
    }

    /// `element` with the count, and how many records it lists where it lists fewer.
    fn counted(&self, element: Element) -> Element {
        let shown = self.kept.len();
        element
            .count("ambiguous", self.total)
            .optional("ambiguous_shown", (self.total > shown).then_some(shown))
            .count("ambiguous_not_included", self.not_included)
            .count("ambiguous_excluded", self.excluded)
            .count("ambiguous_other_arity", self.other_arity)
    }

    /// The `<ambiguous>` records: those kept, each with the symbol that holds it, its line, how a use touches the
    /// name where `uses` asks, and how many calls or uses it stands for where its holder makes more than one alike on
    /// its line; then `cut`, the line that says how to reach the rest, where the cap cut them.
    fn records(&self, uses: bool, cut: &str) -> Vec<String> {
        let cut = (self.kept_total > self.kept.len()).then(|| cut.to_owned());
        (self.kept.chunk_by(|left, right| left == right))
            .map(|alike| {
                let site = alike[0];
                let (touch, sites) = if site.call {
                    ("call", "calls")
                } else {
                    (site.access.label(), "uses")
                };
                named("ambiguous", &site.site_of)
                    .attr("loc", span(&site.site_of))
                    .attr("at", site.line)
                    .optional("site", uses.then_some(touch))
                    .optional(sites, (alike.len() > 1).then_some(alike.len()))
                    .close()
            })
            .chain(cut)
            .collect()
    }
}

/// How many `<file_scope>` records a `find_callers` or a `find_references` match lists, nearest first, then in path
/// order.
const FILE_SCOPE_LISTED: usize = 50;

/// The line after a `find_callers` match's `<file_scope>` records when the cap cut them.
const CALLERS_FILE_SCOPE_CUT: &str = "a fixed cap cut these file_scope records, nearest first - no parameter lists \
                                      the rest, and grep of the last segment of this symbol's name, or of a caller's \
                                      one hop nearer than a record, finds them among its other uses";

/// The line after a `find_references` match's `<file_scope>` records when the cap cut them.
const REFERENCES_FILE_SCOPE_CUT: &str =
    "a fixed cap cut these file_scope records - a narrower sites_under lists the rest under it";

/// The `<file_scope>` records of a match: the first [`FILE_SCOPE_LISTED`] of `users`, each with its `hops` where a
/// walk over callers listed it and the first line that names what lists it, and `cut`, the line that says how to
/// reach the rest, when the cap cut them.
fn file_scope_records<'a>(
    users: &'a [FileScope<'_>],
    cut: &'static str,
    hops: bool,
) -> impl Iterator<Item = String> + 'a {
    let cut = (users.len() > FILE_SCOPE_LISTED).then(|| cut.to_owned());
    users
        .iter()
        .take(FILE_SCOPE_LISTED)
        .map(move |user| {
            Element::new("file_scope")
                .attr("path", user.file)
                .optional("confidence", Certainty::of(user.confidence).mark())
                .optional("hops", hops.then_some(user.depth))
                .attr("at", user.line)
                .close()
        })
        .chain(cut)
}

/// `element` with the count of a match's file-scope `users`, how many records it lists of those a filter `kept` when
/// it lists fewer, and how many the filter left out.
fn file_scope_count(element: Element, users: &[FileScope<'_>], kept: &[FileScope<'_>]) -> Element {
    let listed = kept.len().min(FILE_SCOPE_LISTED);
    element
        .count("file_scope", users.len())
        .optional("file_scope_shown", (users.len() > listed).then_some(listed))
        .count("file_scope_excluded", users.len() - kept.len())
}

/// How many files `sites`, which come in file and line order, are in.
fn file_count(sites: &[Reference<'_>]) -> usize {
    let changes = sites
        .windows(2)
        .filter(|pair| pair[0].site_of.file != pair[1].site_of.file)
        .count();
    changes + usize::from(!sites.is_empty())
}

fn reference_match(
    listed: SiteFilter<'_>,
    family: &str,
    conventions: &Conventions,
    references: &References<'_>,
) -> String {
    let symbol = &references.symbol;
    let counts = &references.counts;
    let sites = listed.kept(&references.sites, |site| site.site_of.file);
    let users = listed.kept(&references.file_scope, |user| user.file);
    let unbound = AmbiguousSites::of_references(references, listed.under);
    let listing = Listing::of(sites);
    let files = if listed.under.is_some() {
        file_count(&references.sites)
    } else {
        listing.files
    };
    let shown = sites.len().min(LISTED_SITES);
    let cut = sites.len() > shown || listing.records.len() < listing.files;
    let element = match_of(family, symbol)
        .attr("kind", kind(symbol.kind))
        .attr("total", references.total)
        .optional("shown", (references.total > shown).then_some(shown))
        .flag("truncated", cut)
        .count("files", files)
        .optional(
            "files_shown",
            (files > listing.records.len()).then_some(listing.records.len()),
        )
        .count("excluded", references.sites.len() - sites.len())
        .count("files_excluded", files - listing.files)
        .count("calls", counts.calls)
        .count("types", counts.types)
        .count("reads", counts.reads)
        .count("writes", counts.writes)
        .count("updates", counts.updates);
    let element = (unbound.counted(element))
        .count("below_confidence", references.below_confidence)
        .count("passed_over", references.passed_over);
    let element = file_scope_count(element, &references.file_scope, users);
    let member_note = member_note(family, symbol.kind);
    let unrecorded = Unrecorded::of(conventions, references);
    let others = &references.candidates;
    let ranked = sites_count(family, conventions);
    let passed_over = candidates(others, ranked, (symbol, references.passed_over), family);
    let mut tail = unbound.records(true, REFERENCES_AMBIGUOUS_CUT);
    tail.extend(passed_over);
    if references.sites.is_empty() && references.file_scope.is_empty() {
        let text = if references.holds_no_use() {
            no_sites(family, unrecorded, member_note)
        } else {
            below_the_floor(
                "no recorded site",
                references.below_confidence,
                ("use binds", "uses bind"),
            )
        };
        return noted(element, &text, tail);
    }
    if sites.is_empty() && users.is_empty() {
        return noted(element, NONE_UNDER, tail);
    }
    let missing = unrecorded.map(|gap| {
        format!(
            "{}, so every such use is missing from this answer",
            gap.statement(family)
        )
    });
    let note = (missing.as_deref())
        .or(member_note)
        .map(|note| Element::new("note").inline(note));
    element.children(
        note.into_iter()
            .chain(listing.records)
            .chain(file_scope_records(users, REFERENCES_FILE_SCOPE_CUT, false))
            .chain(tail),
    )
}

/// The note on what the sites of a method, or of a field in `family`, can leave out.
fn member_note(family: &str, of: SymbolKind) -> Option<&'static str> {
    match of.label() {
        "method" => Some(METHOD_NOTE),
        "field" => PARTIAL_DATA_ACCESS
            .iter()
            .find(|(partial, _)| *partial == family)
            .map(|&(_, note)| note),
        _ => None,
    }
}

/// The uses of a symbol that its family's graph records nowhere, as the family's conventions state them.
#[derive(Clone, Copy)]
enum Unrecorded {
    /// A type's uses as one, where the graph records no use of a type.
    TypeUses,
    /// The reads and writes of a field, a variable or a constant, by the word for its kind, where the graph records
    /// none of that kind.
    DataUses(&'static str),
    /// The reads and writes of a variable or a constant local to a function body, by the word for its kind, which no
    /// graph records.
    LocalValue(&'static str),
    /// The uses as a value of a function the extraction lists as a local, which no graph records: a function body's,
    /// or a TS/JS object literal's wherever the literal stands, so the statement names no place for it.
    LocalFunction,
    /// The uses as a type or a value of a type local to a function body, which no graph records.
    LocalType,
}

impl Unrecorded {
    fn of(conventions: &Conventions, references: &References<'_>) -> Option<Self> {
        let of = references.symbol.kind;
        // constraint: a Rust unit or tuple struct is also a value, which no read of a local one binds, and the
        // extraction does not tell it from a braced struct, so a body's struct names both gaps in one statement
        let local_struct = references.local_value && of == SymbolKind::Struct;
        if records_no_type_use(conventions, of) && !local_struct {
            return Some(Self::TypeUses);
        }
        if conventions.unrecorded_data.contains(&of) {
            return Some(Self::DataUses(kind(of)));
        }
        references.local_value.then(|| match of {
            SymbolKind::Function => Self::LocalFunction,
            _ if of.is_type() => Self::LocalType,
            _ => Self::LocalValue(kind(of)),
        })
    }

    /// The statement that the graph of `family` records none of these uses.
    fn statement(self, family: &str) -> String {
        match self {
            Self::TypeUses => format!("the {family} {NO_TYPE_USES}"),
            Self::DataUses(what) => {
                format!("the {family} graph records no read or write of a {what}")
            }
            Self::LocalValue(what) => {
                format!(
                    "the {family} graph records no read or write of a {what} local to a function body"
                )
            }
            Self::LocalFunction => {
                format!("the {family} graph records no use as a value of this function")
            }
            Self::LocalType => {
                format!(
                    "the {family} graph records no use as a type or a value of a type local to a function body"
                )
            }
        }
    }

    const fn what(self) -> &'static str {
        match self {
            Self::TypeUses | Self::LocalType => "type",
            Self::DataUses(what) | Self::LocalValue(what) => what,
            Self::LocalFunction => "function",
        }
    }
}

/// Why a match lists no site at any confidence: what the graph of `family` records none of, else the caveat that fits
/// any language with the `member_note` of a method's or a field's sites.
fn no_sites(family: &str, unrecorded: Option<Unrecorded>, member_note: Option<&str>) -> String {
    if let Some(gap) = unrecorded {
        return format!(
            "no recorded site - {}, so this does not show that nothing uses the {}; grep finds where code names it",
            gap.statement(family),
            gap.what()
        );
    }
    let mut text = "no recorded site - resolved calls can omit dynamic or unresolved ones, and uses other than calls \
                    are recorded only where the graph records them, so this does not show that nothing uses the symbol"
        .to_owned();
    if let Some(note) = member_note {
        text.push_str("; ");
        text.push_str(note);
    }
    text
}

/// The `<file>` records of a `find_references` match: the files with the most sites first, the others in path order,
/// their sites listed one by one up to [`LISTED_SITES`], then [`COUNTED_FILES`] more files by their count alone.
struct Listing {
    records: Vec<String>,
    files: usize,
}

impl Listing {
    fn of(sites: &[Reference<'_>]) -> Self {
        let files = by_file(sites);
        let (mut unlisted, mut counted) = (LISTED_SITES, 0);
        let mut records = Vec::new();
        for file in &files {
            let sites = &sites[file.clone()];
            let listed = sites.len().min(unlisted);
            counted += usize::from(listed == 0);
            if counted > COUNTED_FILES {
                break;
            }
            unlisted -= listed;
            records.push(file_record(sites, listed));
        }
        Self {
            records,
            files: files.len(),
        }
    }
}

fn file_record(sites: &[Reference<'_>], listed: usize) -> String {
    let element = Element::new("file")
        .attr("path", sites[0].site_of.file)
        .attr("total", sites.len());
    if listed == 0 {
        return element.close();
    }
    element
        .optional("shown", (listed < sites.len()).then_some(listed))
        .flag("truncated", listed < sites.len())
        .children(site_records(&sites[..listed]).iter().map(site_record))
}

/// The ranges of `sites`, which come in file and line order, that each file holds: the files with the most sites
/// first, the others in path order.
fn by_file(sites: &[Reference<'_>]) -> Vec<Range<usize>> {
    let mut files: Vec<Range<usize>> = Vec::new();
    for (at, site) in sites.iter().enumerate() {
        match files.last_mut() {
            Some(file) if sites[file.start].site_of.file == site.site_of.file => file.end = at + 1,
            _ => files.push(at..at + 1),
        }
    }
    files.sort_by_key(|file| Reverse(file.len()));
    files
}

fn site_record(record: &SiteRecord<'_>) -> String {
    let enclosing = &record.enclosing;
    let at: Vec<String> = record.lines.iter().map(u32::to_string).collect();
    named("ref", enclosing)
        .attr("lines", lines(enclosing))
        .attr("role", edge_role(enclosing.flags))
        .attr("site", record.site)
        .attr("at", at.join(","))
        .optional("confidence", record.band)
        .flag("in_closure", record.in_closure)
        .close()
}

/// The sites one enclosing symbol holds of one kind and confidence band, inside a closure or outside every one, on the
/// lines they are on.
struct SiteRecord<'g> {
    enclosing: Definition<'g>,
    site: &'static str,
    band: Option<&'static str>,
    in_closure: bool,
    lines: Vec<u32>,
}

fn site_records<'g>(sites: &[Reference<'g>]) -> Vec<SiteRecord<'g>> {
    let mut records: Vec<SiteRecord<'g>> = Vec::new();
    let mut held: HashMap<_, usize> = HashMap::new();
    for site in sites {
        let kind = if site.call {
            "call"
        } else {
            site.access.label()
        };
        let band = Certainty::of(site.confidence).mark();
        let key = (site.site_of, kind, band, site.in_closure);
        if let Some(&at) = held.get(&key) {
            records[at].lines.push(site.line);
            continue;
        }
        held.insert(key, records.len());
        records.push(SiteRecord {
            enclosing: site.site_of,
            site: kind,
            band,
            in_closure: site.in_closure,
            lines: vec![site.line],
        });
    }
    records
}

/// What an `impact_of_edit` call asked: the file, its first and last line, and how many symbols and files of each
/// include list the answer lists.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EditAsk<'a> {
    pub(crate) file: &'a str,
    pub(crate) lines: (u32, u32),
    pub(crate) listed: usize,
}

/// The `impact_of_edit` answer: a `<symbol>` per definition the lines overlap, with its direct callers and callees
/// and the reach of a change to it, and the files the file includes and is included by. A field, a variable or a
/// constant lists its users in place of its callers, because its users hold them. Past `listed`, the symbols of widest
/// reach are listed in source order, and each file list its first in path order. `graphless` says why a file no graph
/// answers for has none. A graph that records no use of a type says so once after the symbols it lists a type among.
pub(crate) fn impact(
    ask: &EditAsk<'_>,
    graphless: Graphless<'_>,
    segment: Option<((&str, &Conventions), &Segment<'_>)>,
) -> String {
    const NO_SYMBOLS: &str = "no symbols defined in this range - it may cover only file-scope code (imports, \
                              comments); zero symbols is not proof the edit is safe";
    let (start_line, end_line) = ask.lines;
    let end = if end_line == u32::MAX {
        "end".to_owned()
    } else {
        end_line.to_string()
    };
    let element = Element::new("impact")
        .attr("of", ask.file)
        .attr("start_line", start_line)
        .attr("end_line", end);
    let Some(((family, conventions), segment)) = segment else {
        return element.attr("total", 0).inline(&graphless.note());
    };
    let symbols = segment.symbols.len();
    let cut = symbols > ask.listed;
    let element = element
        .attr("total", symbols)
        .optional("shown", cut.then_some(ask.listed))
        .flag("truncated", cut);
    let has_includes = !segment.includes.is_empty() || !segment.included_by.is_empty();
    if segment.symbols.is_empty() && !has_includes {
        return element.inline(NO_SYMBOLS);
    }
    let mut parts: Vec<String> = if segment.symbols.is_empty() {
        vec![NO_SYMBOLS.to_owned()]
    } else {
        let listed: Vec<(&SegmentSymbol<'_>, Vec<DirectList<'_, '_>>)> =
            widest(&segment.symbols, ask.listed)
                .into_iter()
                .map(|symbol| (symbol, direct_lists(symbol)))
                .collect();
        let shown = records_shown(
            (listed.iter().flat_map(|(_, lists)| lists))
                .map(|list| list.records.iter().map(String::len)),
            DIRECT_RECORD_BYTES,
        );
        let unrecorded = (listed.iter())
            .any(|(symbol, _)| records_no_type_use(conventions, symbol.definition.kind))
            .then(|| unreached_types(family));
        listed
            .into_iter()
            .map(|(symbol, lists)| segment_symbol(symbol, conventions, lists, shown))
            .chain(cut.then(|| LIMIT_CUT.to_owned()))
            .chain(unrecorded)
            .collect()
    };
    parts.push(file_list("includes", &segment.includes, ask.listed));
    parts.push(file_list("included-by", &segment.included_by, ask.listed));
    element.children(parts)
}

/// The `listed` of `symbols` whose change reaches widest, the first in source order among equal reaches, in the source
/// order `symbols` holds them in.
fn widest<'s, 'g>(symbols: &'s [SegmentSymbol<'g>], listed: usize) -> Vec<&'s SegmentSymbol<'g>> {
    if symbols.len() <= listed {
        return symbols.iter().collect();
    }
    let mut kept: Vec<usize> = (0..symbols.len()).collect();
    kept.select_nth_unstable_by_key(listed, |&at| (Reverse(symbols[at].blast.reach), at));
    kept.truncate(listed);
    kept.sort_unstable();
    kept.into_iter().map(|at| &symbols[at]).collect()
}

/// How many bytes the records of an `impact_of_edit` answer's direct lists, of a `find_callees` answer, or of a
/// `find_implementations` answer take at most before every list shrinks, and a `read_definitions` answer before its
/// bodies do: a client moves a tool result past 50,000 characters out of the context, and the rest is left to the
/// symbols, the include lists, the candidates and the lines that name the call past a cut list, which grow with the
/// symbols listed rather than with the records.
pub(super) const DIRECT_RECORD_BYTES: usize = 40_000;

/// One direct list of a symbol an edit overlaps, its callers, users or callees, with each listed record rendered and
/// the call that lists the rest.
struct DirectList<'s, 'g> {
    tag: &'static str,
    calls: &'s DirectCalls<'g>,
    records: Vec<String>,
    way: String,
}

/// The direct lists `symbol` answers with: its callers, unless it has users, which hold them, its users and its
/// callees, each that lists a record. A callee's call is in the symbol's own file, a caller's or a user's in its own.
fn direct_lists<'s, 'g>(symbol: &'s SegmentSymbol<'g>) -> Vec<DirectList<'s, 'g>> {
    let line = symbol.definition.line;
    let callers = (symbol.users.total == 0).then(|| {
        let way = format!(
            "find_callers of this symbol with path_prefix this file, line {line}, hops 1 and limit {}",
            symbol.callers.total
        );
        ("callers", &symbol.callers, way)
    });
    callers
        .into_iter()
        .chain([
            (
                "users",
                &symbol.users,
                format!(
                    "find_references of this symbol with path_prefix this file and line {line}"
                ),
            ),
            (
                "callees",
                &symbol.callees,
                format!("find_callees of this symbol with path_prefix this file and line {line}"),
            ),
        ])
        .filter(|(_, calls, _)| !calls.listed.is_empty())
        .map(|(tag, calls, way)| DirectList {
            tag,
            calls,
            way,
            records: calls
                .listed
                .iter()
                .map(|reached| edge("ref", reached).attr("at", reached.line).close())
                .collect(),
        })
        .collect()
}

/// The most records every list keeps, the same number for each, so that the records of `lists`, each given by its
/// bytes, fill at most `budget` bytes: every record when they fit.
pub(super) fn records_shown<L: IntoIterator<Item = usize>>(
    lists: impl IntoIterator<Item = L>,
    budget: usize,
) -> usize {
    let mut by_rank: Vec<usize> = Vec::new();
    for list in lists {
        for (rank, bytes) in list.into_iter().enumerate() {
            if by_rank.len() <= rank {
                by_rank.push(0);
            }
            by_rank[rank] += bytes + 1;
        }
    }
    let mut spent = 0_usize;
    for (rank, bytes) in by_rank.iter().enumerate() {
        spent += bytes;
        if spent > budget {
            return rank;
        }
    }
    usize::MAX
}

/// One symbol an edit overlaps: what a change to it reaches, and its direct callers or users and its callees, each
/// list cut to `shown` records.
fn segment_symbol(
    symbol: &SegmentSymbol<'_>,
    conventions: &Conventions,
    lists: Vec<DirectList<'_, '_>>,
    shown: usize,
) -> String {
    let definition = &symbol.definition;
    let blast = &symbol.blast;
    let picked = ("symbol", "this file", definition.line);
    let stopped = blast.truncated.then(|| {
        reach_cut(
            picked,
            blast.whole_depth,
            symbol.users.total > 0,
            blast.reach,
        )
    });
    let files = top_level_users(definition, &symbol.file_scope);
    let held = unwalked_uses(
        &format!("reach={}", blast.reach),
        picked,
        (symbol.value_reads, symbol.type_uses),
        &files,
    );
    let whole = symbol.type_uses == 0
        && files.is_empty()
        && !records_no_type_use(conventions, definition.kind);
    named("symbol", definition)
        .attr("kind", kind(definition.kind))
        .attr("lines", lines(definition))
        .attr("callers", symbol.callers.total)
        .count("users", symbol.users.total)
        .count("ambiguous", symbol.ambiguous)
        .attr("callees", symbol.callees.total)
        .attr("reach", blast.reach)
        .attr("reach_files", blast.affected_files)
        .optional("reach_band", whole.then(|| blast.band.label()))
        .count("turned_away", blast.turned_away)
        .count("unexpanded", blast.unexpanded)
        .count("unresolved", symbol.unresolved)
        .optional("sig", definition.signature.map(flat))
        .children(
            (lists.into_iter())
                .map(|list| direct(list, shown))
                .chain(stopped)
                .chain(held),
        )
}

/// The last line of a walk the symbol cap stopped after it reached every symbol `whole` calls away: `rest`, what lists
/// the symbols past them, or that nothing does.
fn walk_cut(whole: u32, rest: &str) -> String {
    format!("a fixed cap cut this walk at hop {} - {rest}", whole + 1)
}

/// The last line of a `find_callers` or a `find_callees` walk the symbol cap stopped: past the first hop, the `hops`
/// that lists every symbol it reached up to where it stopped, and `find`, the tool, of each symbol there for the rest,
/// `what` naming the symbols, with `limit` the records that call needs where a limit bounds its listing; at the
/// first, what `at_root` answers.
fn stopped_walk(
    walk: &Walk<'_>,
    (find, what): (&str, &str),
    limit: Option<usize>,
    at_root: impl FnOnce() -> String,
) -> Option<String> {
    walk.truncated.then(|| match walk.whole_depth {
        0 => walk_cut(0, &at_root()),
        whole => {
            let limit = limit.map_or_else(String::new, |limit| format!(" and limit {limit}"));
            walk_cut(
                whole,
                &format!(
                    "the same call with hops {whole}{limit} lists every {what} up to hop {whole}, and {find} of each \
                     hop-{whole} {what} the rest"
                ),
            )
        }
    })
}

/// What lists the callers past a `find_callers` walk the symbol cap stopped at its first hop, from a root on `line`
/// of its file.
fn callers_stopped_at_root(line: u32) -> String {
    format!(
        "no parameter lists the rest, and find_references of this symbol with path_prefix its file and line {line} \
         counts every call that binds it and lists them by file within its own caps"
    )
}

/// What reaches the callees past a `find_callees` walk the symbol cap stopped at its first hop, from a root on `line`
/// of its file: the body that makes every call.
fn callees_stopped_at_root(line: u32) -> String {
    format!(
        "no parameter lists the rest, and read_definitions of this symbol with path_prefix its file and line {line} \
         reads the body that calls them"
    )
}

/// The last line of a walk over a changed symbol's callers, or a field's, a variable's or a constant's `users` first,
/// that the symbol cap stopped after it reached every symbol `whole` calls away. `picked` names the symbol as a call
/// picks it, by a noun, its file and its line. Past the first hop `find_callers` at that depth, with a limit of the
/// `reach` it counted, lists every caller reached and goes on from each; at the first, `find_references` lists the
/// calls or the users.
fn reach_cut(picked: (&str, &str, u32), whole: u32, users: bool, reach: usize) -> String {
    let (noun, file, line) = picked;
    let references =
        || format!("find_references of this {noun} with path_prefix {file} and line {line}");
    let rest = match (users, whole) {
        (true, 0) => format!(
            "{} counts its users and lists them by file within its own caps",
            references()
        ),
        (true, _) => format!(
            "{} lists its users by file within its own caps, and find_callers of each user the callers past them",
            references()
        ),
        (false, 0) => format!(
            "{} counts every call that binds it and lists them by file within its own caps",
            references()
        ),
        (false, whole) => format!(
            "find_callers of this {noun} with path_prefix {file}, line {line}, hops {whole} and limit {reach} lists \
             every caller up to hop {whole}, and of each hop-{whole} caller the rest"
        ),
    };
    walk_cut(whole, &rest)
}

/// The last line of a symbol's callers beside its uses that the walk does not follow: a function's or a method's
/// recorded `reads` as a value or a type's recorded `uses` that are no call, and the `files` whose top level uses it;
/// `None` where it has none. One or two such files alone are named with their lines where that is no longer.
/// `counted` names the count of the callers, as `reach=2` does. `picked` names the symbol as a call picks it, by a
/// noun, its file and its line.
fn unwalked_uses(
    counted: &str,
    (noun, file, line): (&str, &str, u32),
    (reads, uses): (usize, usize),
    files: &[FileScope<'_>],
) -> Option<String> {
    let find = || format!("find_references of this {noun} with path_prefix {file} and line {line}");
    let held = match (reads, uses) {
        (0, 0) => None,
        (0, 1) => Some("finds 1 recorded use of it beside calls, outside its own lines".to_owned()),
        (0, _) => Some(format!(
            "finds {uses} recorded uses of it beside calls, outside its own lines"
        )),
        _ => Some(format!("lists {}", values_held(reads))),
    };
    let top_level = match files.len() {
        0 => None,
        1 => Some(format!("1 file whose top level {}", uses_it(files))),
        count => Some(format!("{count} files whose top level {}", uses_it(files))),
    };
    match (held, top_level) {
        (None, None) => None,
        (Some(held), None) => Some(format!(
            "{counted} counts callers alone - {} {held}",
            find()
        )),
        (Some(held), Some(top_level)) => Some(format!(
            "{counted} counts callers alone - {} {held}, and {top_level}",
            find()
        )),
        (None, Some(top_level)) => {
            let listed = format!("{} lists {top_level}", find());
            let named = one_or_two(files)
                .map(|files_at| format!("the top level of {files_at} {}", uses_it(files)))
                .filter(|named| named.len() <= listed.len());
            Some(format!(
                "{counted} counts definitions alone - {}",
                named.unwrap_or(listed)
            ))
        }
    }
}

/// The line that says no reach of an answer counts a use of a type of `family`, whose graph records none.
fn unreached_types(family: &str) -> String {
    format!(
        "the {family} {NO_TYPE_USES}, so no reach here counts one; grep finds where code names a type"
    )
}

/// The `reads` recorded uses of a function or a method as a value, through which code may call it.
fn values_held(reads: usize) -> String {
    let uses = if reads == 1 { "use" } else { "uses" };
    format!("{reads} recorded {uses} of it as a value, through which code may call it")
}

/// A list of files in path order: every one counted, the first `listed` of them listed.
fn file_list(tag: &'static str, paths: &[&str], listed: usize) -> String {
    let cut = paths.len() > listed;
    Element::new(tag)
        .attr("total", paths.len())
        .optional("shown", cut.then_some(listed))
        .flag("truncated", cut)
        .children(
            paths
                .iter()
                .take(listed)
                .map(|path| file_element(path))
                .chain(cut.then(|| LIMIT_CUT.to_owned())),
        )
}

/// The `impact_of_change` answer: what the change reaches in all, then the changed symbols, widest reach first, and
/// the symbols where their reaches meet, each list cut to `limit` and saying so in `shown`, and in a last line
/// when `limit` cut it, each graph that records no use of a type saying so once after the changed symbols it lists a
/// type among, then each language that leaves a region's file out of its graph, with its reason, and each
/// language the build's `languages` filter left out that claims a region's file, as `unbuilt` counts them, then the
/// files of the `unmatched` hunks, which count among the `regions`.
pub(crate) fn change(
    (regions, unmatched): (usize, &UnmatchedHunks<'_>),
    (engine, answer): (&Engine, &EngineChange<'_>),
    unbuilt: &Unbuilt,
    limit: usize,
) -> String {
    const NO_SYMBOLS: &str = "no symbols in these regions - they cover only file-scope code (imports, comments) or \
                              files no code graph holds (counted in unheld_regions); zero symbols is not proof the \
                              change is safe, and find_importers lists the files that include a changed file";
    const UNMATCHED: &str = "the indexed tree does not hold the lines of the unmatched hunks at the numbers their \
                             headers give, so the answer leaves these hunks out - apply the change to the tree and \
                             refresh, or index_root a tree that holds the change";
    let change = &answer.change;
    let element = Element::new("change")
        .attr("regions", regions)
        .attr("changed_symbols", change.changed_symbols)
        .attr("changed_files", change.changed_files)
        .attr("footprint", change.footprint)
        .attr("footprint_files", change.footprint_files)
        .count("stopped_walks", change.truncated_seeds)
        .count("unmatched_hunks", unmatched.count)
        .count("unheld_regions", change.unheld_regions)
        .count("missing_regions", answer.missing_regions)
        .count("symlink_regions", answer.symlink_regions)
        .count("special_regions", answer.special_regions)
        .count(
            "unclaimed_regions",
            answer.unclaimed_regions - unbuilt.regions(),
        )
        .count("regions_outside_symbols", change.regions_outside_symbols);
    let declined = answer
        .declined
        .iter()
        .map(|declined| (declined.language, declined.reason, declined.regions))
        .chain(unbuilt.declined.iter().copied())
        .map(|(language, reason, regions)| {
            Element::new("declined")
                .attr("language", language)
                .attr("regions", regions)
                .inline(&format!(
                    "the {language} language leaves these regions' files out of its graph: {reason} - read or grep \
                     them"
                ))
        });
    let left_out = unbuilt.claimed.iter().map(|&(language, regions)| {
        Element::new("unbuilt")
            .attr("language", language)
            .attr("regions", regions)
            .inline(&format!(
                "the {language} language claims these regions' files, and index_root's languages filter left it \
                 out of this index - read or grep them, or index_root with {language} in languages"
            ))
    });
    let unmatched_files = (unmatched.count > 0).then(|| {
        let files = file_list("unmatched_files", &unmatched.files, limit);
        format!("{UNMATCHED}\n{files}")
    });
    let reasons = declined.chain(left_out).chain(unmatched_files);
    if change.changed_symbols == 0 {
        if answer.declined.is_empty() && unbuilt.regions() == 0 && unmatched.count == 0 {
            return element.inline(NO_SYMBOLS);
        }
        let no_symbols = (unmatched.count < regions).then(|| NO_SYMBOLS.to_owned());
        return element.children(no_symbols.into_iter().chain(reasons));
    }
    let limit_cut = |total: usize| (total > limit).then(|| LIMIT_CUT.to_owned());
    let unrecorded_in = |seed: &Seed<'_>| {
        (seed.symbol.kind.is_type())
            .then(|| engine.graph_of(seed.symbol.file))
            .flatten()
            .filter(|(_, graph)| records_no_type_use(graph.conventions(), seed.symbol.kind))
            .map(|(family, _)| family)
    };
    let families: BTreeSet<&str> = change.seeds.iter().filter_map(unrecorded_in).collect();
    let seeds = listed_of("seeds", change.seeds.len(), change.changed_symbols).children(
        (change.seeds.iter())
            .map(|changed| seed(changed, unrecorded_in(changed).is_none()))
            .chain(limit_cut(change.changed_symbols))
            .chain(families.into_iter().map(unreached_types)),
    );
    let hotspots = (change.total_hotspots > 0).then(|| {
        listed_of("hotspots", change.hotspots.len(), change.total_hotspots)
            .children((change.hotspots.iter().map(hotspot)).chain(limit_cut(change.total_hotspots)))
    });
    element.children(iter::once(seeds).chain(hotspots).chain(reasons))
}

/// A changed symbol: how far a change to it reaches, what its walk left out, and its direct callers, or a field's, a
/// variable's or a constant's direct users, or their directories when there are many. `recorded` says whether its graph
/// records the uses of a symbol of its kind.
fn seed(seed: &Seed<'_>, recorded: bool) -> String {
    let symbol = &seed.symbol;
    let files = top_level_users(symbol, &seed.file_scope);
    let element = named("seed", symbol)
        .optional("role", role(symbol.flags))
        .attr("kind", kind(symbol.kind))
        .attr("loc", span(symbol))
        .attr("callers", seed.caller_count)
        .count("users", seed.user_count)
        .count("ambiguous", seed.ambiguous)
        .attr("reach", seed.reach)
        .optional(
            "reach_band",
            (recorded && seed.type_uses == 0 && files.is_empty()).then(|| seed.band.label()),
        )
        .count("turned_away", seed.turned_away)
        .count("unexpanded", seed.unexpanded);
    let (listed, dirs_tag) = if seed.user_count > 0 {
        ("users", "user_dirs")
    } else {
        ("callers", "caller_dirs")
    };
    let cut = |count: usize| {
        (count > SEED_CALLERS).then(|| {
            let line = symbol.line;
            let way = if seed.user_count > 0 {
                format!("find_references of this seed with path_prefix its file and line {line}")
            } else {
                format!(
                    "find_callers of this seed with path_prefix its file, line {line}, hops 1 and limit {}",
                    seed.caller_count
                )
            };
            fixed_cut("this list", Some(&way))
        })
    };
    let callers = (!seed.consumers.is_empty()).then(|| {
        listed_of(
            listed,
            seed.consumers.len().min(SEED_CALLERS),
            seed.consumers.len(),
        )
        .children(
            seed.consumers
                .iter()
                .take(SEED_CALLERS)
                .map(|reached| edge("ref", reached).attr("at", reached.line).close())
                .chain(cut(seed.consumers.len())),
        )
    });
    let picked = ("seed", "its file", symbol.line);
    let stopped = seed
        .truncated
        .then(|| reach_cut(picked, seed.whole_depth, seed.user_count > 0, seed.reach));
    let held = unwalked_uses(
        &format!("reach={}", seed.reach),
        picked,
        (seed.value_reads, seed.type_uses),
        &files,
    );
    let dirs = (!seed.consumer_dirs.is_empty()).then(|| {
        listed_of(
            dirs_tag,
            seed.consumer_dirs.len().min(SEED_CALLERS),
            seed.consumer_dirs.len(),
        )
        .children(
            seed.consumer_dirs
                .iter()
                .take(SEED_CALLERS)
                .map(|dir| {
                    Element::new("dir")
                        .attr("path", dir.dir)
                        .attr(listed, dir.count)
                        .close()
                })
                .chain(cut(seed.consumer_dirs.len())),
        )
    });
    element.children(callers.into_iter().chain(dirs).chain(stopped).chain(held))
}

/// A symbol two or more changed symbols reach: how many, and how near the nearest.
fn hotspot(hotspot: &Hotspot<'_>) -> String {
    let symbol = &hotspot.symbol;
    named("hotspot", symbol)
        .attr("kind", kind(symbol.kind))
        .attr("loc", span(symbol))
        .attr("role", edge_role(symbol.flags))
        .attr("reached_by", hotspot.hit_count)
        .attr("hops", hotspot.min_depth)
        .flag("changed", hotspot.also_changed)
        .close()
}

/// One side of a symbol's direct calls, its first `shown` records disclosing the cut as `shown` of `total`, and ending
/// with the call that lists the rest when the answer's size or the cap cut them.
fn direct(list: DirectList<'_, '_>, shown: usize) -> String {
    let DirectList {
        tag,
        calls,
        mut records,
        way,
    } = list;
    let cut = if records.len() > shown {
        records.truncate(shown);
        Some(format!(
            "the answer's size cut this list - {way} lists the rest"
        ))
    } else {
        (calls.total > records.len()).then(|| fixed_cut("this list", Some(&way)))
    };
    listed_of(tag, records.len(), calls.total)
        .count("below_confidence", calls.below_confidence)
        .children(records.into_iter().chain(cut))
}

/// Starts a list element of `total` records whose first `shown` it lists, marking the cut when it lists fewer.
fn listed_of(tag: &'static str, shown: usize, total: usize) -> Element {
    let cut = shown < total;
    Element::new(tag)
        .attr("total", total)
        .optional("shown", cut.then_some(shown))
        .flag("truncated", cut)
}

/// Each caller role, and the `<match>` attribute of `find_callers` that counts it.
const ROLE_COUNTS: [(&str, &str); 4] = [
    ("consumer", "consumers"),
    ("test", "tests"),
    ("entry", "entries"),
    ("generated", "generated"),
];

/// What a call that names one symbol asked, as its answer echoes it, with the reading of a name that selects nothing
/// as written.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CallersAsk<'a> {
    pub(crate) selector: Selector<'a>,
    pub(crate) read_as: Option<&'a str>,
    pub(crate) languages: Option<&'a str>,
    pub(crate) role: Option<&'a str>,
    /// The languages a filtered build holds, as [`crate::state::Indexed::languages`] echoes them.
    pub(crate) built: Option<&'a str>,
}

/// The `find_callers` answer: one `<match>` per family graph the name selects a symbol in, each listing at most
/// `listed` callers, or the alternatives to a name none does.
pub(crate) fn callers(
    ask: &CallersAsk<'_>,
    walks: &[(&str, Walk<'_>)],
    miss: &NameMiss<'_>,
    listed: usize,
) -> String {
    let element = Element::new("callers")
        .attr("of", ask.selector.name)
        .optional("read_as", ask.read_as)
        .optional("languages", ask.languages)
        .optional("role", ask.role)
        .attr("total", walks.len());
    if walks.is_empty() {
        return missed(element, ask, miss);
    }
    element.children(
        walks
            .iter()
            .map(|(family, walk)| caller_match(ask, family, walk, listed)),
    )
}

/// Whether a caller is listed after the consumer and entry callers of its hop: test and generated code.
const fn listed_last(flags: SymbolFlags) -> bool {
    flags.is_test() || flags.is_generated()
}

/// One graph's walk: the symbol, how many callers it reached by role, what the walk left out, and a flat `<ref>` per
/// caller, nearest first and within a hop the consumer and entry code ahead of the test and generated code, at most
/// `listed` of those `role` keeps.
fn caller_match(ask: &CallersAsk<'_>, family: &str, walk: &Walk<'_>, listed: usize) -> String {
    let root = &walk.root;
    let reached = walk.reached.len();
    let mut kept: Vec<&Reached<'_>> = walk
        .reached
        .iter()
        .filter(|caller| {
            ask.role
                .is_none_or(|role| edge_role(caller.symbol.flags) == role)
        })
        .collect();
    kept.sort_by_key(|caller| (caller.depth, listed_last(caller.symbol.flags)));
    let shown = kept.len().min(listed);
    let unbound = AmbiguousSites::of_walk(walk);
    let element = match_of(family, root)
        .attr("total", reached)
        .optional("shown", (reached > shown).then_some(shown))
        .flag("truncated", kept.len() > listed)
        .count("turned_away", walk.turned_away)
        .count("unexpanded", walk.unexpanded);
    let element = (unbound.counted(element))
        .count("below_confidence", walk.below_confidence)
        .count("passed_over", walk.passed_over);
    let mut element = if ask.role.is_none() {
        file_scope_count(element, &walk.file_scope, &walk.file_scope)
    } else {
        element.count("file_scope", walk.file_scope.len())
    };
    let mut callers = [0_usize; ROLE_COUNTS.len()];
    for caller in &walk.reached {
        let role = edge_role(caller.symbol.flags);
        if let Some(at) = ROLE_COUNTS.iter().position(|(counted, _)| *counted == role) {
            callers[at] += 1;
        }
    }
    for ((_, attribute), callers) in ROLE_COUNTS.iter().zip(callers) {
        element = element.count(attribute, callers);
    }
    let mut tail = unbound.records(false, CALLERS_AMBIGUOUS_CUT);
    tail.extend(candidates(
        &walk.candidates,
        callers_count,
        (root, walk.passed_over),
        family,
    ));
    let itself = walk.self_call.map(self_call);
    if walk.reached.is_empty() && walk.file_scope.is_empty() {
        let text = no_callers(family, walk);
        return noted(element, &text, itself.into_iter().chain(tail).collect());
    }
    let refs = kept.iter().take(listed).map(|caller| {
        edge("ref", caller)
            .attr("hops", caller.depth)
            .attr("at", caller.line)
            .close()
    });
    let cut = (kept.len() > listed).then(|| LIMIT_CUT.to_owned());
    let picked = ("symbol", "its file", root.line);
    let held = unwalked_uses("total", picked, (walk.value_reads, 0), &[]);
    let stopped = stopped_walk(
        walk,
        ("find_callers", "caller"),
        Some(walk.reached.len()),
        || callers_stopped_at_root(walk.root.line),
    );
    let file_scope = ask
        .role
        .is_none()
        .then(|| file_scope_records(&walk.file_scope, CALLERS_FILE_SCOPE_CUT, true))
        .into_iter()
        .flatten();
    element.children(
        itself
            .into_iter()
            .chain(refs)
            .chain(cut)
            .chain(stopped)
            .chain(held)
            .chain(file_scope)
            .chain(tail),
    )
}

/// The `find_callees` answer: one `<match>` per family graph the name selects a symbol in, or the alternatives to a
/// name none does. The callees reached through each method or field give way, the same number for each, so that its
/// records fill at most [`DIRECT_RECORD_BYTES`]; the callees the calls bind and the unbound calls stay whole and count
/// first, so where those alone pass the budget, no callee reached through a method or field is listed.
pub(crate) fn callees(
    ask: &CallersAsk<'_>,
    walks: &[(&str, Walk<'_>)],
    miss: &NameMiss<'_>,
) -> String {
    let element = Element::new("callees")
        .attr("of", ask.selector.name)
        .optional("read_as", ask.read_as)
        .optional("languages", ask.languages)
        .attr("total", walks.len());
    if walks.is_empty() {
        return missed(element, ask, miss);
    }
    let records: Vec<CalleeRecords<'_>> = walks
        .iter()
        .map(|(_, walk)| CalleeRecords::of(walk))
        .collect();
    let fixed = records.iter().map(CalleeRecords::fixed_bytes).sum();
    let shown = records_shown(
        (records.iter().flat_map(|records| &records.through))
            .map(|(_, bytes)| bytes.iter().copied()),
        DIRECT_RECORD_BYTES.saturating_sub(fixed),
    );
    element.children(
        walks
            .iter()
            .zip(records)
            .map(|((family, walk), records)| callee_match(family, walk, records, shown)),
    )
}

/// What a call reaches a callee through: the method or field it binds, or a type outside the graph.
#[derive(Clone, Copy, PartialEq)]
enum Through<'g> {
    Member(Definition<'g>),
    Outside(&'g str),
}

/// The records of a `find_callees` match: a `<ref>` per callee, with its rank among the callees reached through the
/// same method, field or outside type, each of those with the bytes of its callees' records, in the order the walk
/// first reached one, and an `<unresolved>` per call it lists of those that bound nothing, with the line past them.
struct CalleeRecords<'g> {
    refs: Vec<(Option<usize>, String)>,
    through: Vec<(Through<'g>, Vec<usize>)>,
    unbound: Vec<String>,
}

impl<'g> CalleeRecords<'g> {
    fn of(walk: &Walk<'g>) -> Self {
        let mut through = Vec::new();
        let mut refs = Vec::with_capacity(walk.reached.len());
        for reached in &walk.reached {
            let record = edge("ref", reached)
                .attr("hops", reached.depth)
                .optional("at", (reached.depth == 1).then_some(reached.line))
                .close();
            let parent = (reached.through.map(Through::Member))
                .or_else(|| reached.through_outside.map(Through::Outside));
            let rank = parent.map(|parent| ranked(&mut through, parent, record.len()));
            refs.push((rank, record));
        }
        Self {
            refs,
            through,
            unbound: unbound_records(walk).collect(),
        }
    }

    /// The bytes of the records the answer's size never cuts: the callees its calls bind, and the unbound calls.
    fn fixed_bytes(&self) -> usize {
        (self.refs.iter().filter(|(rank, _)| rank.is_none()))
            .map(|(_, record)| record)
            .chain(&self.unbound)
            .map(|record| record.len() + 1)
            .sum()
    }
}

/// The rank of a callee whose record takes `bytes` among the callees `through` holds for `parent`, which it joins.
fn ranked<'g>(
    through: &mut Vec<(Through<'g>, Vec<usize>)>,
    parent: Through<'g>,
    bytes: usize,
) -> usize {
    let listed = through.iter().position(|(listed, _)| *listed == parent);
    let at = listed.unwrap_or_else(|| {
        through.push((parent, Vec::new()));
        through.len() - 1
    });
    through[at].1.push(bytes);
    through[at].1.len() - 1
}

/// One graph's walk: the symbol, how many callees it reached, what the walk left out, and a flat `<ref>` per callee,
/// nearest first, at most `shown` of those reached through each method, field or outside type, with a `<through>`
/// record that counts each one's callees where that cut them.
fn callee_match(family: &str, walk: &Walk<'_>, records: CalleeRecords<'_>, shown: usize) -> String {
    let root = &walk.root;
    let CalleeRecords {
        refs,
        through,
        unbound,
    } = records;
    let kept: Vec<String> = (refs.into_iter())
        .filter(|(rank, _)| rank.is_none_or(|rank| rank < shown))
        .map(|(_, record)| record)
        .collect();
    let cut = through_cut(&through, shown);
    let stopped = stopped_walk(walk, ("find_callees", "callee"), None, || {
        callees_stopped_at_root(walk.root.line)
    });
    let listed = (kept.len() < walk.reached.len()).then_some(kept.len());
    let element = match_of(family, root)
        .attr("total", walk.reached.len())
        .optional("shown", listed)
        .flag("truncated", listed.is_some())
        .count("turned_away", walk.turned_away)
        .count("unexpanded", walk.unexpanded)
        .count("below_confidence", walk.below_confidence)
        .count("unresolved", walk.unresolved)
        .count("unresolved_shown", unresolved_shown(walk))
        .count("passed_over", walk.passed_over);
    let passed_over = candidates(
        &walk.candidates,
        callers_count,
        (root, walk.passed_over),
        family,
    );
    let itself = walk.self_call.map(self_call);
    if walk.reached.is_empty() {
        let (none, other) = if itself.is_some() {
            ("no callees but itself", "no other call")
        } else {
            ("no callees", "no call")
        };
        let text = if walk.below_confidence > 0 {
            below_the_floor(
                none,
                walk.below_confidence,
                ("callee binds", "callees bind"),
            )
        } else if walk.unbound.is_empty() {
            format!(
                "{none} - {other} in its body binds a definition the graph holds; a call into a library or a builtin, \
                 through a function value, or by dynamic dispatch binds none"
            )
        } else {
            format!(
                "{none} - {other} in its body binds a definition the graph holds; each unresolved record is a call \
                 that binds none, and its miss says why"
            )
        };
        return noted(
            element,
            &text,
            itself
                .into_iter()
                .chain(unbound)
                .chain(passed_over)
                .collect(),
        );
    }
    element.children(
        itself
            .into_iter()
            .chain(kept)
            .chain(cut)
            .chain(stopped)
            .chain(unbound)
            .chain(passed_over),
    )
}

/// A `<through>` record for each method, field or outside type whose callees `shown` cut, counting them, and the line
/// that names the way to the rest.
fn through_cut(through: &[(Through<'_>, Vec<usize>)], shown: usize) -> Vec<String> {
    let cut: Vec<String> = (through.iter())
        .filter(|(_, callees)| callees.len() > shown)
        .map(|(parent, callees)| {
            let record = match parent {
                Through::Member(member) => named("through", member)
                    .attr("kind", kind(member.kind))
                    .attr("loc", span(member)),
                Through::Outside(outside) => Element::new("through").attr("outside", outside),
            };
            record.attr("total", callees.len()).close()
        })
        .collect();
    let closing = (!cut.is_empty()).then(|| {
        format!(
            "the answer's size cut the callees reached through each method, field or outside type a through record \
             names to their first {shown} - find_implementations of the method's type or the outside one, or \
             find_references of the field, finds the rest"
        )
    });
    cut.into_iter().chain(closing).collect()
}

/// How many of a walk's unresolved calls its `<unresolved>` records list, where the cap left some out; 0 otherwise.
const fn unresolved_shown(walk: &Walk<'_>) -> usize {
    if walk.unbound.len() < walk.unresolved {
        walk.unbound.len()
    } else {
        0
    }
}

/// The `<unresolved>` record of each call the walk listed of those that bound nothing: the callee as the call writes
/// it and the receiver the graph records, its line, the caller's place where the caller is not the root, and why it
/// bound nothing; then the line that names the way to the rest, where the cap cut them.
fn unbound_records<'a>(walk: &'a Walk<'_>) -> impl Iterator<Item = String> + 'a {
    let cut = (unresolved_shown(walk) > 0).then(|| {
        fixed_cut(
            "these unresolved records",
            Some("read_definitions of the symbols walked"),
        )
    });
    walk.unbound
        .iter()
        .map(|call| unbound_record(call, &walk.root))
        .chain(cut)
}

/// The `<unresolved>` record of a call that bound nothing: the callee as the call writes it and the receiver the graph
/// records, its line, the caller's place where the caller is not `root`, and why it bound nothing.
fn unbound_record(call: &Unbound<'_>, root: &Definition<'_>) -> String {
    Element::new("unresolved")
        .attr("name", call.callee)
        .optional("receiver", call.receiver)
        .attr("at", call.line)
        .optional(
            "caller_loc",
            (call.caller != *root).then(|| span(&call.caller)),
        )
        .attr("miss", call.miss.label())
        .close()
}

/// Starts a `<match>`: the family graph, and the symbol a name selected in it with its place.
fn match_of(family: &str, symbol: &Definition<'_>) -> Element {
    Element::new("match")
        .attr("lang", family)
        .attr("of", symbol.name)
        .optional("qn", qn(symbol))
        .attr("loc", span(symbol))
}

/// The note of an answer the confidence floor emptied: `empty` at the floor, then the `dropped` records that bind below
/// it, as `one` and `several` spell them, and the floor that keeps them.
fn below_the_floor(empty: &str, dropped: usize, (one, several): (&str, &str)) -> String {
    let bind = if dropped == 1 { one } else { several };
    format!(
        "{empty} at this floor - {dropped} {bind} weakly, maybe another symbol: try min_confidence \"any\""
    )
}

/// The `<self_call>` record of a symbol's call of itself, at the line of the call in the symbol's own file.
fn self_call(call: SelfCall) -> String {
    Element::new("self_call")
        .attr("at", call.line)
        .optional("confidence", Certainty::of(call.confidence).mark())
        .close()
}

/// Why `total` calls of a name bound no definition: `not_included` of them since no include of their file reaches the
/// one method of the name, the others for the reason `several` words.
pub(crate) fn why_unbound(several: &str, total: usize, not_included: usize) -> Cow<'_, str> {
    const NOT_INCLUDED: &str = "no include of their file reaches the method";
    if not_included == 0 {
        several.into()
    } else if not_included == total {
        NOT_INCLUDED.into()
    } else {
        format!("{several} or {NOT_INCLUDED}").into()
    }
}

/// Why the root of a walk may have no callers: the callers the confidence floor dropped, else, for a function its
/// extraction lists as a local, that the graph of `family` records none of its uses as a value, else the ambiguous
/// calls of its name that may call it, else what it is; its recorded uses as a value take the place of what it is and
/// follow the other reasons. A root that calls itself has no caller but itself.
fn no_callers(family: &str, walk: &Walk<'_>) -> String {
    let Walk {
        ambiguous,
        not_included,
        below_confidence,
        ..
    } = *walk;
    let of = walk.root.kind;
    let itself = walk.self_call.is_some();
    let none = if itself {
        "no callers but itself"
    } else {
        "no callers"
    };
    let held = (walk.value_reads > 0)
        .then(|| format!("find_references lists {}", values_held(walk.value_reads)));
    if below_confidence > 0 {
        let floor = below_the_floor(none, below_confidence, ("caller binds", "callers bind"));
        return match held {
            Some(held) => format!("{floor}; {held}"),
            None => floor,
        };
    }
    // constraint: a TS/JS object literal's function is a local wherever the literal stands, module level included, so
    // the answer names no place for it
    if walk.local_value && of == SymbolKind::Function {
        return format!(
            "{none} - the {family} graph records no use as a value of this function, so this does not show that \
             nothing uses it; grep finds where code names it"
        );
    }
    let label = of.label();
    let kind = kind(of);
    if ambiguous > 0 {
        let otherwise = if let Some(held) = &held {
            held
        } else if matches!(label, "func" | "method" | "macro") {
            "if none of them calls it, it is an entry point, dead code, or reached by dynamic dispatch"
        } else {
            "find_references lists its recorded uses"
        };
        let binds = if itself {
            "no call but its own binds it"
        } else {
            "no call binds it"
        };
        let why = why_unbound(
            "several definitions of the name may be meant",
            ambiguous,
            not_included,
        );
        return format!(
            "{binds} - ambiguous counts the calls of its name that bound none because {why}, and any of them may call \
             this {kind}; the ambiguous records name them, and {otherwise}"
        );
    }
    if let Some(held) = held {
        return format!("{none} - {held}");
    }
    match label {
        "func" | "method" | "macro" => format!("{none} - entry point, dead code, or dynamic dispatch"),
        "field" | "var" if walk.accessor => format!(
            "{none} - no read or write binds it: entry point, dead code, or dynamic dispatch; find_references lists \
             its recorded uses"
        ),
        "field" => "no callers - a field is read and written, not called; find_references lists its reads and \
                    writes"
            .to_owned(),
        "variant" => format!(
            "no callers - the graph records no call or other use of this {kind}; grep searches the text for its name"
        ),
        _ => format!(
            "no callers - the graph holds no call that names this {kind}; find_references lists its recorded uses"
        ),
    }
}
