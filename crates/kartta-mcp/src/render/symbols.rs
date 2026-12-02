use std::fmt::Write;
use std::io;

use kartta::{
    Definition, Dependents, Hit, Implementations, Nearness, OutsideImplementations, Selector,
    Source, SymbolKind,
};

use super::calls::{DIRECT_RECORD_BYTES, records_shown};
use super::{
    Asked, CallersAsk, Graphless, LIMIT_CUT, Unmatched, candidate, candidates_cut,
    empty_languages_note, fixed_cut, flat, kind, lines, named, noted, one_edit, push_cut_end, role,
    span, unresolved,
};
use crate::llmxml::Element;
use crate::state::GraphRow;

/// What a `find_symbols` search found across the graphs it searched.
#[derive(Debug)]
pub(crate) struct Found<'g> {
    /// The best hits, best first, at most the limit.
    pub(crate) hits: Vec<(&'g str, Hit<'g>)>,
    /// The definitions that matched before the limit.
    pub(crate) matched: usize,
    /// Whether the hits are the fill-up's, which answers only a query no keyword matches.
    pub(crate) fuzzy: bool,
    /// The matched definitions left out of the hits because a suggestion lists them.
    pub(crate) suggested: usize,
    /// The query's words no searched graph holds.
    pub(crate) unmatched: Vec<String>,
    /// The query's distinct words past the eight the search looks for.
    pub(crate) dropped_words: usize,
    /// The definitions named one edit from the query, when some word of it no searched graph holds and the query
    /// names nothing.
    pub(crate) one_edit: Option<kartta::Unmatched<'g>>,
    /// The languages a filtered build holds, as [`crate::state::Indexed::languages`] echoes them, which bound what
    /// the search could find.
    pub(crate) built: Option<&'g str>,
}

/// The `find_symbols` answer: the definitions named one edit from the query as `<suggestion/>` records, ranked
/// `<hit/>` records, keyword matches or else fuzzy ones counted apart, and, when there is no hit, the searched
/// languages whose files yielded no symbol at all and the languages a filtered build holds.
pub(crate) fn hits(
    query: &str,
    languages: Option<&str>,
    found: &Found<'_>,
    coverage: &[&GraphRow],
) -> String {
    let cut = found.matched > found.hits.len() + found.suggested;
    let (total, fuzzy) = if found.fuzzy {
        (0, found.matched)
    } else {
        (found.matched, 0)
    };
    let shown = cut.then_some(found.hits.len());
    let element = Element::new("symbols")
        .attr("of", query)
        .optional("languages", languages)
        .attr("total", total)
        .optional("shown", shown.filter(|_| !found.fuzzy))
        .flag("truncated", cut && !found.fuzzy)
        .count("fuzzy_hits", fuzzy)
        .optional("fuzzy_hits_shown", shown.filter(|_| found.fuzzy))
        .optional(
            "unmatched",
            (!found.unmatched.is_empty()).then(|| found.unmatched.join(", ")),
        )
        .count("dropped_words", found.dropped_words)
        .count(
            "one_edit",
            found.one_edit.as_ref().map_or(0, |near| near.total),
        );
    let suggested = found
        .one_edit
        .iter()
        .flat_map(|near| one_edit(near, languages));
    if found.hits.is_empty() && found.suggested == 0 {
        let element = element.optional("index_languages", found.built);
        let text = no_hits(languages, coverage);
        if found.one_edit.is_none() {
            return element.inline(&text);
        }
        return element.children(std::iter::once(text).chain(suggested));
    }
    let hits = found.hits.iter().map(|(family, hit)| {
        let definition = &hit.definition;
        named("hit", definition)
            .optional("owner", definition.owner)
            .flag("fuzzy", hit.fuzzy)
            .optional("role", role(definition.flags))
            .attr("kind", kind(definition.kind))
            .attr("lang", family)
            .attr("loc", span(definition))
            .optional("sig", definition.signature.map(flat))
            .close()
    });
    element.children(
        suggested
            .chain(hits)
            .chain(cut.then(|| LIMIT_CUT.to_owned())),
    )
}

fn no_hits(languages: Option<&str>, coverage: &[&GraphRow]) -> String {
    if coverage.is_empty() {
        return empty_languages_note(languages)
            .unwrap_or("no match - if the language is absent from the index, index_stats lists what is indexed")
            .to_owned();
    }
    let named: Vec<String> = coverage
        .iter()
        .map(|row| {
            let noun = if row.files_without_symbols == 1 {
                "file"
            } else {
                "files"
            };
            format!("{} {} {noun}", row.files_without_symbols, row.family)
        })
        .collect();
    format!(
        "no match - note that {} in the searched set contributed no symbols at all (unsupported dialect or failed \
         parse), so a missing answer for those languages is coverage rather than absence; index_stats has the \
         per-language counts",
        named.join(", ")
    )
}

/// One requested name of a `read_definitions` call, in the files and on the line the call looks at: the reading it
/// was answered for when it selects nothing as written, how many definitions it selects, the nearest of them with
/// their text, the next nearest after those as candidates, each with its graph, and the close alternatives to a name
/// that selects none.
#[derive(Debug)]
pub(crate) struct NameDefinitions<'g> {
    pub(crate) selector: Selector<'g>,
    pub(crate) read_as: Option<String>,
    pub(crate) total: usize,
    pub(crate) definitions: Vec<Read<'g>>,
    pub(crate) candidates: Vec<(&'g str, Definition<'g>)>,
    pub(crate) unmatched: Unmatched<'g>,
}

/// One definition `read_definitions` answers, with its text as its file holds it now.
#[derive(Debug)]
pub(crate) struct Read<'g> {
    pub(crate) family: &'g str,
    pub(crate) definition: Definition<'g>,
    pub(crate) nearness: Nearness,
    pub(crate) source: io::Result<Source>,
}

/// The `read_definitions` answer: one `<name>` per requested name, in request order, each holding its definitions
/// nearest first with their text numbered from its first line, then a `<candidate/>` for each of the next nearest.
pub(crate) fn definitions(
    languages: Option<&str>,
    built: Option<&str>,
    answers: &[NameDefinitions<'_>],
) -> String {
    let element = Element::new("definitions")
        .optional("languages", languages)
        .attr("total", answers.len());
    element.children(answers.iter().map(|answer| {
        let name = Element::new("name")
            .attr("of", answer.selector.name)
            .optional("read_as", answer.read_as.as_deref())
            .attr("total", answer.total);
        if answer.total == 0 {
            let asked = Asked {
                end: "",
                selector: answer.selector,
                built,
            };
            return unresolved(name, languages, asked, &answer.unmatched);
        }
        let cut = answer.total > answer.definitions.len();
        let others = answer
            .candidates
            .iter()
            .map(|(family, definition)| candidate(definition).attr("lang", *family).close());
        let listed = answer.definitions.len() + answer.candidates.len();
        name.optional("shown", cut.then_some(answer.definitions.len()))
            .flag("truncated", cut)
            .children(
                (answer.definitions.iter().map(definition))
                    .chain(others)
                    .chain(candidates_cut(
                        answer.total > listed,
                        answer.total,
                        "this name",
                        languages,
                    ))
                    .chain(cut.then(|| LIMIT_CUT.to_owned())),
            )
    }))
}

fn definition(read: &Read<'_>) -> String {
    let definition = &read.definition;
    let element = named("definition", definition)
        .optional("owner", definition.owner)
        .attr("kind", kind(definition.kind))
        .attr("lang", read.family)
        .attr("loc", span(definition))
        .attr("scope", scope(read.nearness, definition))
        .optional("role", role(definition.flags));
    let source = match &read.source {
        Ok(source) => source,
        Err(error) => {
            return element
                .attr("error", error)
                .optional("sig", definition.signature.map(flat))
                .close();
        }
    };
    let answered_through = source.first_line + source.lines.saturating_sub(1);
    let element = element
        .flag(
            "truncated",
            source.lines == 0 || answered_through < definition.end_line,
        )
        .flag("resized", source.resized)
        .count("cut_lines", source.cut_lines.len());
    if source.text.is_empty() {
        return element
            .optional("sig", definition.signature.map(flat))
            .close();
    }
    let mut body = String::new();
    let mut cuts = source.cut_lines.iter().peekable();
    for (line, number) in source.text.lines().zip(source.first_line..) {
        if !body.is_empty() {
            body.push('\n');
        }
        let _ = write!(body, "{number:>6}\t{line}");
        if let Some(cut) = cuts.next_if(|cut| cut.line == number) {
            push_cut_end(&mut body, cut.bytes);
        }
    }
    if !source.resized && answered_through < definition.end_line {
        let way = format!(
            "a read of lines {}-{} of its file",
            answered_through + 1,
            definition.end_line
        );
        body.push('\n');
        body.push_str(&fixed_cut("this body", Some(&way)));
    }
    element.wrap(&body)
}

/// Where a definition sits from the file a lookup asks from: its directory, vendored code, or elsewhere.
fn scope(nearness: Nearness, definition: &Definition<'_>) -> &'static str {
    match nearness.label() {
        "same_directory" => "same-directory",
        "elsewhere" if definition.flags.is_vendored() => "vendored",
        "elsewhere" => "other",
        label => label,
    }
}

/// The `find_implementations` answer: a `<type/>` per implementor, nearest first, `depth` marking one that implements
/// the type through another and `by="method_set"` one that implements it by its method set alone. Where the name
/// selects several types, a `<root/>` names the one answered for, and `<candidate/>` records the most implemented of
/// the others. Where a root's language lets a type implement it in a way the answer does not list, the answer says so.
pub(crate) fn implementations(
    ask: &CallersAsk<'_>,
    found: &[(&str, Implementations<'_>)],
    unmatched: &Unmatched<'_>,
) -> String {
    let languages = ask.languages;
    let count: usize = found.iter().map(|(_, found)| found.found.len()).sum();
    let total: usize = found.iter().map(|(_, found)| found.total).sum();
    let passed_over: usize = found.iter().map(|(_, found)| found.passed_over).sum();
    let lists = found.iter().map(|(family, found)| {
        found.found.iter().map(move |implementor| {
            let symbol = &implementor.symbol;
            named("type", symbol)
                .attr("lang", *family)
                .attr("loc", span(symbol))
                .optional(
                    "depth",
                    (implementor.depth > 1).then_some(implementor.depth),
                )
                .optional("by", implementor.by_method_set.then_some("method_set"))
                .close()
        })
    });
    let (listed, types) = sized_types(lists, total);
    let element = Element::new("implementations")
        .attr("of", ask.selector.name)
        .optional("read_as", ask.read_as)
        .optional("languages", languages)
        .attr("total", total)
        .optional("shown", (total > listed).then_some(listed))
        .flag("truncated", total > listed)
        .count("passed_over", passed_over);
    if found.is_empty() {
        return unresolved(element, languages, ask.asked(), unmatched);
    }
    let selection: Vec<String> = found
        .iter()
        .filter(|(_, found)| found.passed_over > 0)
        .flat_map(|(family, found)| {
            let root = named("root", &found.root)
                .attr("lang", *family)
                .attr("loc", span(&found.root))
                .close();
            let others = found.candidates.iter().map(move |listed| {
                candidate(&listed.symbol)
                    .attr("lang", *family)
                    .attr("implementors", listed.count)
                    .close()
            });
            let cut = candidates_cut(
                found.passed_over > found.candidates.len(),
                found.passed_over + 1,
                "this name",
                Some(*family),
            );
            std::iter::once(root).chain(others).chain(cut)
        })
        .collect();
    let unnamed = unnamed_implementors(found);
    if count == 0 {
        let text = unnamed.as_ref().map_or_else(
            || "the symbol is indexed but nothing implements or extends it".to_owned(),
            |(go, unnamed)| {
                let methods = if *go {
                    " or implements it by its method set"
                } else {
                    ""
                };
                format!(
                    "the symbol is indexed but no type names it as a parent{methods} - {unnamed}"
                )
            },
        );
        return noted(element, &text, selection);
    }
    let note = unnamed.map(|(_, unnamed)| Element::new("note").inline(&unnamed));
    element.children(note.into_iter().chain(selection).chain(types))
}

/// The `<type/>` records of `lists`, one list per graph, each cut to its first records, the same number for each, so
/// that they fill at most [`DIRECT_RECORD_BYTES`], then the line that ends a list cut short of `total`, by the answer's
/// size or by the fixed cap; and how many records they list.
fn sized_types(
    lists: impl Iterator<Item = impl Iterator<Item = String>>,
    total: usize,
) -> (usize, Vec<String>) {
    let lists: Vec<Vec<String>> = lists.map(Iterator::collect).collect();
    let shown = records_shown(
        (lists.iter()).map(|list| list.iter().map(String::len)),
        DIRECT_RECORD_BYTES,
    );
    let sized = lists.iter().any(|list| list.len() > shown);
    let mut types: Vec<String> = (lists.into_iter())
        .flat_map(|list| list.into_iter().take(shown))
        .collect();
    let listed = types.len();
    if sized {
        types.push(
            "the answer's size cut this list - no parameter or call lists the rest, and find_implementations of a \
             listed type lists the types that implement it"
                .to_owned(),
        );
    } else if total > listed {
        types.push(fixed_cut("this list", None));
    }
    (listed, types)
}

/// The types the answer cannot list, where a root's language lets a type implement it without naming it, and whether a
/// Go interface is among the roots: a type that holds a method of a Go interface through an embedded field, and a type
/// that implements a TypeScript interface or a Python protocol, a class whose bases list typing's `Protocol` itself,
/// written bare or as `typing.Protocol` or `typing_extensions.Protocol`, and subscripted, by its members alone.
fn unnamed_implementors(found: &[(&str, Implementations<'_>)]) -> Option<(bool, String)> {
    let go = found
        .iter()
        .any(|(family, found)| *family == "go" && found.root.kind == SymbolKind::Interface);
    let languages: Vec<&str> = found
        .iter()
        .filter_map(|(family, found)| {
            let interface = found.root.kind == SymbolKind::Interface;
            let protocol = || {
                found.root_parents.iter().any(|parent| {
                    matches!(
                        *parent,
                        "Protocol" | "typing.Protocol" | "typing_extensions.Protocol"
                    )
                })
            };
            match *family {
                "jsts" if interface => Some("TypeScript"),
                "python" if protocol() => Some("Python"),
                _ => None,
            }
        })
        .collect();
    let embedded = go.then(|| {
        "a Go type that holds one of its methods through an embedded field is not listed".to_owned()
    });
    let members = (!languages.is_empty()).then(|| {
        format!(
            "a {} type that implements it by its members alone, without naming it, is not listed",
            languages.join(" or ")
        )
    });
    let unlisted: Vec<String> = embedded.into_iter().chain(members).collect();
    (!unlisted.is_empty()).then(|| (go, unlisted.join("; ")))
}

/// The `find_implementations` answer for a parent no searched graph holds a type of, `outside_graph` on its envelope:
/// a `<type/>` per type that names the parent, in path order, after a note that their own implementors were not
/// walked.
pub(crate) fn implementations_outside(
    ask: &CallersAsk<'_>,
    found: &[(&str, OutsideImplementations<'_>)],
) -> String {
    let total: usize = found.iter().map(|(_, found)| found.total).sum();
    let namesakes: usize = found.iter().map(|(_, found)| found.namesakes).sum();
    let lists = found.iter().map(|(family, found)| {
        found.found.iter().map(move |symbol| {
            named("type", symbol)
                .attr("lang", *family)
                .attr("loc", span(symbol))
                .close()
        })
    });
    let (listed, types) = sized_types(lists, total);
    let element = Element::new("implementations")
        .attr("of", ask.selector.name)
        .optional("languages", ask.languages)
        .attr("total", total)
        .optional("shown", (total > listed).then_some(listed))
        .flag("truncated", total > listed)
        .flag("outside_graph", true)
        .count("namesakes", namesakes);
    let mut note = "no indexed type answers to this name - these types name it as a parent, and find_implementations \
                    of each lists its own implementors"
        .to_owned();
    if namesakes > 0 {
        note.push_str(
            "; namesakes= counts the other indexed types and namespaces of its last segment, which the lookup \
             reached from none of these parents, though one may still mean one through what the lookup does not \
             follow, as a C++ namespace alias",
        );
    }
    element.children(std::iter::once(note).chain(types))
}

/// What a `find_importers` call asked: the file, and how many of its importers the answer lists; and the files of
/// other languages' graphs that name it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ImportersAsk<'a> {
    pub(crate) file: &'a str,
    pub(crate) listed: usize,
    pub(crate) elsewhere: &'a [Elsewhere<'a>],
}

/// The files of one graph whose includes name a file of another language's graph, or of none, with what that graph's
/// language [counts](kartta_lang::Conventions::foreign_includers) as such an includer.
#[derive(Debug, Clone)]
pub(crate) struct Elsewhere<'a> {
    pub(crate) family: &'a str,
    pub(crate) counted: &'static str,
    pub(crate) files: Vec<&'a str>,
}

/// The `find_importers` answer: a `<file/>` per file of another graph that names the file, marked with its `lang`,
/// then one per file that includes it, nearest first, the first `listed` of them in all, `hops` marking one that
/// includes it through another. `graphless` says why a file no graph answers for has none of its own, and `counted`
/// names the family of the graph that holds it with the [includers](kartta_lang::Conventions::includers) its language
/// counts.
pub(crate) fn importers(
    &ImportersAsk {
        file,
        listed,
        elsewhere,
    }: &ImportersAsk<'_>,
    graphless: Graphless<'_>,
    dependents: Option<&Dependents<'_>>,
    counted: Option<(&str, &str)>,
) -> String {
    let element = Element::new("importers").attr("of", file);
    let own = dependents.map_or(&[][..], |dependents| dependents.found.as_slice());
    let total = elsewhere
        .iter()
        .map(|graph| graph.files.len())
        .sum::<usize>()
        + own.len();
    let mut counts: Vec<String> = match (dependents, counted) {
        (None, _) => vec![graphless.note()],
        (Some(_), Some((family, includers))) => {
            vec![format!("the {family} graph counts {includers}")]
        }
        (Some(_), None) => Vec::new(),
    };
    counts.extend(
        (elsewhere.iter())
            .map(|graph| format!("the {} graph counts {}", graph.family, graph.counted)),
    );
    let counts = counts.join("; ");
    let cut = total > listed;
    let element = element
        .attr("total", total)
        .optional("shown", cut.then_some(listed))
        .flag("truncated", cut)
        .count(
            "unexpanded",
            dependents.map_or(0, |dependents| dependents.unexpanded),
        );
    if total == 0 {
        return if counts.is_empty() {
            element.close()
        } else {
            element.inline(&counts)
        };
    }
    let note = (!counts.is_empty()).then(|| Element::new("note").inline(&counts));
    let named = elsewhere.iter().flat_map(|graph| {
        (graph.files.iter()).map(|path| {
            Element::new("file")
                .attr("path", path)
                .attr("lang", graph.family)
                .close()
        })
    });
    let records = own.iter().map(|dependent| {
        Element::new("file")
            .attr("path", dependent.file)
            .optional("hops", (dependent.depth > 1).then_some(dependent.depth))
            .close()
    });
    element.children(
        note.into_iter()
            .chain(named.chain(records).take(listed))
            .chain(cut.then(|| LIMIT_CUT.to_owned())),
    )
}

/// The `file_outline` answer: a `<symbol/>` per definition of the file in source order, `listed` of them at most,
/// `in` naming the definition that holds one without an owner. The definitions outside every label take the limit
/// first, and the labels with the definitions they hold share what it leaves, in source order. `graphless` says why a
/// file no graph answers for has none.
pub(crate) fn outline(
    file: &str,
    graphless: Graphless<'_>,
    outline: Option<&[Definition<'_>]>,
    listed: usize,
) -> String {
    let element = Element::new("outline").attr("of", file);
    match outline {
        None => element.attr("total", 0).inline(&graphless.note()),
        Some([]) => element.attr("total", 0).inline(
            "no definitions recorded - the graph holds this file but lists none: its language declined it, its parse \
             failed, or it declares none; index_stats reports whether the language has files without symbols",
        ),
        Some(definitions) => {
            let mut labels = Vec::new();
            let in_label: Vec<bool> = (definitions.iter())
                .map(|definition| labelled(&mut labels, definition))
                .collect();
            let in_labels = in_label.iter().filter(|&&held| held).count();
            let outside = definitions.len() - in_labels;
            let mut room = [listed, listed.saturating_sub(outside)];
            let cut = definitions.len() > listed;
            let mut open = Vec::new();
            let records = definitions.iter().zip(&in_label).filter_map(|(definition, &held)| {
                let holder = holder(&mut open, definition);
                let room = &mut room[usize::from(held)];
                *room = room.checked_sub(1)?;
                Some(named("symbol", definition)
                    .optional("owner", definition.owner)
                    .optional("in", holder)
                    .attr("kind", kind(definition.kind))
                    .attr("lines", lines(definition))
                    .optional("sig", definition.signature.map(flat))
                    .close())
            });
            let labels_cut = cut && in_labels != 0;
            element
                .attr("total", definitions.len())
                .optional("shown", cut.then_some(listed))
                .flag("truncated", cut)
                .optional("labels", labels_cut.then_some(in_labels))
                .optional("labels_shown", labels_cut.then(|| listed.saturating_sub(outside)))
                .children(records.chain(cut.then(|| LIMIT_CUT.to_owned())))
        }
    }
}

/// Whether `definition` is a label or a definition a label holds: `labels` holds the labels of earlier definitions of
/// one outline, and drops those that end before its line.
fn labelled<'o, 'g>(labels: &mut Vec<&'o Definition<'g>>, definition: &'o Definition<'g>) -> bool {
    labels.retain(|label| label.end_line >= definition.line);
    let label = definition.flags.is_label();
    let held = label || labels.iter().any(|outer| holds(outer, definition));
    if label {
        labels.push(definition);
    }
    held
}

/// The qualified name of the innermost definition of `open` that holds `definition`, when it has no owner; `open` then
/// drops the innermost definitions that end before its line, and opens `definition`. `open` holds earlier definitions
/// of one outline.
fn holder<'o, 'g>(
    open: &mut Vec<&'o Definition<'g>>,
    definition: &'o Definition<'g>,
) -> Option<&'g str> {
    while open
        .last()
        .is_some_and(|outer| outer.end_line < definition.line)
    {
        open.pop();
    }
    let holder = if definition.owner.is_none() {
        (open.iter().rev())
            .find(|outer| holds(outer, definition))
            .map(|outer| outer.qualified_name)
    } else {
        None
    };
    open.push(definition);
    holder
}

/// Whether `outer`, a definition that starts before or on the line `inner` starts on, holds `inner`: one starting
/// strictly inside its lines, or a field or a method starting on any of them when `outer` is a callable.
const fn holds(outer: &Definition<'_>, inner: &Definition<'_>) -> bool {
    let line = inner.line;
    (outer.line < line && line < outer.end_line)
        || (line <= outer.end_line
            && matches!(
                outer.kind,
                SymbolKind::Function | SymbolKind::Method | SymbolKind::Macro
            )
            && matches!(inner.kind, SymbolKind::Field | SymbolKind::Method))
}
