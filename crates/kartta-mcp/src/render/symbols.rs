use std::cell::Cell;
use std::fmt::Write;
use std::io;

use kartta::{
    Definition, Dependents, Graph, Hit, Implementations, Implementor, Nearness,
    OutsideImplementations, Overrides, Selector, Source, SymbolKind,
};

use super::calls::{DIRECT_RECORD_BYTES, records_shown};
use super::{
    Asked, CallersAsk, Graphless, LIMIT_CUT, NameMiss, UnrecordedDefinitions, candidate,
    candidates_cut, empty_languages_note, fixed_cut, flat, kind, line_cut, line_cut_after, lines,
    missed, named, noted, noting_cut, one_edit, push_cut_end, role, span, twin_line,
    unrecorded_definition_notes, unresolved,
};
use crate::llmxml::Element;
use crate::server::SOURCE_LINE_BYTES;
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
    pub(crate) miss: NameMiss<'g>,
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
/// The bodies give way, the same number of lines for each, so that the answer fills at most
/// [`DIRECT_RECORD_BYTES`] past the marks of what it cut; where the rest of the answer alone passes that, no body
/// shows a line. An answer that shows a line cut at [`SOURCE_LINE_BYTES`] ends with a line saying that no call shows
/// it whole, a mark outside that budget too.
pub(crate) fn definitions(
    languages: Option<&str>,
    built: Option<&str>,
    answers: &[NameDefinitions<'_>],
) -> String {
    let bodies: Vec<Option<Body>> = (answers.iter())
        .flat_map(|answer| &answer.definitions)
        .map(|read| {
            (read.source.as_ref().ok())
                .filter(|source| !source.text.is_empty())
                .map(Body::of)
        })
        .collect();
    let ask = |lines| Shown {
        bodies: &bodies,
        lines,
    };
    let (whole, cut_shown) = definitions_shown(languages, built, answers, ask(usize::MAX));
    let line_cut_bytes = if cut_shown {
        line_cut(SOURCE_LINE_BYTES).len() + 1
    } else {
        0
    };
    let body_bytes: usize = bodies
        .iter()
        .flatten()
        .map(|body| body.text.len() + 1)
        .sum();
    let shown = records_shown(
        bodies.iter().flatten().map(Body::line_bytes),
        DIRECT_RECORD_BYTES.saturating_sub(whole.len() - body_bytes - line_cut_bytes),
    );
    if shown == usize::MAX {
        return whole;
    }
    definitions_shown(languages, built, answers, ask(shown)).0
}

/// The bodies of a `read_definitions` answer, one for each definition it answers in order, and how many lines of each
/// it shows.
#[derive(Debug, Clone, Copy)]
struct Shown<'b> {
    bodies: &'b [Option<Body>],
    lines: usize,
}

/// The `read_definitions` answer with the lines of each body that `shown` shows, and whether it shows a line its byte
/// cap cut.
fn definitions_shown(
    languages: Option<&str>,
    built: Option<&str>,
    answers: &[NameDefinitions<'_>],
    shown: Shown<'_>,
) -> (String, bool) {
    let mut bodies = shown.bodies.iter();
    let cut_shown = Cell::new(false);
    let element = Element::new("definitions")
        .optional("languages", languages)
        .attr("total", answers.len());
    let names = answers.iter().map(|answer| {
        let name = Element::new("name")
            .attr("of", answer.selector.name)
            .optional("read_as", answer.read_as.as_deref())
            .attr("total", answer.total);
        if answer.total == 0 {
            let asked = Asked {
                end: "",
                selector: answer.selector,
                built,
                notes: &[],
            };
            return unresolved(name, languages, asked, &answer.miss.unmatched);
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
                (answer.definitions.iter().zip(&mut bodies))
                    .map(|(read, body)| {
                        noting_cut(definition(read, body.as_ref(), shown.lines), &cut_shown)
                    })
                    .chain(others)
                    .chain(candidates_cut(
                        answer.total > listed,
                        answer.total,
                        "this name",
                        languages,
                    ))
                    .chain(cut.then(|| LIMIT_CUT.to_owned())),
            )
    });
    let notes = unrecorded_definition_notes(
        answers
            .iter()
            .flat_map(|answer| &answer.miss.unrecorded_definitions),
    );
    let text = element.children(
        names
            .chain(notes)
            .chain(line_cut_after(&cut_shown, SOURCE_LINE_BYTES)),
    );
    (text, cut_shown.get())
}

/// A definition's text as the answer numbers it, and where each of its lines ends in it.
#[derive(Debug)]
struct Body {
    text: String,
    ends: Vec<usize>,
}

impl Body {
    fn of(source: &Source) -> Self {
        let mut text = String::new();
        let mut ends = Vec::new();
        let mut cuts = source.cut_lines.iter().peekable();
        for (line, number) in source.text.lines().zip(source.first_line..) {
            if !text.is_empty() {
                text.push('\n');
            }
            let _ = write!(text, "{number:>6}\t{line}");
            if let Some(cut) = cuts.next_if(|cut| cut.line == number) {
                push_cut_end(&mut text, cut.bytes);
            }
            ends.push(text.len());
        }
        Self { text, ends }
    }

    /// The bytes of each line, without the line break after it.
    fn line_bytes(&self) -> impl Iterator<Item = usize> {
        let starts = std::iter::once(0).chain(self.ends.iter().map(|end| end + 1));
        self.ends.iter().zip(starts).map(|(end, start)| end - start)
    }
}

/// A definition with the first `shown` lines of its `body`, where it has one, then the line that ends a body cut
/// short of its last line, by the answer's size or by the fixed cap; and whether it shows a line its byte cap cut.
fn definition(read: &Read<'_>, body: Option<&Body>, shown: usize) -> (String, bool) {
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
            let text = element
                .attr("error", error)
                .optional("sig", definition.signature.map(flat))
                .close();
            return (text, false);
        }
    };
    let sized = body.is_some_and(|body| body.ends.len() > shown);
    let lines = if sized {
        u32::try_from(shown).unwrap_or(u32::MAX)
    } else {
        source.lines
    };
    let answered_through = source.first_line + lines.saturating_sub(1);
    let cut_lines = (source.cut_lines.iter())
        .filter(|cut| cut.line < source.first_line + lines)
        .count();
    let element = element
        .flag(
            "truncated",
            lines == 0 || answered_through < definition.end_line,
        )
        .flag("resized", source.resized)
        .count("cut_lines", cut_lines);
    let Some(whole) = body else {
        let text = element
            .optional("sig", definition.signature.map(flat))
            .close();
        return (text, cut_lines > 0);
    };
    let end = if sized {
        shown.checked_sub(1).map_or(0, |last| whole.ends[last])
    } else {
        whole.text.len()
    };
    let mut body = whole.text[..end].to_owned();
    let way = (!source.resized).then(|| {
        format!(
            "a read of lines {}-{} of its file",
            source.first_line + lines,
            definition.end_line
        )
    });
    let ending = if sized {
        let way = way.as_deref().unwrap_or("read_definitions of fewer names");
        Some(format!(
            "the answer's size cut this body - {way} lists the rest"
        ))
    } else {
        way.filter(|_| answered_through < definition.end_line)
            .map(|way| fixed_cut("this body", Some(&way)))
    };
    if let Some(ending) = ending {
        if !body.is_empty() {
            body.push('\n');
        }
        body.push_str(&ending);
    }
    (element.wrap(&body), cut_lines > 0)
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

/// The path prefix a `find_implementations` call keeps the types under, and how many types it left out.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TypesUnder<'a> {
    pub(crate) under: Option<&'a str>,
    pub(crate) excluded: usize,
}

/// The text of a `find_implementations` answer whose `types_under` kept none of the types.
const NONE_UNDER: &str = "no implementor is under types_under - excluded= counts them, and a call without \
                          types_under lists them as far as its cap and size allow";

/// The `find_implementations` answer: a `<type/>` per implementor `listed` keeps, nearest first, `depth` marking one
/// that implements the type through another, `by="method_set"` one that implements it by its method set alone and
/// `by="register"` a class a `register` call or decorator registers with it.
/// Where the name selects several types, a `<root/>` names the one answered for, and `<candidate/>` records the most
/// implemented of the others, with the [`twin_line`] of the root. Where a root's language lets a type implement it in
/// a way the answer does not list, the answer says so.
pub(crate) fn implementations(
    ask: &CallersAsk<'_>,
    listed: TypesUnder<'_>,
    found: &[(&str, Implementations<'_>)],
    miss: &NameMiss<'_>,
) -> String {
    let languages = ask.languages;
    let count: usize = found.iter().map(|(_, found)| found.found.len()).sum();
    let total: usize = found.iter().map(|(_, found)| found.total).sum();
    let kept = total - listed.excluded;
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
                .optional("by", by(implementor))
                .close()
        })
    });
    let (shown, types) = sized_types(lists, kept, TYPES_SIZE_CUT);
    let element = Element::new("implementations")
        .attr("of", ask.selector.name)
        .optional("read_as", ask.read_as)
        .optional("languages", languages)
        .optional("types_under", listed.under)
        .attr("total", total)
        .optional("shown", (total > shown).then_some(shown))
        .flag("truncated", kept > shown)
        .count("excluded", listed.excluded)
        .count("passed_over", passed_over);
    if found.is_empty() {
        return missed(element, ask, miss);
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
            std::iter::once(root)
                .chain(others)
                .chain(twin_line(&found.root, &found.candidates).map(str::to_owned))
                .chain(cut)
        })
        .collect();
    let unnamed = unnamed_implementors(found);
    if count == 0 {
        let text = none_listed(listed.excluded, unnamed.as_ref());
        return noted(element, &text, selection);
    }
    let note = unnamed.map(|(_, unnamed)| Element::new("note").inline(&unnamed));
    element.children(note.into_iter().chain(selection).chain(types))
}

/// The `find_implementations` answer for a method: a `<method/>` per method `listed` keeps that overrides or implements
/// it, nearest first, `depth` marking one whose type lies more than one parent below the method's own. Where the name
/// selects several methods, a `<root/>` names the one answered for, and `<candidate/>` records the most overridden of
/// the others, with the [`twin_line`] of the root. Where `owners`, the implementations of each root's type, leave out a
/// type the answer cannot list, the answer says its methods are not listed either.
pub(crate) fn overrides(
    ask: &CallersAsk<'_>,
    listed: TypesUnder<'_>,
    found: &[(&str, Overrides<'_>)],
    owners: &[(&str, Implementations<'_>)],
) -> String {
    let count: usize = found.iter().map(|(_, found)| found.found.len()).sum();
    let total: usize = found.iter().map(|(_, found)| found.total).sum();
    let kept = total - listed.excluded;
    let passed_over: usize = found.iter().map(|(_, found)| found.passed_over).sum();
    let lists = found.iter().map(|(family, found)| {
        found.found.iter().map(move |method| {
            named("method", &method.symbol)
                .attr("lang", *family)
                .attr("loc", span(&method.symbol))
                .optional("depth", (method.depth > 1).then_some(method.depth))
                .close()
        })
    });
    let (shown, methods) = sized_types(lists, kept, OVERRIDES_SIZE_CUT);
    let element = Element::new("overrides")
        .attr("of", ask.selector.name)
        .optional("read_as", ask.read_as)
        .optional("languages", ask.languages)
        .optional("types_under", listed.under)
        .attr("total", total)
        .optional("shown", (total > shown).then_some(shown))
        .flag("truncated", kept > shown)
        .count("excluded", listed.excluded)
        .count("passed_over", passed_over);
    let selection: Vec<String> = (found.iter())
        .filter(|(_, found)| found.passed_over > 0)
        .flat_map(|(family, found)| {
            let root = named("root", &found.root)
                .attr("lang", *family)
                .attr("loc", span(&found.root))
                .close();
            let others = found.candidates.iter().map(move |listed| {
                candidate(&listed.symbol)
                    .attr("lang", *family)
                    .attr("overrides", listed.count)
                    .close()
            });
            let cut = candidates_cut(
                found.passed_over > found.candidates.len(),
                found.passed_over + 1,
                "this name",
                Some(*family),
            );
            std::iter::once(root)
                .chain(others)
                .chain(twin_line(&found.root, &found.candidates).map(str::to_owned))
                .chain(cut)
        })
        .collect();
    let unnamed = unnamed_implementors(owners)
        .map(|(_, unnamed)| format!("the methods of these types are not listed either: {unnamed}"));
    if count == 0 {
        let text = if listed.excluded > 0 {
            "no override is under types_under - excluded= counts them, and a call without types_under lists them as \
             far as its cap and size allow"
        } else {
            NO_OVERRIDE
        };
        let text = unnamed.map_or_else(|| text.to_owned(), |unnamed| format!("{text} - {unnamed}"));
        return noted(element, &text, selection);
    }
    let note = unnamed.map(|unnamed| Element::new("note").inline(&unnamed));
    element.children(note.into_iter().chain(selection).chain(methods))
}

/// The note of a `find_implementations` answer that lists no type: that `types_under` left out the `excluded` ones,
/// or that nothing names the symbol as a parent, then the types the answer cannot list, which `unnamed` names.
fn none_listed(excluded: usize, unnamed: Option<&(bool, String)>) -> String {
    match (excluded > 0, unnamed) {
        (true, None) => NONE_UNDER.to_owned(),
        (true, Some((_, unnamed))) => format!("{NONE_UNDER} - {unnamed}"),
        (false, None) => "the symbol is indexed but nothing implements or extends it".to_owned(),
        (false, Some((go, unnamed))) => {
            let methods = if *go {
                " or implements it by its method set"
            } else {
                ""
            };
            format!("the symbol is indexed but no type names it as a parent{methods} - {unnamed}")
        }
    }
}

/// The line that ends a `find_implementations` list the answer's size cut. A path narrows the types listed down to one
/// file's, so it reaches the rest only up to what fits.
const TYPES_SIZE_CUT: &str = "the answer's size cut this list - types_under, or a narrower one, lists the types under \
    a path up to the same size, and find_implementations of a listed type lists the types that implement it";

/// The line that ends a `find_implementations` list of the overrides of a method the answer's size cut.
const OVERRIDES_SIZE_CUT: &str = "the answer's size cut this list - types_under, or a narrower one, lists the \
    overrides under a path up to the same size";

/// The note of a `find_implementations` answer for a method that lists no override, where `types_under` left none out.
const NO_OVERRIDE: &str = "the method is indexed but no type below its own declares a method of its name that \
    overrides or implements it";

/// The line that ends a `find_implementations` list the fixed cap of 500 types cut, which a path narrows down to one
/// file's types and no further.
const TYPES_FIXED_CUT: &str = "a fixed cap cut this list - types_under, or a narrower one, lists the first 500 under a \
    path";

/// How an implementor implements the type without naming it as a parent, where it does.
fn by(implementor: &Implementor<'_>) -> Option<&'static str> {
    if implementor.by_method_set {
        Some("method_set")
    } else {
        implementor.by_registration.then_some("register")
    }
}

/// The records of `lists`, one list per graph, each cut to its first records, the same number for each, so that they
/// fill at most [`DIRECT_RECORD_BYTES`], then the line that ends a list cut short of the `kept` records, `size_cut`
/// where the answer's size cut it, or the fixed cap's; and how many records they list.
fn sized_types(
    lists: impl Iterator<Item = impl Iterator<Item = String>>,
    kept: usize,
    size_cut: &str,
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
        types.push(size_cut.to_owned());
    } else if kept > listed {
        types.push(TYPES_FIXED_CUT.to_owned());
    }
    (listed, types)
}

/// The types the answer cannot list, where a root's language lets a type implement it without naming it, and whether a
/// Go interface is among the roots: a type that holds a method of a Go interface through an embedded field, a type
/// that implements a TypeScript interface or a Python protocol, a class whose bases list typing's `Protocol` itself,
/// written bare or as `typing.Protocol` or `typing_extensions.Protocol`, or through a name an import binds to
/// `typing` or `typing_extensions`, and subscripted, a bare one an import binds to another module outside the
/// repository aside, by its members alone, as [`by_members_alone`] reads a TypeScript class or alias, a type that
/// names the type an alias aliases, a type a blanket impl of a root gives it, a type outside the graph an impl of a
/// root gives it, with where each such impl is, and a class registered with a root, or with one of its implementors,
/// that binds to no one type of the graph, with where each such registration is.
fn unnamed_implementors(found: &[(&str, Implementations<'_>)]) -> Option<(bool, String)> {
    let go = found
        .iter()
        .any(|(family, found)| *family == "go" && found.root.kind == SymbolKind::Interface);
    let languages: Vec<&str> = found
        .iter()
        .filter_map(|(family, found)| {
            let interface = found.root.kind == SymbolKind::Interface;
            match *family {
                "jsts" if interface || by_members_alone(found) => Some("TypeScript"),
                "python" if is_protocol(found) => Some("Python"),
                _ => None,
            }
        })
        .collect();
    let aliased = (found.iter())
        .any(|(_, found)| found.root.kind == SymbolKind::TypeAlias && found.root_members.is_empty())
        .then(|| {
"a type that implements or extends the type it aliases, without naming this alias, is not listed: \
             read_definitions of this alias names that type, and find_implementations of it lists them"
                .to_owned()
        });
    let embedded = go.then(|| {
        "a Go type that holds one of its methods through an embedded field is not listed".to_owned()
    });
    let members = (!languages.is_empty()).then(|| {
        format!(
            "a {} type that implements it by its members alone, without naming it, is not listed",
            languages.join(" or ")
        )
    });
    let given = placed(
        &(found.iter())
            .flat_map(|(_, found)| &found.blanket_impls)
            .map(|blanket| format!("{}:{}", blanket.file, blanket.line))
            .collect::<Vec<_>>(),
        "a type that a blanket impl gives it",
        ("blanket impl", "blanket impls"),
    );
    let outside = placed(
        &(found.iter())
            .flat_map(|(_, found)| &found.outside_type_impls)
            .map(|outside| format!("{}:{}", outside.file, outside.line))
            .collect::<Vec<_>>(),
        "a type outside the graph that an impl gives it",
        ("impl", "impls"),
    );
    let registered = placed(
        &(found.iter())
            .flat_map(|(_, found)| &found.outside_registrations)
            .map(|registration| format!("{}:{}", registration.file, registration.line))
            .collect::<Vec<_>>(),
        "a class registered with it or with one of its implementors that binds to no one type of the graph",
        ("registration", "registrations"),
    );
    let unlisted: Vec<String> = (embedded.into_iter())
        .chain(members)
        .chain(aliased)
        .chain(given)
        .chain(outside)
        .chain(registered)
        .collect();
    (!unlisted.is_empty()).then(|| (go, unlisted.join("; ")))
}

/// The clause that says `unlisted` is not listed and names `sites`, the impls or registrations that leave it out, when
/// there are any.
fn placed(sites: &[String], unlisted: &str, (one, many): (&str, &str)) -> Option<String> {
    let impls = if sites.len() == 1 { one } else { many };
    (!sites.is_empty()).then(|| {
        format!(
            "{unlisted} is not listed: the {impls} at {}",
            sites.join(", ")
        )
    })
}

// constraint: a type relates to a class only where each private member of the class is the same declaration
// (`propertyRelatedTo`, `src/compiler/checker.ts:24310-24324` of TypeScript), so a class that declares one has no
// implementor that does not name it
/// Whether a TypeScript class or type alias admits a type that implements it by its members alone: an alias that
/// declares members, as an alias of an object type does, and a class of a TypeScript file whose members are all
/// exported, which a private member is not.
fn by_members_alone(found: &Implementations<'_>) -> bool {
    match found.root.kind {
        SymbolKind::TypeAlias => !found.root_members.is_empty(),
        SymbolKind::Class => {
            is_typescript(found.root.file)
                && found.root_members.iter().all(|member| member.exported)
        }
        _ => false,
    }
}

/// Whether a Python class is a protocol, its bases listing typing's `Protocol`: spelled so where no import binds its
/// first name to a module outside the repository, and named `Protocol` in `typing` or `typing_extensions` where one
/// does.
fn is_protocol(found: &Implementations<'_>) -> bool {
    let modules = found.root_parent_modules.iter().copied();
    (found.root_parents.iter().zip(modules)).any(|(parent, module)| {
        let spelled = matches!(
            *parent,
            "Protocol" | "typing.Protocol" | "typing_extensions.Protocol"
        );
        let named = *parent == "Protocol"
            || (parent.split_once('.')).is_some_and(|(_, name)| name == "Protocol");
        module.map_or(spelled, |module| {
            named && matches!(module, "typing" | "typing_extensions")
        })
    })
}

/// Whether the file at `path` is a TypeScript one, whose types the checker relates by their members, by its
/// extension in any case, as the TypeScript flavor claims one.
fn is_typescript(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, extension)| {
        ["ts", "tsx", "mts", "cts"]
            .iter()
            .any(|typescript| extension.eq_ignore_ascii_case(typescript))
    })
}

/// The `find_implementations` answer for a parent no searched graph holds a type of, `outside_graph` on its envelope:
/// a `<type/>` per type that names the parent `listed` keeps, in path order, after a note that their own implementors
/// were not walked, and, where a Go type names it, or a type of a TypeScript file does or the list leaves out a type
/// of the JavaScript and TypeScript graph, that a type implementing it by its method set or its members alone is not
/// listed.
pub(crate) fn implementations_outside(
    ask: &CallersAsk<'_>,
    listed: TypesUnder<'_>,
    found: &[(&str, OutsideImplementations<'_>)],
) -> String {
    let total: usize = found.iter().map(|(_, found)| found.total).sum();
    let kept = total - listed.excluded;
    let namesakes: usize = found.iter().map(|(_, found)| found.namesakes).sum();
    let lists = found.iter().map(|(family, found)| {
        found.found.iter().map(move |symbol| {
            named("type", symbol)
                .attr("lang", *family)
                .attr("loc", span(symbol))
                .close()
        })
    });
    let (shown, types) = sized_types(lists, kept, TYPES_SIZE_CUT);
    let element = Element::new("implementations")
        .attr("of", ask.selector.name)
        .optional("languages", ask.languages)
        .optional("types_under", listed.under)
        .attr("total", total)
        .optional("shown", (total > shown).then_some(shown))
        .flag("truncated", kept > shown)
        .count("excluded", listed.excluded)
        .flag("outside_graph", true)
        .count("namesakes", namesakes);
    let mut note = "no indexed type answers to this name - these types name it as a parent, and find_implementations \
                    of each lists its own implementors"
        .to_owned();
    let go = (found.iter()).any(|(family, found)| *family == "go" && found.total > 0);
    let typescript = (found.iter()).any(|(family, found)| {
        *family == "jsts"
            && (found.found.len() < found.total
                || shown < kept
                || found.found.iter().any(|ty| is_typescript(ty.file)))
    });
    if go {
        note.push_str(
            "; where it is an interface, a Go type that implements it by its method set alone is not listed",
        );
    }
    if typescript {
        note.push_str(
            "; where it is an interface or a class, a TypeScript type that implements it by its members alone is \
             not listed",
        );
    }
    if namesakes > 0 {
        note.push_str(
            "; namesakes= counts the other indexed types and namespaces of its last segment, which the lookup \
             reached from none of these parents, though one may still mean one through what the lookup does not \
             follow, as a C++ namespace alias",
        );
    }
    let nothing_kept = (kept == 0).then(|| NONE_UNDER.to_owned());
    element.children(std::iter::once(note).chain(nothing_kept).chain(types))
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
/// first, and the labels with the definitions they hold share what it leaves, in source order. `held` is the family
/// of the file's graph, that graph and what it holds of the file, or why it holds none; a `<note>` ends the outline of
/// a language that leaves kinds of definition out.
pub(crate) fn outline(
    file: &str,
    held: Result<(&str, &Graph, Vec<Definition<'_>>), String>,
    listed: usize,
) -> String {
    let element = Element::new("outline").attr("of", file);
    let (graph, definitions, unrecorded) = match held {
        Err(why) => return element.attr("total", 0).inline(&why),
        Ok((family, graph, definitions)) => {
            let unrecorded = UnrecordedDefinitions::of(family, graph);
            (graph, definitions, unrecorded_definition_notes(&unrecorded))
        }
    };
    match &definitions[..] {
        [] => noted(
            element.attr("total", 0),
            "no definitions recorded - the graph holds this file but lists none: its parse failed, or it declares \
             none; index_stats reports whether the language has files without symbols",
            unrecorded,
        ),
        definitions => {
            let mut labels = Vec::new();
            let in_label: Vec<bool> = (definitions.iter())
                .map(|definition| labelled(&mut labels, definition))
                .collect();
            let in_labels = in_label.iter().filter(|&&held| held).count();
            let outside = definitions.len() - in_labels;
            let mut room = [listed, listed.saturating_sub(outside)];
            let cut = definitions.len() > listed;
            let mut open = Vec::new();
            let records = definitions
                .iter()
                .zip(&in_label)
                .filter_map(|(definition, &held)| {
                    let holder = holder(graph, &mut open, definition);
                    let room = &mut room[usize::from(held)];
                    *room = room.checked_sub(1)?;
                    Some(
                        named("symbol", definition)
                            .optional("owner", definition.owner)
                            .optional("in", holder)
                            .attr("kind", kind(definition.kind))
                            .attr("lines", lines(definition))
                            .optional("sig", definition.signature.map(flat))
                            .close(),
                    )
                });
            let labels_cut = cut && in_labels != 0;
            element
                .attr("total", definitions.len())
                .optional("shown", cut.then_some(listed))
                .flag("truncated", cut)
                .optional("labels", labels_cut.then_some(in_labels))
                .optional(
                    "labels_shown",
                    labels_cut.then(|| listed.saturating_sub(outside)),
                )
                .children(
                    records
                        .chain(cut.then(|| LIMIT_CUT.to_owned()))
                        .chain(unrecorded),
                )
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

/// What `in=` says of a definition that only functions or blocks without a name hold.
const NAMELESS: &str = "(anon)";

/// The qualified name of the definition that holds `definition`, when it has no owner: the one `graph` records, or
/// else the innermost of `open` whose lines hold it, or else [`NAMELESS`] where `graph` records a holder without a
/// name. `open` then drops the innermost definitions that end before its line, and opens `definition`. `open` holds
/// earlier definitions of one outline.
fn holder<'o, 'g>(
    graph: &'g Graph,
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
        let recorded = graph.holder_past_lines(definition);
        (recorded.filter(|name| !name.is_empty()))
            .or_else(|| {
                (open.iter().rev())
                    .find(|outer| holds(outer, definition))
                    .map(|outer| outer.qualified_name)
            })
            .or_else(|| recorded.map(|_| NAMELESS))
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
