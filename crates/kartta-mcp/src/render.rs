//! The answers agents read: an envelope per tool, built with [`Element`], and the plain path lists of the path tools.

mod calls;
mod existing;
mod files;
mod symbols;
mod task;
mod unused;

use std::borrow::Cow;
use std::cell::Cell;
use std::fmt::{Display, Write};
use std::fs;
use std::path::Path;

use kartta::confidence::Certainty;
use kartta::{
    Candidate, Conventions, Definition, Engine, EngineChange, Entry, EntryKind, FileScope, Graph,
    Region, Resolution, Selector, SymbolFlags, SymbolKind, Symlink, TypeUses, UnmatchedKind,
};

pub(crate) use self::calls::{
    AMBIGUOUS_LISTED, CallersAsk, EditAsk, PathAsk, SiteFilter, call_path, callees, callers,
    change, impact, references, why_unbound,
};
pub(crate) use self::existing::existing;
pub(crate) use self::files::{
    GrepShape, Selection, default_cut, dir, globbed, grep, grep_context, paths,
};
pub(crate) use self::symbols::{
    Elsewhere, Found, ImportersAsk, NameDefinitions, Read, TypesUnder, definitions, hits,
    implementations, implementations_outside, importers, outline, overrides,
};
pub(crate) use self::task::{Ranked, task_files};
pub(crate) use self::unused::{UnusedAsk, unused};
use crate::languages::CATALOG;
use crate::llmxml::Element;
use crate::server::GREP_LINE_BYTES;
use crate::state::{Gitignore, Indexed, Progress, Refreshed, Unready};

/// How an answer echoes an empty `languages` filter.
pub(crate) const EMPTY_LANGUAGES: &str = "[]";

/// How many close alternatives an unknown name answers with.
pub(crate) const SUGGESTIONS: usize = 5;

/// The last line of a list a call's `limit` cut, after the records it lists.
const LIMIT_CUT: &str = "the limit cut this list - a higher limit lists the rest";

/// The last line of `what`, a list or a body a fixed cap cut, after its records: `way`, the call that lists the rest,
/// or `None` where no parameter or call does.
fn fixed_cut(what: &str, way: Option<&str>) -> String {
    let way = way.unwrap_or("no parameter or call");
    format!("a fixed cap cut {what} - {way} lists the rest")
}

/// The last line of an answer that shows a line cut to `shown` of its bytes, which `[... omitted N bytes]` marks: no
/// call shows such a line whole, and a `grep` that matches a line shows the bytes around its first match.
fn line_cut(shown: usize) -> String {
    format!(
        "a fixed cap cut each line marked [... omitted N bytes] to {shown} bytes - no call shows it whole, and a grep \
         that matches a line shows up to {GREP_LINE_BYTES} bytes around its first match"
    )
}

/// A rendered record, once `shown` notes whether it shows a line cut at its bytes.
fn noting_cut((record, cut): (String, bool), shown: &Cell<bool>) -> String {
    shown.set(shown.get() | cut);
    record
}

/// The [`line_cut`] line where `shown` holds when the iterator is first polled, so it comes after every record
/// [`noting_cut`] notes in `shown` in the chain it ends; `bytes` is the cap that cut the line.
fn line_cut_after(shown: &Cell<bool>, bytes: usize) -> impl Iterator<Item = String> + '_ {
    std::iter::once_with(move || shown.get().then(|| line_cut(bytes))).flatten()
}

/// The last line of a list of the symbols a name selects, when the cap `cut` it: `find_symbols` of `name` over
/// `languages`, the families `definitions` counts every definition of the name in as an answer's languages= echoes
/// them, or every graph when `None`, lists them all, since its limit spans every graph it searches.
fn candidates_cut(
    cut: bool,
    definitions: usize,
    name: &str,
    languages: Option<&str>,
) -> Option<String> {
    cut.then(|| {
        let over = languages_and(languages);
        let way = format!("find_symbols of {name} with {over}limit {definitions}");
        fixed_cut("these candidates", Some(&way))
    })
}

/// The `languages` argument of a `find_symbols` call a cut line names, over the families `languages` holds as an
/// answer's languages= echoes them, or nothing to search every graph.
fn languages_and(languages: Option<&str>) -> String {
    languages.map_or_else(String::new, |families| {
        format!("languages [\"{}\"] and ", families.replace(", ", "\", \""))
    })
}

/// How many bytes of a value a call wrote an answer echoes: past them it ends with `…`, so a wrong value cannot crowd
/// the answer out.
pub(crate) const ECHOED_BYTES: usize = 200;

/// `written` as an answer echoes it: whole up to [`ECHOED_BYTES`], else cut at a character and ending with `…`.
pub(crate) fn echoed(written: &str) -> Cow<'_, str> {
    if written.len() <= ECHOED_BYTES {
        return Cow::Borrowed(written);
    }
    Cow::Owned(format!(
        "{}…",
        &written[..written.floor_char_boundary(ECHOED_BYTES)]
    ))
}

/// How many of the build's errors the index answer lists before it counts the rest.
const LISTED_ERRORS: usize = 5;

/// How many of the worktrees the index holds empty its answer names before it counts the rest.
const LISTED_WORKTREES: usize = 20;

/// A signature on one line, so a multi-line declaration does not leak `\n` escapes into its attribute.
fn flat(signature: &str) -> String {
    signature.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A definition's lines, `start-end`, or `line` for one on a single line.
struct Lines {
    start: u32,
    end: u32,
}

impl Display for Lines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.end > self.start {
            write!(f, "{}-{}", self.start, self.end)
        } else {
            write!(f, "{}", self.start)
        }
    }
}

/// The [lines](Lines) `definition` spans.
const fn lines(definition: &Definition<'_>) -> Lines {
    Lines {
        start: definition.line,
        end: definition.end_line,
    }
}

/// A definition's span, its file and [its lines](lines): `file:start-end`, or `file:line` for one on a single line.
pub(crate) fn span(definition: &Definition<'_>) -> String {
    format!("{}:{}", definition.file, lines(definition))
}

/// Appends the mark of a line cut before its end, with the bytes the cut left out.
fn push_cut_end(body: &mut String, bytes: usize) {
    let _ = write!(body, " [... omitted {bytes} bytes]");
}

/// Why no code graph answers for a file the index holds.
#[derive(Debug, Clone)]
pub(crate) enum Graphless<'e> {
    /// The index holds the path as a symlink, which no graph holds whatever it points at.
    Symlink(Symlink<'e>),
    /// The index holds the path as a socket, a fifo or a device node, which no graph holds whatever its name.
    Special,
    /// No language kartta ships claims the file or declines it.
    Unclaimed,
    /// `index_root`'s `languages` filter left out of the build the language, one kartta ships, that claims the file.
    Unbuilt(&'static str),
    /// `language` leaves the file, one of its kind, out of its graph for `reason`.
    Declined { language: &'e str, reason: &'e str },
    /// The graph of this family claims the file and holds no record of it.
    Unheld(&'e str),
}

impl<'e> Graphless<'e> {
    /// Why no graph answers for `file`, which the graph of `family` claims, or no graph when `family` is `None`.
    pub(crate) fn of(engine: &'e Engine, file: &str, family: Option<&'e str>) -> Self {
        if let Some(symlink) = engine.symlink(file) {
            return Self::Symlink(symlink);
        }
        if engine
            .index()
            .entry(file)
            .is_some_and(|entry| entry.kind() == EntryKind::Other)
        {
            return Self::Special;
        }
        family.map_or_else(|| Self::unclaimed(engine, file), Self::Unheld)
    }

    /// Why no graph answers for `file`, a held file no indexed language claims: an indexed language declines it, a
    /// language the build left out claims or declines it, or no language kartta ships takes it.
    fn unclaimed(engine: &'e Engine, file: &str) -> Self {
        if let Some((language, reason)) = engine.declined(file) {
            return Self::Declined { language, reason };
        }
        if let Some(language) = CATALOG.claimant(file) {
            return Self::Unbuilt(language);
        }
        CATALOG
            .declined(file)
            .map_or(Self::Unclaimed, |(language, reason)| Self::Declined {
                language,
                reason,
            })
    }

    pub(crate) fn note(self) -> String {
        let why = match self {
            Self::Symlink(symlink) => return symlink_note(&symlink),
            Self::Special => {
                return "this path is a socket, a fifo or a device node, not a regular file, and no code graph \
                        holds one"
                    .to_owned();
            }
            Self::Unclaimed => {
                "no indexed language claims this file, so no code graph holds it".to_owned()
            }
            Self::Unbuilt(language) => {
                return format!(
                    "the {language} language claims this file, and index_root's languages filter left it out of \
                     this index, so no code graph holds it - read or grep it, or index_root with {language} in \
                     languages"
                );
            }
            Self::Declined { language, reason } => {
                format!("the {language} language leaves this file out of its graph: {reason}")
            }
            Self::Unheld(family) => format!(
                "the {family} graph claims this file and holds no record of it, one of the files index_stats counts \
                 in unheld"
            ),
        };
        format!("{why} - read or grep it")
    }
}

/// `definitions`, those the graph of `file` holds of it, or, where it holds none, why the file as it is now gives its
/// language nothing to read: it is empty, or its language leaves its content unread.
pub(crate) fn read_outline<'g>(
    engine: &Engine,
    file: &str,
    definitions: Vec<Definition<'g>>,
) -> Result<Vec<Definition<'g>>, String> {
    let source = (definitions.is_empty())
        .then(|| fs::read(engine.index().root().join(file)).ok())
        .flatten();
    let Some(source) = source else {
        return Ok(definitions);
    };
    if source.is_empty() {
        return Err("the file is empty".to_owned());
    }
    (engine.unread(file, &source)).map_or(Ok(definitions), |reason| {
        Err(format!("not read - {reason}; grep finds its text"))
    })
}

/// What the languages a build left out say of the regions an `impact_of_change` engine answer counts as unclaimed,
/// each list in the order the regions first name its entries.
#[derive(Debug, Default)]
pub(crate) struct Unbuilt {
    /// Per language that claims their files, the regions.
    pub(crate) claimed: Vec<(&'static str, usize)>,
    /// Per language that leaves their files out of its graph and the reason it states, the regions.
    pub(crate) declined: Vec<(&'static str, &'static str, usize)>,
}

impl Unbuilt {
    /// What the languages the build left out say of `change`'s unclaimed regions; nothing when it counts none.
    pub(crate) fn of(engine: &Engine, regions: &[Region<'_>], change: &EngineChange<'_>) -> Self {
        let mut unbuilt = Self::default();
        if change.unclaimed_regions == 0 {
            return unbuilt;
        }
        for region in regions {
            let file = region.path;
            let unclaimed = engine
                .index()
                .entry(file)
                .is_some_and(|entry| entry.kind() == EntryKind::File)
                && engine.graph_of(file).is_none()
                && engine.declined(file).is_none();
            if !unclaimed {
                continue;
            }
            if let Some(language) = CATALOG.claimant(file) {
                match unbuilt.claimed.iter_mut().find(|(met, _)| *met == language) {
                    Some((_, count)) => *count += 1,
                    None => unbuilt.claimed.push((language, 1)),
                }
            } else if let Some((language, reason)) = CATALOG.declined(file) {
                let met = unbuilt
                    .declined
                    .iter_mut()
                    .find(|(met, why, _)| *met == language && *why == reason);
                match met {
                    Some((_, _, count)) => *count += 1,
                    None => unbuilt.declined.push((language, reason, 1)),
                }
            }
        }
        unbuilt
    }

    /// How many unclaimed regions the languages the build left out claim or decline.
    pub(crate) fn regions(&self) -> usize {
        let claimed: usize = self.claimed.iter().map(|(_, regions)| regions).sum();
        let declined: usize = self.declined.iter().map(|(_, _, regions)| regions).sum();
        claimed + declined
    }
}

/// What a file answer says of a symlink: where it points and which path to pass instead.
fn symlink_note(symlink: &Symlink<'_>) -> String {
    const HOLDS_NONE: &str = "no code graph holds a symlink";
    let Some(target) = symlink.target else {
        return format!("this path is a symlink whose target could not be read, and {HOLDS_NONE}");
    };
    let (place, next) = symlink.resolved.as_ref().map_or_else(
        || {
            (
                "which names nothing the index holds".to_owned(),
                Some("read it".to_owned()),
            )
        },
        held_place,
    );
    let note = format!("this path is a symlink to {target:?}, {place}, and {HOLDS_NONE}");
    match next {
        Some(next) => format!("{note} - {next}"),
        None => note,
    }
}

/// The held entry a symlink points to, as its note names it, and the call to make instead, if any.
fn held_place(entry: &Entry<'_>) -> (String, Option<String>) {
    let path = entry.path();
    match entry.kind() {
        EntryKind::Dir => (
            format!("the indexed directory {path:?}"),
            Some("pass one of that directory's files, which list_dir lists".to_owned()),
        ),
        EntryKind::Other => (
            format!("the indexed {path:?}, which is neither a file nor a directory"),
            None,
        ),
        EntryKind::Symlink => (
            format!("the indexed symlink {path:?}"),
            Some(format!("pass {path:?}")),
        ),
        EntryKind::File => (
            format!("the indexed file {path:?}"),
            Some(format!("pass {path:?}")),
        ),
    }
}

fn file_element(path: &str) -> String {
    Element::new("file").attr("path", path).close()
}

/// The kind as answers spell it, its short label written out: `func` is `function`, `iface` is `interface`.
pub(crate) fn kind(kind: SymbolKind) -> &'static str {
    match kind.label() {
        "func" => "function",
        "ns" => "namespace",
        "iface" => "interface",
        "var" => "variable",
        "const" => "constant",
        "alias" => "type-alias",
        "variant" => "enum-variant",
        "type" => "defined-type",
        label => label,
    }
}

/// Why a symbol is a reach artifact rather than code under review: test code before an entry point before generated
/// code, or `None` for ordinary code.
const fn role(flags: SymbolFlags) -> Option<&'static str> {
    if flags.is_test() {
        Some("test")
    } else if flags.is_entry() {
        Some("entry")
    } else if flags.is_generated() {
        Some("generated")
    } else {
        None
    }
}

/// The `role=` a caller, a callee or a site carries, `consumer` for ordinary code.
const fn edge_role(flags: SymbolFlags) -> &'static str {
    match role(flags) {
        Some(role) => role,
        None => "consumer",
    }
}

/// Starts an element naming a definition: `name`, and `qn` when the qualified name says more.
fn named(tag: &'static str, definition: &Definition<'_>) -> Element {
    Element::new(tag)
        .attr("name", definition.name)
        .optional("qn", qn(definition))
}

/// A definition's qualified name, when it says more than its name.
fn qn<'g>(definition: &Definition<'g>) -> Option<&'g str> {
    (definition.qualified_name != definition.name).then_some(definition.qualified_name)
}

fn suggestion(family: &str, definition: &Definition<'_>) -> String {
    named("suggestion", definition)
        .optional("role", role(definition.flags))
        .attr("kind", kind(definition.kind))
        .attr("lang", family)
        .attr("loc", span(definition))
        .close()
}

/// The `<suggestion>` records of the definitions named one edit from a name nothing defines, where `near` lists them
/// over the families `languages` names, and the line that says how far a call reaches the rest when the cap cut them.
fn one_edit<'a>(
    near: &'a kartta::Unmatched<'_>,
    languages: Option<&str>,
) -> impl Iterator<Item = String> + 'a {
    let cut = (near.total > near.listed.len()).then(|| {
        format!(
            "a fixed cap cut these suggestions - find_symbols of a suggested name with {}limit {} lists its \
             namesakes, and no call lists the other names",
            languages_and(languages),
            near.total
        )
    });
    near.listed
        .iter()
        .map(|(family, definition)| suggestion(family, definition))
        .chain(cut)
}

fn empty_languages_note(languages: Option<&str>) -> Option<&'static str> {
    (languages == Some(EMPTY_LANGUAGES)).then_some(
        "no language selected - an empty languages list searches no graph; omit languages to search every indexed \
         language",
    )
}

/// A name that selected no symbol: what it does match in the graphs a query searched, and which of those graphs may
/// leave out what it names, as their language records no definition of its kind.
#[derive(Debug, Default)]
pub(crate) struct NameMiss<'g> {
    pub(crate) unmatched: Unmatched<'g>,
    pub(crate) unrecorded_definitions: Vec<UnrecordedDefinitions<'g>>,
}

/// What a name that selected no symbol does match, in the graphs a query searched.
#[derive(Debug, Clone)]
pub(crate) enum Unmatched<'g> {
    /// The definitions that say why the name selected none: those it names, or those named one edit from it.
    Named(kartta::Unmatched<'g>),
    /// The close alternatives a search found, each with its family, as [`kartta::suggestions`] lists them.
    Suggested(Vec<(&'g str, Definition<'g>)>),
}

impl Default for Unmatched<'_> {
    fn default() -> Self {
        Self::Suggested(Vec::new())
    }
}

/// The kinds of definition that the language of the graph `family` leaves out of it, as
/// [`Conventions::unrecorded_definitions`] words them, and the name of a miss that a file of the graph spells; no name
/// for the outline of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnrecordedDefinitions<'g> {
    pub(crate) family: &'g str,
    pub(crate) kinds: &'static str,
    pub(crate) spelled: Option<String>,
}

impl<'g> UnrecordedDefinitions<'g> {
    /// What an outline of a file of `graph`, the graph of `family`, leaves out; `None` where its language records every
    /// kind.
    pub(crate) fn of(family: &'g str, graph: &Graph) -> Option<Self> {
        Some(Self {
            family,
            kinds: graph.conventions().unrecorded_definitions?,
            spelled: None,
        })
    }
}

/// The [`unrecorded_definition_lines`] of `gaps`, each as a `<note>`.
fn unrecorded_definition_notes<'a>(
    gaps: impl IntoIterator<Item = &'a UnrecordedDefinitions<'a>>,
) -> Vec<String> {
    (unrecorded_definition_lines(gaps).iter())
        .map(|line| Element::new("note").inline(line))
        .collect()
}

/// A line for each graph of `gaps`, in the order they first name it: the kinds of definition it holds none of, and the
/// names its files spell.
pub(crate) fn unrecorded_definition_lines<'a>(
    gaps: impl IntoIterator<Item = &'a UnrecordedDefinitions<'a>>,
) -> Vec<String> {
    let mut graphs: Vec<(&str, &str, Vec<&str>)> = Vec::new();
    for gap in gaps {
        let at = (graphs.iter())
            .position(|(family, ..)| *family == gap.family)
            .unwrap_or_else(|| {
                graphs.push((gap.family, gap.kinds, Vec::new()));
                graphs.len() - 1
            });
        let names = &mut graphs[at].2;
        if let Some(name) = gap.spelled.as_deref()
            && !names.contains(&name)
        {
            names.push(name);
        }
    }
    (graphs.into_iter())
        .map(|(family, kinds, names)| {
            let found = match names[..] {
                [] => " - grep for one".to_owned(),
                [name] => format!(
                    ", and a {family} file spells {} - grep finds it",
                    echoed(name)
                ),
                _ => {
                    let names: Vec<_> = names.iter().map(|name| echoed(name)).collect();
                    format!(
                        ", and {family} files spell {} - grep finds them",
                        names.join(", ")
                    )
                }
            };
            format!("the {family} graph records no {kinds}{found}")
        })
        .collect()
}

/// Whether the graph of `family` misses uses of a symbol of `kind` that no count of an answer holds, though it records
/// others: a shader field's or a Quirrel field's.
pub(crate) fn misses_some_uses(family: &str, kind: SymbolKind) -> bool {
    matches!(family, "dshl" | "quirrel") && kind == SymbolKind::Field
}

/// Whether a symbol of `kind` is a type and `conventions` record no use of one.
pub(crate) fn records_no_type_use(conventions: &Conventions, kind: SymbolKind) -> bool {
    conventions.type_uses == TypeUses::Nowhere && kind.is_type()
}

/// The `files` whose top level an impact answer says uses `definition`. A field or an enum variant has none: its name
/// alone finds them, mostly for another member of the name. A definition's own file is none where it is listed with a
/// line of the definition: a callback named after the call that takes it starts on the line of that call.
pub(crate) fn top_level_users<'g>(
    definition: &Definition<'_>,
    files: &[FileScope<'g>],
) -> Vec<FileScope<'g>> {
    if matches!(definition.kind, SymbolKind::Field | SymbolKind::EnumVariant) {
        return Vec::new();
    }
    let own = definition.line..=definition.end_line.max(definition.line);
    (files.iter().copied())
        .filter(|used| used.file != definition.file || !own.contains(&used.line))
        .collect()
}

/// How the top level of `files` uses a symbol, in the words of the confidence class of the file bound most weakly, so
/// that a list claims no more than its weakest file.
pub(crate) fn uses_it(files: &[FileScope<'_>]) -> &'static str {
    let weakest = files.iter().map(|file| file.confidence).min();
    match weakest.map(Certainty::of) {
        None | Some(Certainty::Certain) => "uses it",
        Some(Certainty::Likely) => "likely uses it",
        Some(Certainty::Guess) => "may use it",
    }
}

/// The one or two `files` whose top level uses a symbol, each with its line; `None` for another count.
pub(crate) fn one_or_two(files: &[FileScope<'_>]) -> Option<String> {
    match files {
        [one] => Some(format!("{}:{}", one.file, one.line)),
        [one, two] => Some(format!(
            "{}:{} and {}:{}",
            one.file, one.line, two.file, two.line
        )),
        _ => None,
    }
}

/// The uses of a symbol of `kind` that the graph of `family` under `conventions` leaves out of a count of its sites:
/// its uses as a type, its reads and writes, or some of its uses.
pub(crate) fn unrecorded_uses(
    (family, conventions): (&str, &Conventions),
    kind: SymbolKind,
) -> Option<&'static str> {
    if records_no_type_use(conventions, kind) {
        return Some("uses as a type");
    }
    if misses_some_uses(family, kind) {
        return Some("some uses");
    }
    (conventions.unrecorded_data.contains(&kind)).then_some("reads and writes")
}

/// Starts a `<candidate>`: a symbol the name also selects, and where it is.
fn candidate(definition: &Definition<'_>) -> Element {
    named("candidate", definition)
        .attr("kind", kind(definition.kind))
        .attr("loc", span(definition))
}

/// Whether a path and a line cannot tell `one` from `other`: they share the qualified name, the file and the line.
pub(crate) fn are_twins(one: &Definition<'_>, other: &Definition<'_>) -> bool {
    (one.qualified_name, one.file, one.line) == (other.qualified_name, other.file, other.line)
}

/// The line that follows `listed`, the symbols that the name of `answered` also selects, when one of them is its twin.
pub(crate) fn twin_line(
    answered: &Definition<'_>,
    listed: &[Candidate<'_>],
) -> Option<&'static str> {
    (listed.iter().any(|candidate| are_twins(answered, &candidate.symbol))).then_some(
        "a path and a line cannot tell the symbol answered from the candidate that has its qualified name and its line",
    )
}

/// An element holding `text`, then the `<candidate>` records, on one line when there are none.
fn noted(element: Element, text: &str, candidates: Vec<String>) -> String {
    if candidates.is_empty() {
        return element.inline(text);
    }
    element.children(std::iter::once(text.to_owned()).chain(candidates))
}

/// The selector a symbol tool was asked with, what its narrowing parameters' names start with: "" for `path_prefix`
/// and `line`, "from_" or "to_" for an end of `find_call_path`, and the languages a filtered build holds, as
/// [`Indexed::languages`] echoes them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Asked<'a> {
    pub(crate) end: &'a str,
    pub(crate) selector: Selector<'a>,
    pub(crate) built: Option<&'a str>,
    /// The `<note>` records that end the answer.
    pub(crate) notes: &'a [String],
}

/// The answer in `element` of a tool whose one name selected nothing.
fn missed(element: Element, ask: &CallersAsk<'_>, miss: &NameMiss<'_>) -> String {
    let notes = unrecorded_definition_notes(&miss.unrecorded_definitions);
    let asked = Asked {
        end: "",
        selector: ask.selector,
        built: ask.built,
        notes: &notes,
    };
    unresolved(element, ask.languages, asked, &miss.unmatched)
}

/// The body of an answer whose name selected nothing, its envelope naming the languages a filtered build holds: the
/// empty filter's note, what the name matches instead, or the alternatives a search found.
fn unresolved(
    element: Element,
    languages: Option<&str>,
    asked: Asked<'_>,
    unmatched: &Unmatched<'_>,
) -> String {
    let element = element.optional("index_languages", asked.built);
    let notes = asked.notes.iter().cloned();
    if let Some(note) = empty_languages_note(languages) {
        return element.inline(note);
    }
    let (text, named) = match unmatched {
        Unmatched::Named(near) if near.kind == UnmatchedKind::OneEdit => {
            return did_you_mean(
                element.count("one_edit", near.total),
                one_edit(near, languages).chain(notes),
            );
        }
        Unmatched::Named(named) => (named_instead(asked, named), named),
        Unmatched::Suggested(suggestions) if suggestions.is_empty() => {
            let text = "no symbol matches - find_symbols can pin the exact name";
            return noted(element, text, notes.collect());
        }
        Unmatched::Suggested(suggestions) => {
            let records = suggestions
                .iter()
                .map(|(family, definition)| suggestion(family, definition));
            return did_you_mean(element, records.chain(notes));
        }
    };
    let candidates = named
        .listed
        .iter()
        .map(|(family, definition)| candidate(definition).attr("lang", *family).close())
        .chain(candidates_cut(
            named.total > named.listed.len(),
            named.total,
            "this name",
            languages,
        ))
        .chain(notes)
        .collect();
    noted(element, &text, candidates)
}

/// What a name that selected none of the definitions `named` lists says of them, naming the parameters that pick one:
/// a path prefix with one's file and the line it starts on, since a file can hold several of them.
fn named_instead(asked: Asked<'_>, named: &kartta::Unmatched<'_>) -> String {
    let (total, end) = (named.total, asked.end);
    if named.kind == UnmatchedKind::OtherKind {
        let held: Vec<String> = named
            .kinds
            .iter()
            .map(|&(held, count)| format!("{} ({count})", kind(held)))
            .collect();
        let those = if held.len() == 1 {
            "that kind"
        } else {
            "those kinds"
        };
        let listed = named.listed.len();
        let shown = if listed < total {
            format!(", the first {listed} of {total} listed")
        } else {
            String::new()
        };
        return format!(
            "the name is held only as {} - this tool takes no root of {those}{shown}:",
            held.join(", ")
        );
    }
    if named.kind == UnmatchedKind::Several {
        return format!(
            "{total} definitions end with this name and it picks none of them - a longer name, or {end}path_prefix \
             with one's file and {end}line with its line, picks one:"
        );
    }
    let Some(line) = asked.selector.line else {
        return format!(
            "no definition of this name is under {end}path_prefix - {total} are elsewhere:"
        );
    };
    let under = if asked.selector.path_prefix.is_some() {
        format!(" under {end}path_prefix")
    } else {
        String::new()
    };
    format!("no definition of this name{under} starts on {end}line {line} - {total} are elsewhere:")
}

/// `element` holding the miss and the `<suggestion>` records that answer it.
fn did_you_mean(element: Element, suggestions: impl Iterator<Item = String>) -> String {
    element.children(
        std::iter::once("no symbol matches - did you mean:".to_owned()).chain(suggestions),
    )
}

/// The `index_root` and `index_stats` answer: the index's shape, one `<language/>` per graph that holds a file, how
/// the calls of each of those graphs bind when `coverage` holds its resolution, the first [`LISTED_WORKTREES`]
/// worktrees the index holds empty, and the failures the build collected.
pub(crate) fn index(indexed: &Indexed, coverage: &[(&str, Resolution<'_>)]) -> String {
    let graphs = indexed.graphs();
    let worktrees = indexed.engine.index().pruned_worktrees();
    let held = worktrees.len();
    let element = Element::new("index")
        .attr("root", &indexed.root)
        .optional("languages", indexed.languages.as_deref())
        .attr("files", indexed.files())
        .count("pruned_worktrees", held)
        .optional(
            "pruned_worktrees_shown",
            (held > LISTED_WORKTREES).then_some(LISTED_WORKTREES),
        )
        .attr(
            "gitignore",
            match &indexed.gitignore {
                Gitignore::Ignored => "ignored".to_owned(),
                Gitignore::InTree { outer_top: None } => "in-tree".to_owned(),
                Gitignore::InTree {
                    outer_top: Some(top),
                } => format!(
                    "in-tree: the root is inside the repository at {top}, whose .gitignore files above the root were \
                     not read"
                ),
            },
        )
        .attr(
            "watch",
            indexed
                .watch
                .off
                .as_ref()
                .map_or_else(|| "following".to_owned(), |reason| format!("off: {reason}")),
        )
        .attr(
            "symbols",
            graphs.iter().map(|row| row.symbols).sum::<usize>(),
        )
        .attr("calls", graphs.iter().map(|row| row.calls).sum::<usize>())
        .optional(
            "grep_index",
            indexed
                .engine
                .index()
                .content_index_failure()
                .map(|failure| format!("off: {failure}")),
        );
    let worktrees = worktrees
        .take(LISTED_WORKTREES)
        .map(|path| Element::new("pruned_worktree").attr("path", path).close())
        .chain((held > LISTED_WORKTREES).then(|| fixed_cut("these worktrees", None)));
    if graphs.is_empty() && indexed.errors.is_empty() {
        return noted(element, "the code graph is empty", worktrees.collect());
    }

    let languages = graphs.iter().map(|row| {
        Element::new("language")
            .attr("name", &row.family)
            .attr("files", row.files)
            .attr("symbols", row.symbols)
            .attr("calls", row.calls)
            .attr("uses", row.uses)
            .attr("includes", row.includes)
            .count("files_without_symbols", row.files_without_symbols)
            .count("unheld", row.unheld)
            .close()
    });
    let errors = failures(
        indexed.errors.len(),
        indexed.errors.iter().map(|failure| &failure.text),
    );
    element.children(
        languages
            .chain(
                coverage
                    .iter()
                    .filter(|(family, _)| graphs.iter().any(|row| row.family == *family))
                    .map(|(family, resolution)| bound(family, resolution)),
            )
            .chain(worktrees)
            .chain(errors),
    )
}

/// The `<errors>` block of `count` failures: the first few `failed` yields, and a count of the rest, or `None` when
/// there are none.
fn failures(count: usize, failed: impl Iterator<Item = impl Display>) -> Option<String> {
    if count == 0 {
        return None;
    }
    let mut listed: Vec<String> = failed
        .take(LISTED_ERRORS)
        .map(|failure| crate::llmxml::line(&failure.to_string()).into_owned())
        .collect();
    if count > LISTED_ERRORS {
        listed.push(format!(
            "(+{} more) {}",
            count - LISTED_ERRORS,
            fixed_cut("this list", None)
        ));
    }
    Some(
        Element::new("errors")
            .attr("total", count)
            .optional("shown", (count > LISTED_ERRORS).then_some(LISTED_ERRORS))
            .flag("truncated", count > LISTED_ERRORS)
            .wrap(&listed.join("\n")),
    )
}

/// The `refresh` answer: what the refresh walked again, then each count of what changed that is not zero, how long it
/// took, and the failures it collected.
pub(crate) fn refresh(refreshed: &Refreshed) -> String {
    let refresh = &refreshed.refresh;
    let outcome = &refresh.index;
    let walked = &outcome.walked;
    let mut element = Element::new("refresh");
    element = if walked.iter().any(String::is_empty) {
        element.attr("walked", "tree")
    } else {
        element.attr("walked", walked.len())
    };
    element = element
        .count("added", outcome.added.len())
        .count("removed", outcome.removed.len())
        .count("extracted", refresh.extracted)
        .count("resolved_again", refresh.resolved_again)
        .count("dropped", refresh.dropped)
        .optional(
            "reconfigured",
            (!refresh.reconfigured.is_empty()).then(|| refresh.reconfigured.join(", ")),
        )
        .optional("widened", refresh.widened.map(|widened| widened.named))
        .optional("parts", refresh.widened.map(|widened| widened.parts))
        .optional("limit", refresh.widened.map(|widened| widened.limit))
        .attr("elapsed_ms", refreshed.elapsed.as_millis());
    if let Some(errors) = failures(refresh.errors().count(), refresh.errors()) {
        return element.wrap(&errors);
    }
    let changed = outcome.added.len()
        + outcome.removed.len()
        + refresh.extracted
        + refresh.resolved_again
        + refresh.dropped;
    if changed == 0 && refresh.reconfigured.is_empty() {
        element.inline("nothing changed - the index already matched the tree")
    } else {
        element.close()
    }
}

/// How one graph's call sites bind: the sites bound, by the bands an answer marks a call with, the caller and callee
/// pairs they make, and why the others bound none.
fn bound(family: &str, resolution: &Resolution<'_>) -> String {
    let mut bands = [0_usize; 3];
    for &(confidence, sites) in &resolution.bound {
        let band = match Certainty::of(confidence) {
            Certainty::Certain => 0,
            Certainty::Likely => 1,
            Certainty::Guess => 2,
        };
        bands[band] += sites;
    }
    let misses = &resolution.misses;
    Element::new("coverage")
        .attr("lang", family)
        .attr("sites", resolution.sites)
        .attr("bound", bands.iter().sum::<usize>())
        .count("certain", bands[0])
        .count("likely", bands[1])
        .count("guess", bands[2])
        .attr("edges", resolution.edges)
        .count("external_import", misses.external_import)
        .count("not_exported", misses.not_exported)
        .count("undefined", misses.undefined)
        .count("not_admitted", misses.not_admitted)
        .count("ambiguous", misses.ambiguous)
        .count("past_bound", misses.past_bound)
        .count("through_receiver", misses.through_a_receiver)
        .close()
}

/// The `index_stats` answer that names no root: one envelope per root held, `listed`, counted in `total=`, or a hint
/// when the server holds none.
pub(crate) fn roots(listed: Vec<String>) -> String {
    let element = Element::new("roots").attr("total", listed.len());
    if listed.is_empty() {
        return element
            .inline("nothing is indexed - call index_root with the repository's absolute root");
    }
    element.children(listed)
}

/// The envelope a root-less `index_stats` lists for the held `root` whose index could not answer, with the `error` it
/// answered.
pub(crate) fn broken(root: &Path, error: &str) -> String {
    Element::new("index")
        .attr("root", root.display())
        .attr("status", "broken")
        .inline(error)
}

/// The `index_stats` answer of a root that holds no index: a build under way, or the failure of the last build.
pub(crate) fn unready(unready: &Unready) -> String {
    let element = Element::new("index");
    match unready {
        Unready::Unheld(miss) => miss.clone(),
        Unready::Building {
            root,
            elapsed,
            progress,
        } => {
            let (behind, standing) = match progress {
                Progress::Runs => (None, "still building"),
                Progress::Waits(Some(behind)) => (
                    Some(behind),
                    "not started: it waits for the build of the root behind names to end",
                ),
                Progress::Waits(None) => (None, "not started yet"),
            };
            element
                .attr("root", root)
                .attr("status", "building")
                .optional("behind", behind)
                .attr("elapsed_secs", elapsed.as_secs())
                .inline(&format!(
                    "{standing} - call index_stats until it answers the index; every other tool answers once it is \
                     ready, and index_root with this root, languages and index_ignored waits for it, up to {}s",
                    crate::state::INDEX_WAIT.as_secs()
                ))
        }
        Unready::Failed { root, error } => element
            .attr("root", root)
            .attr("status", "failed")
            .inline(&format!("{error} - call index_root again")),
    }
}
