use std::fs;

use kartta::{Case, Dead, DeadCode, Excluded, GrepOptions, Index, Patterns};

use super::{LIMIT_CUT, empty_languages_note, kind, named, span};
use crate::llmxml::Element;
use crate::server::GREP_FILE_BYTES;

/// The most names one `find_unused` answer looks for in the text of the tree: a name whose trigrams are common opens
/// thousands of files.
const NAMES_SEARCHED: usize = 100;

/// What a `find_unused` call asked, as its answer echoes it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct UnusedAsk<'a> {
    pub(crate) languages: Option<&'a str>,
    pub(crate) path_prefix: Option<&'a str>,
    pub(crate) limit: usize,
}

/// The `find_unused` answer: the dead definitions of every graph judged, in path order and cut to the limit, with
/// what was judged live and, by reason, what was not judged.
pub(crate) fn unused(
    ask: &UnusedAsk<'_>,
    index: &Index,
    judged: &[(&str, DeadCode<'_>)],
) -> String {
    let total: usize = judged.iter().map(|(_, dead)| dead.total).sum();
    let live: usize = judged.iter().map(|(_, dead)| dead.live).sum();
    let exported: usize = judged.iter().filter_map(|(_, dead)| dead.exported).sum();
    let mut found: Vec<(&str, bool, Dead<'_>)> = judged
        .iter()
        .flat_map(|(family, dead)| {
            let recorded = dead.exported.is_some();
            dead.found
                .iter()
                .map(move |&found| (*family, recorded, found))
        })
        .collect();
    found.sort_by_key(|(_, _, dead)| (dead.definition.file, dead.definition.line));
    found.truncate(ask.limit);
    let unsearched = mark_named_elsewhere(index, &mut found);

    let truncated = total > found.len();
    let element = Element::new("unused")
        .optional("languages", ask.languages)
        .optional("path_prefix", ask.path_prefix)
        .attr("total", total)
        .optional("shown", truncated.then_some(found.len()))
        .flag("truncated", truncated)
        .count("exported", exported)
        .attr("live", live);
    let excluded = excluded(judged.iter().map(|(_, dead)| &dead.excluded));
    if !found.is_empty() {
        return element.children(
            excluded
                .into_iter()
                .chain(unrecorded(judged))
                .chain(
                    found
                        .iter()
                        .map(|(family, recorded, dead)| symbol(family, dead, *recorded)),
                )
                .chain((unsearched > 0).then(|| {
                    format!(
                        "<note>the tree was not searched for {unsearched} names, those of the last records without \
                         name_used_elsewhere= - grep them: a call looks for {NAMES_SEARCHED}, and for none without a \
                         content index</note>"
                    )
                }))
                .chain(truncated.then(|| LIMIT_CUT.to_owned())),
        );
    }
    let note = empty_languages_note(ask.languages).unwrap_or_else(|| match (&excluded, live) {
        (None, 0) if ask.path_prefix.is_some() => {
            "no definition in a code graph lies under path_prefix - the paths it starts are in no graph, or define \
             nothing"
        }
        (None, 0) => "no code graph holds a definition",
        (None, _) => "no unused definition - every definition was judged, and a call or a use reaches each",
        (Some(_), _) => "no unused definition among those judged - what was not judged is counted in <unjudged>",
    });
    match excluded {
        Some(excluded) => element.wrap(&format!("{excluded}\n{note}")),
        None => element.inline(note),
    }
}

/// Sets [`Dead::spelled`] on each definition of `found` whose name stands as a whole word outside the definition's own
/// lines, in a file `grep` reads, or whose C or C++ file [hands a macro](macro_arguments) a part of it. It looks for
/// the first [`NAMES_SEARCHED`] names that no call and no use spells, none without a content index, and answers how
/// many it left.
fn mark_named_elsewhere(index: &Index, found: &mut [(&str, bool, Dead<'_>)]) -> usize {
    let mut unspelled: Vec<_> = (found.iter_mut())
        .filter(|(.., dead)| !dead.spelled)
        .collect();
    let searched = index.content_index_stats().map_or(0, |_| NAMES_SEARCHED);
    let unsearched = unspelled.len().saturating_sub(searched);
    unspelled.truncate(searched);
    let words: Result<Vec<Patterns>, _> = (unspelled.iter())
        .map(|(family, _, dead)| {
            Patterns::new([whole_word(family, dead.definition.name)], Case::Sensitive)
        })
        .collect();
    let Ok(words) = words else {
        return unsearched + unspelled.len();
    };
    // constraint: a definition's own lines are at most the longest definition's, so a search the limit cut has found a
    // line outside them
    let longest = (unspelled.iter())
        .map(|(.., dead)| dead.definition.end_line - dead.definition.line + 1)
        .max()
        .unwrap_or_default();
    let options = GrepOptions::default()
        .limit(longest as usize)
        .max_line_bytes(1)
        .max_file_bytes(GREP_FILE_BYTES);
    let mut paths = index.paths();
    for ((.., dead), matches) in unspelled.iter_mut().zip(index.grep_each(&words, &options)) {
        let own = dead.definition;
        let own_lines = u64::from(own.line)..=u64::from(own.end_line);
        dead.spelled = matches.truncated()
            || matches.files().iter().any(|file| {
                paths.get(file.position()) != own.file
                    || (file.lines().iter()).any(|line| !own_lines.contains(&line.number()))
            });
    }
    unspelled.retain(|(family, _, dead)| *family == "cpp" && !dead.spelled);
    for of_file in unspelled.chunk_by_mut(|(.., a), (.., b)| a.definition.file == b.definition.file)
    {
        let source = fs::read(index.root().join(of_file[0].2.definition.file)).unwrap_or_default();
        let parts = macro_arguments(&String::from_utf8_lossy(&source));
        for (.., dead) in of_file {
            let name = format!("_{}_", dead.definition.name);
            dead.spelled = parts.iter().any(|part| name.contains(part));
        }
    }
    unsearched
}

/// The pattern that matches `name` as it is written, at the boundary of a word where it starts or ends with a character
/// of one, and a Ruby setter, `level=`, by the name an assignment calls it with, `level`.
fn whole_word(family: &str, name: &str) -> String {
    let of_a_word = |character: char| character.is_alphanumeric() || character == '_';
    let assigned = (name.strip_suffix('='))
        .filter(|assigned| family == "ruby" && assigned.ends_with(of_a_word));
    let name = assigned.unwrap_or(name);
    let boundary = |is_of_a_word: bool| if is_of_a_word { r"\b" } else { "" };
    format!(
        "{}{}{}",
        boundary(name.starts_with(of_a_word)),
        name.escape_unicode(),
        boundary(name.ends_with(of_a_word))
    )
}

/// The arguments of each call in `text` whose name ends in an upper-case letter, each between two underscores, so that
/// the one of `DEVICE_ATTR_RO(speed)` is found in `_speed_show_`: a macro can build `speed_show` from it by `##`.
fn macro_arguments(text: &str) -> Vec<String> {
    (text.split('(').zip(text.split('(').skip(1)))
        .filter(|(before, _)| before.ends_with(|last: char| last.is_ascii_uppercase()))
        .flat_map(|(_, after)| after.split(')').next().unwrap_or_default().split(','))
        .map(|argument| argument.trim().trim_matches('_'))
        .filter(|part| !part.is_empty())
        .map(|part| format!("_{part}_"))
        .collect()
}

/// The `<unjudged/>` record: what the graphs did not judge, summed by reason, or `None` when they judged everything.
fn excluded<'e>(each: impl Iterator<Item = &'e Excluded>) -> Option<String> {
    let mut sum = Excluded::default();
    for excluded in each {
        sum.test += excluded.test;
        sum.generated += excluded.generated;
        sum.entry += excluded.entry;
        sum.vendored += excluded.vendored;
        sum.unobservable += excluded.unobservable;
        sum.uncertain += excluded.uncertain;
        sum.dispatched += excluded.dispatched;
        sum.reflected += excluded.reflected;
    }
    (sum != Excluded::default()).then(|| {
        Element::new("unjudged")
            .count("test", sum.test)
            .count("generated", sum.generated)
            .count("entry", sum.entry)
            .count("vendored", sum.vendored)
            .count("unobservable", sum.unobservable)
            .count("uncertain", sum.uncertain)
            .count("dispatched", sum.dispatched)
            .count("reflected", sum.reflected)
            .close()
    })
}

/// The note that names the families whose dead definitions `exported=` cannot count, because their graph records no
/// export, or `None` when every family that found one records it.
fn unrecorded(judged: &[(&str, DeadCode<'_>)]) -> Option<String> {
    let families: Vec<&str> = judged
        .iter()
        .filter(|(_, dead)| dead.total != 0 && dead.exported.is_none())
        .map(|&(family, _)| family)
        .collect();
    (!families.is_empty()).then(|| {
        format!(
            "<note>the {} graph records no export, so exported= counts none of its definitions and marks none</note>",
            families.join(", ")
        )
    })
}

/// One dead definition, marked when its language exports it, where its graph records that, and when its name stands
/// elsewhere.
fn symbol(family: &str, dead: &Dead<'_>, exports_recorded: bool) -> String {
    let definition = &dead.definition;
    named("symbol", definition)
        .attr("kind", kind(definition.kind))
        .attr("lang", family)
        .attr("loc", span(definition))
        .flag("exported", exports_recorded && definition.exported)
        .flag("name_used_elsewhere", dead.spelled)
        .close()
}
